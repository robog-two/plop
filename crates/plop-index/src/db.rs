//! The index tables inside the document's plop.db.
//!
//! The file is shared with another crate that owns its own tables, so this
//! module only creates its own tables, never touches `user_version`, and
//! keeps its schema version in `index_meta`.

use crate::{IndexError, Result};
use plop_embed::{quantize, DIM};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

/// Version 2 added `size` and `mtime` to `source`, so a change in the sources
/// folder can be noticed without hashing every file.
pub const SCHEMA_VERSION: i64 = 2;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS index_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS source (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    origin_url TEXT,
    path TEXT NOT NULL,
    content_hash TEXT NOT NULL UNIQUE,
    status TEXT NOT NULL,
    error TEXT
);
CREATE TABLE IF NOT EXISTS passage (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_id INTEGER NOT NULL REFERENCES source(id) ON DELETE CASCADE,
    parent_id INTEGER REFERENCES passage(id) ON DELETE CASCADE,
    kind TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    text TEXT NOT NULL,
    text_hash TEXT NOT NULL,
    locator TEXT NOT NULL DEFAULT '',
    embed_order INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS passage_source ON passage(source_id);
CREATE INDEX IF NOT EXISTS passage_text_hash ON passage(text_hash);
CREATE TABLE IF NOT EXISTS embedding (
    text_hash TEXT NOT NULL,
    model_id TEXT NOT NULL,
    vector BLOB NOT NULL,
    PRIMARY KEY (text_hash, model_id)
);
CREATE TABLE IF NOT EXISTS dismissal (
    query_hash TEXT NOT NULL,
    passage_id INTEGER NOT NULL REFERENCES passage(id) ON DELETE CASCADE,
    PRIMARY KEY (query_hash, passage_id)
);
CREATE TABLE IF NOT EXISTS scanned_page (
    content_hash TEXT NOT NULL,
    page INTEGER NOT NULL,
    text TEXT NOT NULL,
    PRIMARY KEY (content_hash, page)
);
";

/// Opens the file with the settings every connection to it should use.
pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get::<_, String>(0))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.execute_batch(SCHEMA)?;
    migrate(&conn)?;
    Ok(conn)
}

/// Brings an older document up to date. Only adds nullable columns, so an
/// older build can still read the file. A source without stored size and
/// modified time is hashed once by the folder watcher, which then fills them.
fn migrate(conn: &Connection) -> Result<()> {
    let have: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('source')")?
        .query_map([], |r| r.get(0))?
        .collect::<std::result::Result<_, _>>()?;
    // Writing waits for any other writer, such as the indexer storing a large
    // source, and this runs on the interface thread. So an up to date file is
    // only read.
    let stored: Option<String> =
        conn.query_row("SELECT value FROM index_meta WHERE key = 'schema_version'", [], |r| r.get(0)).optional()?;
    let current = stored.and_then(|v| v.parse::<i64>().ok()).is_some_and(|v| v >= SCHEMA_VERSION);
    if current && ["size", "mtime"].iter().all(|col| have.iter().any(|c| c == col)) {
        return Ok(());
    }
    let tx = conn.unchecked_transaction()?;
    for col in ["size", "mtime"] {
        if !have.iter().any(|c| c == col) {
            tx.execute(&format!("ALTER TABLE source ADD COLUMN {col} INTEGER"), [])?;
        }
    }
    tx.execute(
        "INSERT INTO index_meta (key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
        [SCHEMA_VERSION.to_string()],
    )?;
    tx.commit()?;
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// The file is stored but its text is not extracted yet.
    Queued,
    /// Passages are stored. They are searchable as their vectors arrive.
    Ready,
    Failed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Queued => "queued",
            Status::Ready => "ready",
            Status::Failed => "failed",
        }
    }
    fn parse(s: &str) -> Status {
        match s {
            "ready" => Status::Ready,
            "failed" => Status::Failed,
            _ => Status::Queued,
        }
    }
}

/// Why a source failed. Data only: the app turns it into words from its
/// translation file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// No importer for this file extension (given in lowercase, may be empty).
    Unsupported(String),
    /// The file was read but held no usable passages.
    NoText,
    /// The file could not be read or copied.
    Unreadable,
    /// The embedding model failed.
    Embed,
    /// The book is copy protected.
    Protected,
    /// The file needs a password.
    Locked,
    /// The file is over `resources::max_source_bytes`.
    TooLarge,
}

