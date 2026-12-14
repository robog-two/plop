//! Finding passages related to the text being written.

use crate::{db, hash_text, Result};
use plop_embed::{Embedder, DIM};
use rusqlite::{params, Connection};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Lowest cosine score a passage needs to be shown. This is
/// the cutoff chosen from 10 related and 10 unrelated pairs with the real
/// model. Related pairs scored 0.854 to 0.924, unrelated pairs 0.635 to 0.755.
pub const MIN_SCORE: f32 = 0.80;

/// Hits kept for one query when the caller does not say.
pub const DEFAULT_PER_QUERY: usize = 5;

#[derive(Clone, Debug)]
pub struct Query {
    pub text: String,
    /// Most hits this query may contribute.
    pub max_hits: usize,
}

impl Query {
    pub fn new(text: impl Into<String>) -> Query {
        Query { text: text.into(), max_hits: DEFAULT_PER_QUERY }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub passage_id: i64,
    pub text: String,
    pub source_title: String,
    /// Relative to the package folder.
    pub source_path: String,
    /// Where in the source: a chapter title or a page number. Empty when unknown.
    pub locator: String,
    pub score: f32,
}

struct Entry {
    passage_id: i64,
    parent_id: Option<i64>,
    vector: Vec<i8>,
}

struct Cache {
    data_version: i64,
    loaded: bool,
    // Scrolling usually introduces just one new paragraph. Keep misses too.
    recent: std::collections::VecDeque<((String, usize), Vec<Hit>)>,
    entries: Vec<Entry>,
}

pub struct Searcher {
    conn: Mutex<Connection>,
    embedder: Arc<dyn Embedder>,
    cache: Mutex<Cache>,
    min_score: f32,
}

impl Searcher {
    pub fn open(db_path: &Path, embedder: Arc<dyn Embedder>) -> Result<Searcher> {
        let conn = db::open(db_path)?;
        Ok(Searcher { conn: Mutex::new(conn), embedder, cache: Mutex::new(Cache { data_version: -1, loaded: false, recent: Default::default(), entries: Vec::new() }), min_score: MIN_SCORE })
    }

    /// Uses another cutoff than `MIN_SCORE`. The fake embedder in tests scores
    /// far lower than the real model does.
    pub fn with_min_score(mut self, min_score: f32) -> Searcher {
        self.cache.get_mut().unwrap().recent.clear();
        self.min_score = min_score;
        self
    }

    /// Hits for all queries together, best first, at most `total_cap`. Each
    /// query contributes at most its `max_hits`. A sentence never comes back
    /// with its own paragraph, and passages dismissed for a query's text are
    /// skipped for that query.
    pub fn search(&self, queries: &[Query], total_cap: usize) -> Result<Vec<Hit>> {
        let queries: Vec<&Query> = queries.iter().filter(|q| !q.text.trim().is_empty() && q.max_hits > 0).collect();
        if queries.is_empty() || total_cap == 0 {
            return Ok(Vec::new());
        }
        // Single-query results depend only on the text, effective limit,
        // index version and dismissals. Never hold the database while embedding.
        let key = (queries.len() == 1).then(|| (queries[0].text.clone(), queries[0].max_hits.min(total_cap)));
        if let Some(key) = &key {
            let conn = self.conn.lock().unwrap();
            let mut cache = self.cache.lock().unwrap();
            self.refresh(&conn, &mut cache)?;
            if let Some((_, hits)) = cache.recent.iter().find(|(k, _)| k == key) {
                return Ok(hits.clone());
            }
        }
        let texts: Vec<&str> = queries.iter().map(|q| q.text.as_str()).collect();
        let vectors = self.embedder.embed(&texts)?;
        let conn = self.conn.lock().unwrap();
        let mut cache = self.cache.lock().unwrap();
        self.refresh(&conn, &mut cache)?;

        let mut merged: HashMap<i64, (f32, Option<i64>)> = HashMap::new();
        for (q, qv) in queries.iter().zip(&vectors) {
            let dismissed = dismissed_for(&conn, &hash_text(&q.text))?;
            let qq: Vec<i8> = plop_embed::quantize(qv);
            let mut scored: Vec<(f32, i64, Option<i64>)> = cache
                .entries
                .iter()
                .filter(|e| !dismissed.contains(&e.passage_id))
                .map(|e| (dot_i8(&qq, &e.vector), e.passage_id, e.parent_id))
                .filter(|(s, _, _)| *s >= self.min_score)
                .collect();
            sort_best_first(&mut scored);
            for (score, id, parent) in one_per_family(scored).into_iter().take(q.max_hits) {
                let slot = merged.entry(id).or_insert((score, parent));
                if score > slot.0 {
                    slot.0 = score;
                }
            }
        }
        let mut all: Vec<(f32, i64, Option<i64>)> = merged.into_iter().map(|(id, (s, p))| (s, id, p)).collect();
        sort_best_first(&mut all);
        let picked: Vec<(f32, i64, Option<i64>)> = one_per_family(all).into_iter().take(total_cap).collect();
        drop(cache);

        let mut st = conn.prepare(
            "SELECT p.text, s.title, s.path, p.locator FROM passage p JOIN source s ON s.id = p.source_id WHERE p.id = ?1",
        )?;
        let mut hits = Vec::new();
        for (score, id, _) in picked {
            let row = st.query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)));
            if let Ok((text, source_title, source_path, locator)) = row {
                hits.push(Hit { passage_id: id, text, source_title, source_path, locator, score });
            }
        }
        if let Some(key) = key {
            let mut cache = self.cache.lock().unwrap();
            if cache.recent.len() >= 64 {
                cache.recent.pop_front();
            }
            cache.recent.push_back((key, hits.clone()));
        }
        Ok(hits)
    }

    /// Hides this passage for this query text, and keeps it hidden after a restart.
    pub fn dismiss(&self, query_text: &str, passage_id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO dismissal (query_hash, passage_id) VALUES (?1, ?2)",
            params![hash_text(query_text), passage_id],
        )?;
        self.cache.lock().unwrap().recent.retain(|((text, _), _)| text != query_text);
        Ok(())
    }

    /// Reloads the vectors when another connection committed since the last scan.
    fn refresh(&self, conn: &Connection, cache: &mut Cache) -> Result<()> {
        let version: i64 = conn.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if cache.loaded && version == cache.data_version {
            return Ok(());
        }
        let model = self.embedder.model_id().to_string();
        let mut st = conn.prepare(
            "SELECT p.id, p.parent_id, e.vector FROM passage p
             JOIN embedding e ON e.text_hash = p.text_hash AND e.model_id = ?1 ORDER BY p.id",
        )?;
        let rows = st.query_map([model], |r| {
            let blob: Vec<u8> = r.get(2)?;
            Ok(Entry { passage_id: r.get(0)?, parent_id: r.get(1)?, vector: blob.into_iter().map(|b| b as i8).collect() })
        })?;
        cache.entries = rows.collect::<std::result::Result<Vec<_>, _>>()?.into_iter().filter(|e| e.vector.len() == DIM).collect();
        cache.recent.clear();
        cache.data_version = version;
        cache.loaded = true;
        Ok(())
    }
}

