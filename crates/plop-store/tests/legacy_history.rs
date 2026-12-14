use std::fs;

use plop_store::{Store, DB_FILE, SCHEMA_VERSION, SOURCES_FOLDER};
use rusqlite::Connection;

#[test]
fn version_one_document_becomes_the_root_of_its_history() {
    const ORIGINAL: &str = "<H1>Café 日本語</H1>\n";
    const FIRST_EDIT: &str = "<H1>First edit</H1>\n";
    const SECOND_EDIT: &str = "<H1>Second edit</H1>\n";
    const LEGACY_REVISION: i64 = 42;

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Legacy.plop");
    fs::create_dir_all(path.join(SOURCES_FOLDER)).unwrap();
    let source = path.join(SOURCES_FOLDER).join("notes.txt");
    fs::write(&source, "Source notes").unwrap();
    let database = path.join(DB_FILE);
    let index = Connection::open(&database).unwrap();
    index
        .execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE store_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO store_meta VALUES ('store_version', '1');
             CREATE TABLE document(
                 id INTEGER PRIMARY KEY CHECK(id=1), text TEXT NOT NULL, revision INTEGER NOT NULL);
             CREATE TABLE index_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO index_meta VALUES ('schema_version', '2');
             PRAGMA user_version = 17;",
        )
        .unwrap();
    index
        .execute(
            "INSERT INTO document(id, text, revision) VALUES (1, ?1, ?2)",
            rusqlite::params![ORIGINAL, LEGACY_REVISION],
        )
        .unwrap();

    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.load_text().unwrap(), ORIGINAL);
    assert_eq!(store.revision().unwrap(), LEGACY_REVISION);
    let history = store.history().unwrap();
    assert_eq!(history.len(), 1);
    let root = &history[0];
    assert_eq!(root.id, LEGACY_REVISION);
    assert_eq!(root.parent_id, None);
    assert_eq!(root.text, ORIGINAL);
    assert!(store.undo().unwrap().is_none());

    let first = store.save_text(FIRST_EDIT).unwrap();
    assert_eq!(first, LEGACY_REVISION + 1);
    store.checkout_revision(root.id).unwrap();
    let second = store.save_text(SECOND_EDIT).unwrap();
    assert_eq!(second, first + 1);
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.load_text().unwrap(), SECOND_EDIT);
    let history = store.history().unwrap();
    assert_eq!(history.len(), 3);
    for (id, text) in [(first, FIRST_EDIT), (second, SECOND_EDIT)] {
        let entry = history.iter().find(|entry| entry.id == id).unwrap();
        assert_eq!(entry.parent_id, Some(root.id));
        assert_eq!(entry.text, text);
    }

    assert_eq!(fs::read_to_string(source).unwrap(), "Source notes");
    let store_version: String = index
        .query_row(
            "SELECT value FROM store_meta WHERE key='store_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(store_version, SCHEMA_VERSION.to_string());
    let index_version: String = index
        .query_row(
            "SELECT value FROM index_meta WHERE key='schema_version'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(index_version, "2");
    let user_version: i64 = index
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(user_version, 17);
}