impl ErrorKind {
    /// The stored form, such as `no_text` or `unsupported:pdf`.
    pub fn code(&self) -> String {
        match self {
            ErrorKind::Unsupported(ext) => format!("unsupported:{ext}"),
            ErrorKind::NoText => "no_text".into(),
            ErrorKind::Unreadable => "unreadable".into(),
            ErrorKind::Embed => "embed".into(),
            ErrorKind::Protected => "protected".into(),
            ErrorKind::Locked => "locked".into(),
            ErrorKind::TooLarge => "too_large".into(),
        }
    }
    pub fn from_code(code: &str) -> ErrorKind {
        match code {
            "no_text" => ErrorKind::NoText,
            "embed" => ErrorKind::Embed,
            "protected" => ErrorKind::Protected,
            "locked" => ErrorKind::Locked,
            "too_large" => ErrorKind::TooLarge,
            c if c.starts_with("unsupported:") => ErrorKind::Unsupported(c["unsupported:".len()..].to_string()),
            _ => ErrorKind::Unreadable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub id: i64,
    pub kind: String,
    pub title: String,
    pub origin_url: Option<String>,
    /// Relative to the package folder.
    pub path: String,
    pub content_hash: String,
    pub status: Status,
    pub error: Option<ErrorKind>,
    /// Size and modified time (nanoseconds since the epoch) of the file when
    /// it was last read. Empty for documents from before the watcher.
    pub size: Option<i64>,
    pub mtime: Option<i64>,
}

pub struct NewSource<'a> {
    pub kind: &'a str,
    pub title: &'a str,
    pub origin_url: Option<&'a str>,
    pub path: &'a str,
    pub content_hash: &'a str,
    pub size: Option<i64>,
    pub mtime: Option<i64>,
}

/// A paragraph with its sentences, ready to store.
pub struct NewParagraph {
    pub text: String,
    pub locator: String,
    pub sentences: Vec<String>,
}

pub fn source_id_by_hash(conn: &Connection, content_hash: &str) -> Result<Option<i64>> {
    Ok(conn.query_row("SELECT id FROM source WHERE content_hash = ?1", [content_hash], |r| r.get(0)).optional()?)
}

/// Adds a queued source. Returns `None` and changes nothing when a source with
/// the same content hash is already present.
pub fn add_source(conn: &Connection, s: &NewSource) -> Result<Option<i64>> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO source (kind, title, origin_url, path, content_hash, status, size, mtime)
         VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7)",
        params![s.kind, s.title, s.origin_url, s.path, s.content_hash, s.size, s.mtime],
    )?;
    Ok(if n == 0 { None } else { Some(conn.last_insert_rowid()) })
}

fn row_to_source(r: &rusqlite::Row) -> rusqlite::Result<Source> {
    let status: String = r.get(6)?;
    let error: Option<String> = r.get(7)?;
    Ok(Source {
        id: r.get(0)?,
        kind: r.get(1)?,
        title: r.get(2)?,
        origin_url: r.get(3)?,
        path: r.get(4)?,
        content_hash: r.get(5)?,
        status: Status::parse(&status),
        error: error.map(|e| ErrorKind::from_code(&e)),
        size: r.get(8)?,
        mtime: r.get(9)?,
    })
}

const SOURCE_COLS: &str = "id, kind, title, origin_url, path, content_hash, status, error, size, mtime";

