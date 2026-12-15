use plop_embed::{EmbedError, Embedder, FakeEmbedder, Vector};
use plop_index::db::{self, ErrorKind, Status};
use plop_index::{Indexer, Progress, Query, Searcher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("plop-index-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    p
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join("package").join("plop.db")
}

fn start(dir: &Path, e: Arc<dyn Embedder>) -> (Indexer, std::sync::mpsc::Receiver<Progress>) {
    std::fs::create_dir_all(dir.join("package")).unwrap();
    Indexer::start(&db_path(dir), e).unwrap()
}

const COFFEE: &str = "Coffee improves alertness in tired adults. The caffeine in coffee blocks adenosine receptors in the brain.\n\n\
Granite quarries in Vermont supply stone for buildings and monuments across the country.";

/// Fails after letting a fixed number of texts through.
struct Limited {
    inner: FakeEmbedder,
    left: AtomicUsize,
}

impl Embedder for Limited {
    fn model_id(&self) -> &str {
        self.inner.model_id()
    }
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        if self.left.load(Ordering::SeqCst) < texts.len() {
            return Err(EmbedError::Runtime("stopped".into()));
        }
        self.left.fetch_sub(texts.len(), Ordering::SeqCst);
        self.inner.embed(texts)
    }
}

#[test]
fn scrolling_back_reuses_hits_and_misses_until_the_index_changes() {
    let dir = temp("scroll");
    let e = Arc::new(FakeEmbedder::new());
    let (ix, _rx) = start(&dir, e.clone());
    let s = Searcher::open(&db_path(&dir), e.clone()).unwrap().with_min_score(0.3);
    let coffee = [Query::new("does coffee caffeine improve alertness")];
    assert!(s.search(&coffee, 5).unwrap().is_empty());
    let calls = e.calls();
    assert!(s.search(&coffee, 5).unwrap().is_empty());
    assert_eq!(e.calls(), calls);
    ix.add_file(&write(&dir, "in/coffee.txt", COFFEE));
    ix.wait_idle();
    let hits = s.search(&coffee, 5).unwrap();
    assert!(!hits.is_empty());
    s.search(&[Query::new("a different paragraph")], 5).unwrap();
    let calls = e.calls();
    assert_eq!(s.search(&coffee, 5).unwrap(), hits);
    assert_eq!(e.calls(), calls);
}

#[test]
fn an_indexed_text_file_is_found_by_a_related_query() {
    let dir = temp("find");
    let file = write(&dir, "in/coffee.txt", COFFEE);
    let e = Arc::new(FakeEmbedder::new());
    let (ix, _rx) = start(&dir, e.clone());
    ix.add_file(&file);
    ix.wait_idle();
    let s = Searcher::open(&db_path(&dir), e).unwrap().with_min_score(0.3);
    let hits = s.search(&[Query::new("does coffee caffeine improve alertness")], 5).unwrap();
    assert!(!hits.is_empty());
    assert!(hits[0].text.contains("alertness"));
    assert_eq!(hits[0].source_title, "coffee");
    assert_eq!(hits[0].source_path, "sources/coffee.txt");
    assert!(hits.iter().all(|h| !h.text.contains("Granite")));
    // A sentence and its own paragraph are never both returned.
    let all = s.search(&[Query::new("coffee caffeine alertness adenosine brain adults")], 10).unwrap();
    assert_eq!(all.iter().filter(|h| h.text.contains("adenosine")).count(), 1);
    assert!(dir.join("package/sources/coffee.txt").exists());
}

#[test]
fn the_same_text_is_embedded_once_even_after_reopening() {
    let dir = temp("once");
    let para = "The very same paragraph appears in more than one place here.";
    let a = write(&dir, "in/a.txt", &format!("{para}\n\n{para}\n\nAnother distinct paragraph about rivers and lakes."));
    let b = write(&dir, "in/b.txt", &format!("{para}\n\nA third paragraph about mountains and valleys."));
    let e = Arc::new(FakeEmbedder::new());
    {
        let (ix, _rx) = start(&dir, e.clone());
        ix.add_file(&a);
        ix.add_file(&b);
        ix.wait_idle();
    }
    assert_eq!(e.texts_embedded(), 3);
    let e2 = Arc::new(FakeEmbedder::new());
    {
        let (ix, _rx) = start(&dir, e2.clone());
        ix.add_file(&a);
        ix.wait_idle();
    }
    assert_eq!(e2.texts_embedded(), 0);
    assert_eq!(db::list_sources(&db::open(&db_path(&dir)).unwrap()).unwrap().len(), 2);
}

#[test]
fn stopping_midway_and_reopening_finishes_without_duplicates() {
    let dir = temp("resume");
    let text: String = (0..40).map(|i| format!("Paragraph number {i} talks about subject{i} in some useful detail.\n\n")).collect();
    let file = write(&dir, "in/long.txt", &text);
    let limited = Arc::new(Limited { inner: FakeEmbedder::new(), left: AtomicUsize::new(16) });
    {
        let (ix, rx) = start(&dir, limited);
        ix.add_file(&file);
        ix.wait_idle();
        let events: Vec<Progress> = rx.try_iter().collect();
        assert!(events.iter().any(|p| matches!(p, Progress::EmbedFailed { .. })));
    }
    let conn = db::open(&db_path(&dir)).unwrap();
    assert_eq!(db::pending_count(&conn, "fake-v1").unwrap(), 24);
    // A second source stored but not yet extracted is picked up too.
    write(&dir, "package/sources/late.txt", "A late paragraph that was copied in but never read.");
    db::add_source(&conn, &db::NewSource { kind: "txt", title: "late", origin_url: None, path: "sources/late.txt", content_hash: "late", size: None, mtime: None }).unwrap();
    drop(conn);
    let e = Arc::new(FakeEmbedder::new());
    {
        let (ix, _rx) = start(&dir, e.clone());
        ix.wait_idle();
    }
    assert_eq!(e.texts_embedded(), 25);
    let conn = db::open(&db_path(&dir)).unwrap();
    assert_eq!(db::passage_count(&conn).unwrap(), 41);
    assert_eq!(db::pending_count(&conn, "fake-v1").unwrap(), 0);
    assert_eq!(db::list_sources(&conn).unwrap().len(), 2);
}