fn dismissed_for(conn: &Connection, query_hash: &str) -> Result<HashSet<i64>> {
    let mut st = conn.prepare("SELECT passage_id FROM dismissal WHERE query_hash = ?1")?;
    let ids = st.query_map([query_hash], |r| r.get(0))?.collect::<std::result::Result<HashSet<i64>, _>>()?;
    Ok(ids)
}

fn dot_i8(a: &[i8], b: &[i8]) -> f32 {
    let s: i32 = a.iter().zip(b).map(|(x, y)| *x as i32 * *y as i32).sum();
    s as f32 / (127.0 * 127.0)
}

/// Highest score first. On a tie a sentence (one with a parent) comes first,
/// then the lower id, so results are stable.
fn sort_best_first(v: &mut [(f32, i64, Option<i64>)]) {
    v.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.2.is_some().cmp(&a.2.is_some()))
            .then(a.1.cmp(&b.1))
    });
}

/// Walks best first and keeps a passage only if neither its paragraph nor
/// one of its sentences was kept already. Sentences of one paragraph may share.
fn one_per_family(sorted: Vec<(f32, i64, Option<i64>)>) -> Vec<(f32, i64, Option<i64>)> {
    let mut kept_paragraphs: HashSet<i64> = HashSet::new();
    let mut parents_of_kept_sentences: HashSet<i64> = HashSet::new();
    let mut out = Vec::new();
    for (score, id, parent) in sorted {
        match parent {
            None => {
                if parents_of_kept_sentences.contains(&id) {
                    continue;
                }
                kept_paragraphs.insert(id);
            }
            Some(p) => {
                if kept_paragraphs.contains(&p) {
                    continue;
                }
                parents_of_kept_sentences.insert(p);
            }
        }
        out.push((score, id, parent));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sentence_and_its_paragraph_never_come_together() {
        // paragraph 1 with sentences 2 and 3, paragraph 4 alone
        let sorted = vec![(0.9, 2, Some(1)), (0.8, 1, None), (0.7, 3, Some(1)), (0.6, 4, None)];
        let ids: Vec<i64> = one_per_family(sorted).iter().map(|x| x.1).collect();
        assert_eq!(ids, vec![2, 3, 4]);
        let sorted = vec![(0.9, 1, None), (0.8, 2, Some(1)), (0.6, 4, None)];
        let ids: Vec<i64> = one_per_family(sorted).iter().map(|x| x.1).collect();
        assert_eq!(ids, vec![1, 4]);
    }
}