pub fn list_sources(conn: &Connection) -> Result<Vec<Source>> {
    let mut st = conn.prepare(&format!("SELECT {SOURCE_COLS} FROM source ORDER BY id"))?;
    let rows = st.query_map([], row_to_source)?.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn queued_sources(conn: &Connection) -> Result<Vec<Source>> {
    let mut st = conn.prepare(&format!("SELECT {SOURCE_COLS} FROM source WHERE status = 'queued' ORDER BY id"))?;
    let rows = st.query_map([], row_to_source)?.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Puts a failed source back in the queue. False when it was not failed.
pub fn requeue(conn: &Connection, source_id: i64) -> Result<bool> {
    let n = conn.execute("UPDATE source SET status = 'queued', error = NULL WHERE id = ?1 AND status = 'failed'", [source_id])?;
    Ok(n > 0)
}

/// Queues again every source that failed as unsupported for an extension
/// that `readable` now accepts. Returns how many.
pub fn requeue_unsupported(conn: &Connection, readable: &dyn Fn(&str) -> bool) -> Result<usize> {
    let mut n = 0;
    for s in list_sources(conn)? {
        if let (Status::Failed, Some(ErrorKind::Unsupported(ext))) = (s.status, &s.error) {
            if readable(ext) && requeue(conn, s.id)? {
                n += 1;
            }
        }
    }
    Ok(n)
}

/// Set once PDFs that had no text before scans could be read have been queued.
const SCANS_RETRIED: &str = "scans_retried";

/// Queues again every PDF that failed with no text, the first time this is
/// called on a document, since it may be a scan. Those with truly nothing to
/// read fail again and are then left alone. Returns how many.
pub fn requeue_scans_once(conn: &Connection) -> Result<usize> {
    let done = conn.query_row("SELECT 1 FROM index_meta WHERE key = ?1", [SCANS_RETRIED], |_| Ok(())).optional()?;
    if done.is_some() {
        return Ok(0);
    }
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "UPDATE source SET status = 'queued', error = NULL
         WHERE status = 'failed' AND error = ?1 AND lower(path) LIKE '%.pdf'",
        [ErrorKind::NoText.code()],
    )?;
    tx.execute("INSERT OR IGNORE INTO index_meta (key, value) VALUES (?1, '1')", [SCANS_RETRIED])?;
    tx.commit()?;
    Ok(n)
}

pub fn get_source(conn: &Connection, source_id: i64) -> Result<Option<Source>> {
    Ok(conn.query_row(&format!("SELECT {SOURCE_COLS} FROM source WHERE id = ?1"), [source_id], row_to_source).optional()?)
}

pub fn set_failed(conn: &Connection, source_id: i64, error: &ErrorKind) -> Result<()> {
    forget_pages(conn, source_id)?;
    conn.execute("UPDATE source SET status = 'failed', error = ?2 WHERE id = ?1", params![source_id, error.code()])?;
    Ok(())
}

/// Keeps the text read from one pictured page until its source is finished, so
/// that an interrupted scan does not start again. Nothing is kept for a file
/// that no queued source has.
pub fn save_page(conn: &Connection, content_hash: &str, page: usize, text: &str) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO scanned_page (content_hash, page, text)
         SELECT ?1, ?2, ?3 WHERE EXISTS (SELECT 1 FROM source WHERE content_hash = ?1 AND status = 'queued')",
        params![content_hash, page as i64, text],
    )?;
    Ok(())
}

/// The pages of this file read before, by number.
pub fn saved_pages(conn: &Connection, content_hash: &str) -> Result<HashMap<usize, String>> {
    let mut st = conn.prepare("SELECT page, text FROM scanned_page WHERE content_hash = ?1")?;
    let rows = st
        .query_map([content_hash], |r| Ok((r.get::<_, i64>(0)? as usize, r.get(1)?)))?
        .collect::<std::result::Result<_, _>>()?;
    Ok(rows)
}

fn forget_pages(conn: &Connection, source_id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM scanned_page WHERE content_hash IN (SELECT content_hash FROM source WHERE id = ?1)",
        [source_id],
    )?;
    Ok(())
}

/// Drops the pages of files no source has any more.
fn forget_orphan_pages(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM scanned_page WHERE content_hash NOT IN (SELECT content_hash FROM source)", [])?;
    Ok(())
}

/// Replaces the source's passages and marks it ready, in one transaction, so a
/// stop at any point leaves either nothing or everything. `next_order` gives
/// each passage its random place in the embedding queue.
pub fn store_passages(
    conn: &mut Connection,
    source_id: i64,
    title: &str,
    paragraphs: &[NewParagraph],
    next_order: &mut dyn FnMut() -> i64,
) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM passage WHERE source_id = ?1", [source_id])?;
    {
        let mut ins = tx.prepare(
            "INSERT INTO passage (source_id, parent_id, kind, ordinal, text, text_hash, locator, embed_order)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for (i, p) in paragraphs.iter().enumerate() {
            ins.execute(params![
                source_id,
                Option::<i64>::None,
                "paragraph",
                i as i64,
                p.text,
                crate::hash_text(&p.text),
                p.locator,
                next_order()
            ])?;
            let parent = tx.last_insert_rowid();
            for (j, s) in p.sentences.iter().enumerate() {
                ins.execute(params![
                    source_id,
                    parent,
                    "sentence",
                    j as i64,
                    s,
                    crate::hash_text(s),
                    p.locator,
                    next_order()
                ])?;
            }
        }
    }
    tx.execute("UPDATE source SET status = 'ready', error = NULL, title = ?2 WHERE id = ?1", params![source_id, title])?;
    forget_pages(&tx, source_id)?;
    tx.commit()?;
    Ok(())
}

