use plop_embed::FakeEmbedder;
use plop_index::db::{self, Status};
use plop_index::{Indexer, Progress};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

fn package(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("plop-watch-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sources")).unwrap();
    dir
}

/// Writes a file and ages its modified time so it counts as fully copied.
fn put(pkg: &Path, rel: &str, text: &str) {
    let p = pkg.join("sources").join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, text).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(30)).unwrap();
}

fn start(pkg: &Path) -> (Indexer, std::sync::mpsc::Receiver<Progress>) {
    Indexer::start(&pkg.join("plop.db"), Arc::new(FakeEmbedder::new())).unwrap()
}

fn settle(ix: &Indexer) {
    ix.rescan();
    ix.wait_idle();
}

fn sources(pkg: &Path) -> Vec<db::Source> {
    db::list_sources(&db::open(&pkg.join("plop.db")).unwrap()).unwrap()
}

fn passages(pkg: &Path) -> usize {
    db::passage_count(&db::open(&pkg.join("plop.db")).unwrap()).unwrap()
}

const A: &str = "Coffee improves alertness in tired adults. The caffeine in coffee blocks adenosine receptors.";
const B: &str = "Granite quarries in Vermont supply stone for buildings and monuments across the country.";

#[test]
fn files_present_at_open_and_added_later_are_indexed_in_place() {
    let pkg = package("add");
    put(&pkg, "a.txt", A);
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    put(&pkg, "b.txt", B);
    settle(&ix);
    let s = sources(&pkg);
    assert_eq!(s.len(), 2);
    assert!(s.iter().all(|x| x.status == Status::Ready && x.size.is_some()));
    assert!(s.iter().any(|x| x.path == "sources/b.txt"));
    // Nothing was copied.
    assert_eq!(std::fs::read_dir(pkg.join("sources")).unwrap().count(), 2);
    // A second comparison changes nothing.
    settle(&ix);
    assert_eq!(sources(&pkg).len(), 2);
}

#[test]
fn a_deleted_file_takes_its_record_and_passages_away() {
    let pkg = package("delete");
    put(&pkg, "a.txt", A);
    put(&pkg, "b.txt", B);
    let (ix, rx) = start(&pkg);
    settle(&ix);
    let before = passages(&pkg);
    std::fs::remove_file(pkg.join("sources/a.txt")).unwrap();
    settle(&ix);
    assert_eq!(sources(&pkg).len(), 1);
    assert!(passages(&pkg) < before && passages(&pkg) > 0);
    assert!(rx.try_iter().any(|p| matches!(p, Progress::Removed { .. })));
}

#[test]
fn a_rename_or_move_keeps_the_passages() {
    let pkg = package("rename");
    put(&pkg, "a.txt", A);
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    let (id, n) = (sources(&pkg)[0].id, passages(&pkg));
    std::fs::create_dir_all(pkg.join("sources/sub")).unwrap();
    std::fs::rename(pkg.join("sources/a.txt"), pkg.join("sources/sub/renamed.txt")).unwrap();
    settle(&ix);
    let s = sources(&pkg);
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].id, s[0].path.as_str()), (id, "sources/sub/renamed.txt"));
    assert_eq!(passages(&pkg), n);
}

#[test]
fn a_renamed_file_gets_its_new_name_as_title() {
    let pkg = package("rename-title");
    put(&pkg, "a.txt", A);
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    assert_eq!(sources(&pkg)[0].title, "a");
    std::fs::rename(pkg.join("sources/a.txt"), pkg.join("sources/renamed.txt")).unwrap();
    settle(&ix);
    assert_eq!(sources(&pkg)[0].title, "renamed");
}

#[test]
fn a_title_from_the_book_is_kept_on_rename() {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (n, c) in [
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path=\"c.opf\"/></rootfiles></container>"),
        ("c.opf", "<package><metadata><dc:title>Moss Book</dc:title></metadata><manifest><item id=\"a\" href=\"a.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"a\"/></spine></package>"),
        ("a.xhtml", "<html><body><p>Moss grows on the north side of old stones in damp forests and shade.</p></body></html>"),
    ] {
        w.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(c.as_bytes()).unwrap();
    }
    let pkg = package("rename-book");
    let p = pkg.join("sources/moss.epub");
    std::fs::write(&p, w.finish().unwrap().into_inner()).unwrap();
    std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(30)).unwrap();
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    assert_eq!(sources(&pkg)[0].title, "Moss Book");
    std::fs::rename(&p, pkg.join("sources/other.epub")).unwrap();
    settle(&ix);
    let s = sources(&pkg);
    assert_eq!((s[0].path.as_str(), s[0].title.as_str()), ("sources/other.epub", "Moss Book"));
}