#[test]
fn a_dismissed_passage_stays_gone_after_reopening() {
    let dir = temp("dismiss");
    let file = write(&dir, "in/coffee.txt", COFFEE);
    let e = Arc::new(FakeEmbedder::new());
    let (ix, _rx) = start(&dir, e.clone());
    ix.add_file(&file);
    ix.wait_idle();
    drop(ix);
    let q = "does coffee caffeine improve alertness";
    let id = {
        let s = Searcher::open(&db_path(&dir), e.clone()).unwrap().with_min_score(0.3);
        let id = s.search(&[Query::new(q)], 5).unwrap()[0].passage_id;
        s.dismiss(q, id).unwrap();
        assert!(s.search(&[Query::new(q)], 5).unwrap().iter().all(|h| h.passage_id != id));
        id
    };
    let s = Searcher::open(&db_path(&dir), e).unwrap().with_min_score(0.3);
    assert!(s.search(&[Query::new(q)], 5).unwrap().iter().all(|h| h.passage_id != id));
    // Other query texts still see it.
    let other = s.search(&[Query::new("Does coffee caffeine improve alertness?")], 5).unwrap();
    assert!(other.iter().any(|h| h.passage_id == id));
}

#[test]
fn failures_are_stored_and_reported_and_names_do_not_collide() {
    let dir = temp("fail");
    let pdf = write(&dir, "in/paper.docx", "not really a docx");
    let empty = write(&dir, "in/empty.txt", "tiny");
    let one = write(&dir, "in/x/notes.txt", COFFEE);
    let two = write(&dir, "in/y/notes.txt", &format!("{COFFEE}\n\nA different file with the same name as the first."));
    let e = Arc::new(FakeEmbedder::new());
    let (ix, rx) = start(&dir, e);
    for f in [&pdf, &empty, &one, &two, &one] {
        ix.add_file(f);
    }
    ix.wait_idle();
    let events: Vec<Progress> = rx.try_iter().collect();
    assert!(events.iter().any(|p| matches!(p, Progress::Failed { error: ErrorKind::Unsupported(x), .. } if x == "docx")));
    assert!(events.iter().any(|p| matches!(p, Progress::Failed { error: ErrorKind::NoText, .. })));
    assert!(events.iter().any(|p| matches!(p, Progress::Duplicate { .. })));
    let sources = db::list_sources(&db::open(&db_path(&dir)).unwrap()).unwrap();
    assert_eq!(sources.len(), 4);
    assert_eq!(sources.iter().filter(|s| s.status == Status::Failed).count(), 2);
    assert!(dir.join("package/sources/notes.txt").exists());
    assert!(dir.join("package/sources/notes 2.txt").exists());
}

#[test]
fn a_text_file_over_the_size_limit_is_refused() {
    let dir = temp("too-large");
    let source = dir.join("huge.txt");
    // A sparse file: the size without the disk space or the time to write it.
    std::fs::File::create(&source).unwrap().set_len(plop_index::resources::MAX_TEXT_BYTES + 1).unwrap();
    let (indexer, events) = start(&dir, Arc::new(FakeEmbedder::new()));
    indexer.add_file(&source);
    indexer.wait_idle();
    assert!(events.try_iter().any(|p| matches!(p, Progress::Failed { error: ErrorKind::TooLarge, .. })));
    drop(indexer);
    let _ = std::fs::remove_dir_all(dir);
}

/// Stands in for the earlier model: same math, another id.
struct OldModel(FakeEmbedder);

impl Embedder for OldModel {
    fn model_id(&self) -> &str {
        "granite-embedding-small-english-r2-q8-cls-v1"
    }
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        // Vectors that would be wrong for the new model, so using them would show.
        Ok(self.0.embed(texts)?.into_iter().map(|v| v.into_iter().rev().collect()).collect())
    }
}

#[test]
fn vectors_of_another_model_id_are_not_used_and_everything_is_embedded_again() {
    let dir = temp("newmodel");
    let file = write(&dir, "in/coffee.txt", COFFEE);
    let old = Arc::new(OldModel(FakeEmbedder::new()));
    {
        let (ix, _rx) = start(&dir, old.clone());
        ix.add_file(&file);
        ix.wait_idle();
    }
    let conn = db::open(&db_path(&dir)).unwrap();
    let new = Arc::new(FakeEmbedder::new());
    assert_eq!(db::pending_count(&conn, old.model_id()).unwrap(), 0);
    let waiting = db::pending_count(&conn, new.model_id()).unwrap();
    assert!(waiting >= 2, "{waiting}");
    drop(conn);
    // The old vectors answer nothing for the new model.
    let s = Searcher::open(&db_path(&dir), Arc::new(FakeEmbedder::new())).unwrap().with_min_score(0.3);
    let coffee = [Query::new("does coffee caffeine improve alertness")];
    assert!(s.search(&coffee, 5).unwrap().is_empty());
    let (ix, _rx) = start(&dir, new.clone());
    ix.wait_idle();
    assert_eq!(new.texts_embedded(), waiting);
    assert!(!s.search(&coffee, 5).unwrap().is_empty());
    assert_eq!(db::pending_count(&db::open(&db_path(&dir)).unwrap(), new.model_id()).unwrap(), 0);
}