/// Removes the source, its passages and their dismissals, and any vectors no
/// remaining passage uses.
pub fn remove_source(conn: &mut Connection, source_id: i64) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM source WHERE id = ?1", [source_id])?;
    forget_orphan_pages(&tx)?;
    tx.execute("DELETE FROM embedding WHERE text_hash NOT IN (SELECT text_hash FROM passage)", [])?;
    tx.commit()?;
    Ok(())
}

/// Stores the size and modified time the file has now, for a source whose
/// content was checked and is unchanged.
pub fn set_stat(conn: &Connection, source_id: i64, size: i64, mtime: i64) -> Result<()> {
    conn.execute("UPDATE source SET size = ?2, mtime = ?3 WHERE id = ?1", params![source_id, size, mtime])?;
    Ok(())
}

/// Points a source at the place its file moved to. Passages stay as they are.
pub fn set_path(conn: &Connection, source_id: i64, path: &str, size: i64, mtime: i64) -> Result<()> {
    conn.execute("UPDATE source SET path = ?2, size = ?3, mtime = ?4 WHERE id = ?1", params![source_id, path, size, mtime])?;
    Ok(())
}

/// Gives a source a new title.
pub fn set_title(conn: &Connection, source_id: i64, title: &str) -> Result<()> {
    conn.execute("UPDATE source SET title = ?2 WHERE id = ?1", params![source_id, title])?;
    Ok(())
}

/// A source whose file was edited: new hash and stat, old passages and their
/// unused vectors removed, back in the queue to be read again.
pub fn reset_for_reindex(conn: &mut Connection, source_id: i64, hash: &str, size: i64, mtime: i64) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM passage WHERE source_id = ?1", [source_id])?;
    tx.execute("DELETE FROM embedding WHERE text_hash NOT IN (SELECT text_hash FROM passage)", [])?;
    tx.execute(
        "UPDATE source SET content_hash = ?2, size = ?3, mtime = ?4, status = 'queued', error = NULL WHERE id = ?1",
        params![source_id, hash, size, mtime],
    )?;
    forget_orphan_pages(&tx)?;
    tx.commit()?;
    Ok(())
}