#[test]
fn an_edited_file_is_read_again_and_old_passages_go() {
    let pkg = package("edit");
    put(&pkg, "a.txt", A);
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    put(&pkg, "a.txt", B);
    settle(&ix);
    // A changed file is read once it has held still for one more comparison.
    std::thread::sleep(Duration::from_millis(1300));
    ix.wait_idle();
    let s = sources(&pkg);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].status, Status::Ready);
    let conn = db::open(&pkg.join("plop.db")).unwrap();
    let old: i64 = conn.query_row("SELECT COUNT(*) FROM passage WHERE text LIKE '%Coffee%'", [], |r| r.get(0)).unwrap();
    let new: i64 = conn.query_row("SELECT COUNT(*) FROM passage WHERE text LIKE '%Granite%'", [], |r| r.get(0)).unwrap();
    assert_eq!((old, new > 0), (0, true));
}

#[test]
fn deleting_the_indexed_copy_keeps_passages_for_the_other() {
    let pkg = package("dup");
    put(&pkg, "a.txt", A);
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    put(&pkg, "copy.txt", A);
    settle(&ix);
    assert_eq!(sources(&pkg).len(), 1);
    let n = passages(&pkg);
    std::fs::remove_file(pkg.join("sources/a.txt")).unwrap();
    settle(&ix);
    let s = sources(&pkg);
    assert_eq!((s.len(), s[0].path.as_str()), (1, "sources/copy.txt"));
    assert_eq!(passages(&pkg), n);
}

#[test]
fn a_missing_or_unreadable_folder_changes_nothing() {
    let pkg = package("missing");
    put(&pkg, "a.txt", A);
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    let n = passages(&pkg);
    std::fs::rename(pkg.join("sources"), pkg.join("elsewhere")).unwrap();
    settle(&ix);
    assert_eq!((sources(&pkg).len(), passages(&pkg)), (1, n));
    std::fs::rename(pkg.join("elsewhere"), pkg.join("sources")).unwrap();
    settle(&ix);
    assert_eq!((sources(&pkg).len(), passages(&pkg)), (1, n));
}

#[test]
fn hidden_files_are_ignored_and_unsupported_ones_fail_once() {
    let pkg = package("ignore");
    put(&pkg, ".DS_Store", "x");
    put(&pkg, "movie.crdownload", "x");
    put(&pkg, "photo.xyz", "not a text file");
    let (ix, rx) = start(&pkg);
    settle(&ix);
    settle(&ix);
    let s = sources(&pkg);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].status, Status::Failed);
    assert_eq!(rx.try_iter().filter(|p| matches!(p, Progress::Failed { .. })).count(), 1);
}

#[test]
fn a_file_still_being_written_waits() {
    let pkg = package("fresh");
    std::fs::write(pkg.join("sources/new.txt"), A).unwrap();
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    assert!(sources(&pkg).is_empty());
    std::thread::sleep(Duration::from_millis(3200));
    ix.wait_idle();
    assert_eq!(sources(&pkg).len(), 1);
}

#[test]
fn the_watcher_notices_a_new_file_by_itself() {
    let pkg = package("events");
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    put(&pkg, "late.txt", A);
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(250));
        ix.wait_idle();
        if sources(&pkg).len() == 1 {
            return;
        }
    }
    panic!("no event arrived");
}

#[test]
fn an_older_document_is_migrated_and_its_files_are_stamped() {
    let pkg = package("migrate");
    put(&pkg, "a.txt", A);
    {
        let c = rusqlite::Connection::open(pkg.join("plop.db")).unwrap();
        c.execute_batch(
            "CREATE TABLE index_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO index_meta VALUES ('schema_version','1');
             CREATE TABLE source (id INTEGER PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL, origin_url TEXT, path TEXT NOT NULL, content_hash TEXT NOT NULL UNIQUE, status TEXT NOT NULL, error TEXT);",
        )
        .unwrap();
        c.execute("INSERT INTO source (kind,title,path,content_hash,status) VALUES ('txt','a','sources/a.txt',?1,'ready')", [plop_index::hash_text(A)]).unwrap();
    }
    let (ix, _rx) = start(&pkg);
    settle(&ix);
    let s = sources(&pkg);
    assert_eq!(s.len(), 1);
    assert!(s[0].size.is_some() && s[0].mtime.is_some());
}