/// The next texts to embed for this model, in embed order, each text once.
pub fn pending_texts(conn: &Connection, model_id: &str, limit: usize) -> Result<Vec<(String, String)>> {
    let mut st = conn.prepare(
        "SELECT p.text_hash, MIN(p.text) FROM passage p
         WHERE NOT EXISTS (SELECT 1 FROM embedding e WHERE e.text_hash = p.text_hash AND e.model_id = ?1)
         GROUP BY p.text_hash ORDER BY MIN(p.embed_order) LIMIT ?2",
    )?;
    let rows = st
        .query_map(params![model_id, limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn pending_count(conn: &Connection, model_id: &str) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(DISTINCT p.text_hash) FROM passage p
         WHERE NOT EXISTS (SELECT 1 FROM embedding e WHERE e.text_hash = p.text_hash AND e.model_id = ?1)",
        [model_id],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

pub fn vector_to_blob(v: &[f32]) -> Vec<u8> {
    quantize(v).into_iter().map(|x| x as u8).collect()
}

/// Stores a batch of vectors in one transaction, which is when they become searchable.
pub fn store_vectors(conn: &mut Connection, model_id: &str, items: &[(String, Vec<f32>)]) -> Result<()> {
    let tx = conn.transaction()?;
    {
        let mut ins = tx.prepare("INSERT OR REPLACE INTO embedding (text_hash, model_id, vector) VALUES (?1, ?2, ?3)")?;
        for (hash, v) in items {
            if v.len() != DIM {
                return Err(IndexError::Embed(plop_embed::EmbedError::Output(format!("{} values", v.len()))));
            }
            ins.execute(params![hash, model_id, vector_to_blob(v)])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn passage_count(conn: &Connection) -> Result<usize> {
    Ok(conn.query_row("SELECT COUNT(*) FROM passage", [], |r| r.get::<_, i64>(0))? as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(name: &str) -> (std::path::PathBuf, Connection) {
        let dir = std::env::temp_dir().join(format!("plop-index-db-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = open(&dir.join("plop.db")).unwrap();
        (dir, conn)
    }

    #[test]
    fn same_hash_is_added_once_and_removal_takes_passages_along() {
        let (dir, mut conn) = temp_db("add");
        let s = NewSource { kind: "txt", title: "a", origin_url: None, path: "sources/a.txt", content_hash: "h1", size: None, mtime: None };
        let id = add_source(&conn, &s).unwrap().unwrap();
        assert!(add_source(&conn, &s).unwrap().is_none());
        assert_eq!(list_sources(&conn).unwrap().len(), 1);
        let paras = vec![NewParagraph { text: "one two three four five six".into(), locator: "".into(), sentences: vec![] }];
        let mut n = 0;
        store_passages(&mut conn, id, "a", &paras, &mut || { n += 1; n }).unwrap();
        assert_eq!(passage_count(&conn).unwrap(), 1);
        remove_source(&mut conn, id).unwrap();
        assert_eq!(passage_count(&conn).unwrap(), 0);
        let v: String = conn.query_row("SELECT value FROM index_meta WHERE key='schema_version'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "2");
        let uv: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(uv, 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn read_pages_are_kept_only_while_their_source_waits() {
        let (dir, mut conn) = temp_db("pages");
        let new = |hash| NewSource { kind: "pdf", title: "a", origin_url: None, path: "sources/a.pdf", content_hash: hash, size: None, mtime: None };
        let kept = |conn: &Connection, hash| saved_pages(conn, hash).unwrap().len();
        save_page(&conn, "gone", 0, "no source has this").unwrap();
        assert_eq!(kept(&conn, "gone"), 0);

        let id = add_source(&conn, &new("h1")).unwrap().unwrap();
        save_page(&conn, "h1", 0, "one").unwrap();
        save_page(&conn, "h1", 2, "three").unwrap();
        assert_eq!(saved_pages(&conn, "h1").unwrap()[&2], "three");
        store_passages(&mut conn, id, "a", &[], &mut || 1).unwrap();
        assert_eq!(kept(&conn, "h1"), 0);

        // Edited, removed or failed: nothing is left behind.
        reset_for_reindex(&mut conn, id, "h2", 1, 1).unwrap();
        save_page(&conn, "h2", 0, "one").unwrap();
        reset_for_reindex(&mut conn, id, "h3", 1, 1).unwrap();
        assert_eq!(kept(&conn, "h2"), 0);
        save_page(&conn, "h3", 0, "one").unwrap();
        set_failed(&conn, id, &ErrorKind::NoText).unwrap();
        assert_eq!(kept(&conn, "h3"), 0);
        requeue(&conn, id).unwrap();
        save_page(&conn, "h3", 0, "one").unwrap();
        remove_source(&mut conn, id).unwrap();
        assert_eq!(kept(&conn, "h3"), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pdfs_with_no_text_are_queued_again_just_once() {
        let (dir, conn) = temp_db("retry");
        let add = |path: &str, error: ErrorKind| {
            let new = NewSource { kind: "x", title: path, origin_url: None, path, content_hash: path, size: None, mtime: None };
            let id = add_source(&conn, &new).unwrap().unwrap();
            set_failed(&conn, id, &error).unwrap();
            id
        };
        let scan = add("sources/Scan.PDF", ErrorKind::NoText);
        let text = add("sources/empty.txt", ErrorKind::NoText);
        let locked = add("sources/locked.pdf", ErrorKind::Locked);
        assert_eq!(requeue_scans_once(&conn).unwrap(), 1);
        let status = |id| get_source(&conn, id).unwrap().unwrap().status;
        assert_eq!([status(scan), status(text), status(locked)], [Status::Queued, Status::Failed, Status::Failed]);
        // It had nothing after all.
        set_failed(&conn, scan, &ErrorKind::NoText).unwrap();
        assert_eq!(requeue_scans_once(&conn).unwrap(), 0);
        assert_eq!(status(scan), Status::Failed);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn opening_an_up_to_date_file_does_not_wait_for_a_writer() {
        let (dir, conn) = temp_db("busy");
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        open(&dir.join("plop.db")).unwrap();
        assert!(started.elapsed() < Duration::from_secs(2));
        conn.execute_batch("ROLLBACK").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn error_codes_round_trip() {
        for e in [ErrorKind::Unsupported("pdf".into()), ErrorKind::NoText, ErrorKind::Unreadable, ErrorKind::Embed, ErrorKind::Protected, ErrorKind::Locked, ErrorKind::TooLarge] {
            assert_eq!(ErrorKind::from_code(&e.code()), e);
        }
    }
}
