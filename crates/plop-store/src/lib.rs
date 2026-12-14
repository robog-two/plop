//! A Plop document is a folder ending in .plop. It holds plop.db and a
//! sources folder. This crate owns the document text and the package folder.
//! Other crates open the same plop.db through their own connections, so this
//! one uses WAL and a busy timeout and tracks migrations in store_meta.
//! Version 2 stores the selected revision separately from its ancestry.
//! Each revision holds the complete tagged text. Sources stay package-wide.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior};

pub const DB_FILE: &str = "plop.db";
pub const SOURCES_FOLDER: &str = "sources";
pub const SCHEMA_VERSION: i64 = 2;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("there is no document at {0}")]
    Missing(PathBuf),
    #[error("{0} is not a Plop document")]
    NotAPackage(PathBuf),
    #[error("{0} is damaged")]
    Corrupt(PathBuf),
    #[error("{0} was made by a newer version of Plop")]
    TooNew(PathBuf),
    #[error("{0} already exists")]
    Exists(PathBuf),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Sqlite(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryRevision {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub text: String,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    pub checkpoint: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistorySummary {
    pub id: i64,
    pub parent_id: Option<i64>,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    pub checkpoint: bool,
}

impl HistoryRevision {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            parent_id: row.get(1)?,
            text: row.get(2)?,
            created_at: row.get(3)?,
            checkpoint: row.get(4)?,
        })
    }
}

pub struct Store {
    conn: Option<Connection>,
    // Only this connection's latest edit may still belong to a typing burst.
    editable_leaf: Option<i64>,
    path: PathBuf,
}

fn connect(db: &Path, flags: OpenFlags) -> Result<Connection> {
    let conn = Connection::open_with_flags(db, flags)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    Ok(conn)
}

fn create_history(conn: &Connection, root_id: i64, text: &str) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE document_revision(
             id INTEGER PRIMARY KEY CHECK(id >= 0),
             parent_id INTEGER REFERENCES document_revision(id) CHECK(parent_id < id),
             text TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             UNIQUE(parent_id, id));
         CREATE UNIQUE INDEX document_single_root
             ON document_revision((1)) WHERE parent_id IS NULL;
         CREATE TABLE document(
             id INTEGER PRIMARY KEY CHECK(id=1),
             head_id INTEGER NOT NULL REFERENCES document_revision(id));
         CREATE TABLE document_redo(
             parent_id INTEGER PRIMARY KEY,
             child_id INTEGER NOT NULL,
             FOREIGN KEY(parent_id, child_id) REFERENCES document_revision(parent_id, id));
         CREATE TABLE document_checkpoint(
             revision_id INTEGER PRIMARY KEY REFERENCES document_revision(id));",
    )?;
    conn.execute(
        "INSERT INTO document_revision(id, text, created_at) VALUES (?1, ?2, unixepoch())",
        (root_id, text),
    )?;
    conn.execute("INSERT INTO document(id, head_id) VALUES (1, ?1)", [root_id])?;
    conn.execute(
        "INSERT INTO store_meta(key, value) VALUES ('store_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}

fn history_head(conn: &Connection) -> rusqlite::Result<HistoryRevision> {
    conn.query_row(
        "SELECT r.id, r.parent_id, r.text, r.created_at, c.revision_id IS NOT NULL
         FROM document d JOIN document_revision r ON r.id=d.head_id
         LEFT JOIN document_checkpoint c ON c.revision_id=r.id
         WHERE d.id=1",
        [],
        HistoryRevision::read,
    )
}

fn prefer_child(conn: &Connection, parent_id: i64, child_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO document_redo(parent_id, child_id) VALUES (?1, ?2)
         ON CONFLICT(parent_id) DO UPDATE SET child_id=excluded.child_id",
        (parent_id, child_id),
    )?;
    Ok(())
}

fn select_revision(conn: &Connection, id: i64) -> rusqlite::Result<HistoryRevision> {
    let revision = conn.query_row(
        "SELECT r.id, r.parent_id, r.text, r.created_at, c.revision_id IS NOT NULL
         FROM document_revision r LEFT JOIN document_checkpoint c ON c.revision_id=r.id
         WHERE r.id=?1",
        [id],
        HistoryRevision::read,
    )?;
    conn.execute("UPDATE document SET head_id=?1 WHERE id=1", [id])?;
    if let Some(parent_id) = revision.parent_id {
        prefer_child(conn, parent_id, id)?;
    }
    Ok(revision)
}

impl Store {
    /// Makes a new empty package. The folder must not exist yet.
    pub fn create(path: &Path) -> Result<Store> {
        if path.exists() {
            return Err(StoreError::Exists(path.to_path_buf()));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::create_dir(path)?;
        let made = (|| -> Result<Connection> {
            fs::create_dir(path.join(SOURCES_FOLDER))?;
            let mut conn = connect(
                &path.join(DB_FILE),
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
            )?;
            conn.pragma_update(None, "journal_mode", "WAL")?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("CREATE TABLE store_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)", [])?;
            create_history(&tx, 0, "")?;
            tx.commit()?;
            Ok(conn)
        })();
        match made {
            Ok(conn) => Ok(Store { conn: Some(conn), editable_leaf: None, path: path.to_path_buf() }),
            Err(e) => {
                // Only this call's own new folder is removed.
                let _ = fs::remove_dir_all(path);
                Err(e)
            }
        }
    }

    /// Opens an existing package. It never changes a package it cannot read.
    pub fn open(path: &Path) -> Result<Store> {
        if !path.exists() {
            return Err(StoreError::Missing(path.to_path_buf()));
        }
        let db = path.join(DB_FILE);
        if !path.is_dir() || !db.is_file() {
            return Err(StoreError::NotAPackage(path.to_path_buf()));
        }
        let corrupt = |_| StoreError::Corrupt(path.to_path_buf());
        let mut conn = connect(&db, OpenFlags::SQLITE_OPEN_READ_WRITE)
            .map_err(|_| StoreError::Corrupt(path.to_path_buf()))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(corrupt)?;
        let has_meta: i64 = tx
            .query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('store_meta','document')", [], |r| r.get(0))
            .map_err(corrupt)?;
        if has_meta != 2 {
            return Err(StoreError::NotAPackage(path.to_path_buf()));
        }
        let version: Option<String> = tx
            .query_row("SELECT value FROM store_meta WHERE key='store_version'", [], |r| r.get(0))
            .optional()
            .map_err(corrupt)?;
        match version.and_then(|v| v.parse::<i64>().ok()) {
            Some(v) if v > SCHEMA_VERSION => return Err(StoreError::TooNew(path.to_path_buf())),
            Some(1) => {
                let (text, revision): (String, i64) = tx.query_row(
                    "SELECT text, revision FROM document WHERE id=1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                ).map_err(corrupt)?;
                tx.execute("DROP TABLE document", []).map_err(corrupt)?;
                create_history(&tx, revision, &text).map_err(corrupt)?;
            }
            Some(SCHEMA_VERSION) => {}
            _ => return Err(StoreError::Corrupt(path.to_path_buf())),
        }
        history_head(&tx).map_err(corrupt)?;
        tx.commit()?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let _ = fs::create_dir_all(path.join(SOURCES_FOLDER));
        Ok(Store { conn: Some(conn), editable_leaf: None, path: path.to_path_buf() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sources_folder(&self) -> PathBuf {
        self.path.join(SOURCES_FOLDER)
    }

    fn conn(&self) -> &Connection {
        self.conn.as_ref().expect("the connection is only absent inside move_to")
    }

    pub fn load_text(&self) -> Result<String> {
        Ok(self.history_head()?.text)
    }

    /// The largest assigned revision ID, including when viewing an older revision.
    pub fn revision(&self) -> Result<i64> {
        Ok(self.conn().query_row("SELECT max(id) FROM document_revision", [], |r| r.get(0))?)
    }

    /// Appends a new revision to the current history.
    pub fn save_text(&mut self, text: &str) -> Result<i64> {
        self.save_revision(text, false, false)
    }

    /// Saves a distinct edit, extending the current leaf when it belongs to the same typing burst.
    pub fn save_edit(&mut self, text: &str, extend: bool) -> Result<i64> {
        self.save_revision(text, extend, true)
    }

    fn save_revision(&mut self, text: &str, extend: bool, skip_duplicate: bool) -> Result<i64> {
        // If this write fails, the next one must start a fresh undo step.
        let previous = self.editable_leaf.take();
        let conn = self.conn.as_mut().expect("the connection is only absent inside move_to");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let head = history_head(&tx)?;
        if skip_duplicate && head.text == text {
            self.editable_leaf = previous;
            return Ok(head.id);
        }
        if extend && previous == Some(head.id) && head.parent_id.is_some() && !head.checkpoint {
            let updated = tx.execute(
                "UPDATE document_revision SET text=?1, created_at=unixepoch()
                 WHERE id=?2 AND NOT EXISTS (SELECT 1 FROM document_revision WHERE parent_id=?2)",
                (text, head.id),
            )?;
            if updated == 1 {
                tx.commit()?;
                self.editable_leaf = previous;
                return Ok(head.id);
            }
        }
        let revision = tx.query_row(
            "INSERT INTO document_revision(parent_id, text, created_at) VALUES (?1, ?2, unixepoch())
             RETURNING id",
            (head.id, text),
            |r| r.get(0),
        )?;
        tx.execute("UPDATE document SET head_id=?1 WHERE id=1", [revision])?;
        prefer_child(&tx, head.id, revision)?;
        tx.commit()?;
        self.editable_leaf = skip_duplicate.then_some(revision);
        Ok(revision)
    }

    pub fn history_head(&self) -> Result<HistoryRevision> {
        Ok(history_head(self.conn())?)
    }

    pub fn history(&self) -> Result<Vec<HistoryRevision>> {
        let mut statement = self.conn().prepare(
            "SELECT r.id, r.parent_id, r.text, r.created_at, c.revision_id IS NOT NULL
             FROM document_revision r LEFT JOIN document_checkpoint c ON c.revision_id=r.id
             ORDER BY r.id",
        )?;
        let revisions = statement.query_map([], HistoryRevision::read)?;
        Ok(revisions.collect::<rusqlite::Result<_>>()?)
    }

    /// Lists the history in revision order without reading snapshot text.
    pub fn history_summary(&self) -> Result<Vec<HistorySummary>> {
        let mut statement = self.conn().prepare(
            "SELECT r.id, r.parent_id, r.created_at, c.revision_id IS NOT NULL
             FROM document_revision r LEFT JOIN document_checkpoint c ON c.revision_id=r.id
             ORDER BY r.id",
        )?;
        let revisions = statement.query_map([], |row| {
            Ok(HistorySummary {
                id: row.get(0)?,
                parent_id: row.get(1)?,
                created_at: row.get(2)?,
                checkpoint: row.get(3)?,
            })
        })?;
        Ok(revisions.collect::<rusqlite::Result<_>>()?)
    }

    /// Read one edit against its actual parent without changing the current revision.
    pub fn history_texts(&self, id: i64) -> Result<(Option<String>, String)> {
        Ok(self.conn().prepare_cached(
            "SELECT p.text, r.text FROM document_revision r
             LEFT JOIN document_revision p ON p.id=r.parent_id WHERE r.id=?1",
        )?.query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?)
    }

    pub fn checkout_revision(&mut self, id: i64) -> Result<HistoryRevision> {
        self.editable_leaf = None;
        let conn = self.conn.as_mut().expect("the connection is only absent inside move_to");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let revision = select_revision(&tx, id)?;
        tx.commit()?;
        Ok(revision)
    }

    /// Marks the current revision as a checkpoint, keeping it as a distinct revision.
    pub fn checkpoint(&mut self) -> Result<()> {
        self.editable_leaf = None;
        self.conn().execute(
            "INSERT OR IGNORE INTO document_checkpoint(revision_id)
             SELECT head_id FROM document WHERE id=1",
            [],
        )?;
        Ok(())
    }

    pub fn undo(&mut self) -> Result<Option<HistoryRevision>> {
        self.editable_leaf = None;
        let conn = self.conn.as_mut().expect("the connection is only absent inside move_to");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let head = history_head(&tx)?;
        let Some(parent_id) = head.parent_id else { return Ok(None) };
        prefer_child(&tx, parent_id, head.id)?;
        let revision = select_revision(&tx, parent_id)?;
        tx.commit()?;
        Ok(Some(revision))
    }

    pub fn redo(&mut self) -> Result<Option<HistoryRevision>> {
        self.editable_leaf = None;
        let conn = self.conn.as_mut().expect("the connection is only absent inside move_to");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let child = tx.query_row(
            "SELECT r.id FROM document d
             JOIN document_revision r ON r.parent_id=d.head_id
             LEFT JOIN document_redo redo ON redo.parent_id=d.head_id
             WHERE d.id=1
             ORDER BY (r.id=redo.child_id) DESC, r.id DESC LIMIT 1",
            [],
            |r| r.get(0),
        ).optional()?;
        let Some(child) = child else { return Ok(None) };
        let revision = select_revision(&tx, child)?;
        tx.commit()?;
        Ok(Some(revision))
    }

    /// Moves or renames the package. The connection is closed first and the WAL
    /// folded into plop.db. An existing package at the target is replaced only
    /// when `replace` is true. On failure the store stays open at the old place.
    pub fn move_to(&mut self, target: &Path, replace: bool) -> Result<()> {
        if target == self.path {
            return Ok(());
        }
        if target.exists() && !replace {
            return Err(StoreError::Exists(target.to_path_buf()));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = self.conn.take().expect("the connection is only absent inside move_to");
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        let _ = conn.close();
        let moved = relocate(&self.path, target, replace);
        let place = if moved.is_ok() { target } else { self.path.as_path() };
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE;
        let reopened = connect(&place.join(DB_FILE), flags)?;
        self.conn = Some(reopened);
        if moved.is_ok() {
            self.path = target.to_path_buf();
        }
        moved
    }
}

fn relocate(from: &Path, to: &Path, replace: bool) -> Result<()> {
    let mut parked = None;
    if to.exists() {
        if !replace {
            return Err(StoreError::Exists(to.to_path_buf()));
        }
        let mut name = to.file_name().unwrap_or_default().to_os_string();
        name.push(".replaced");
        let aside = to.with_file_name(name);
        if aside.exists() {
            fs::remove_dir_all(&aside)?;
        }
        fs::rename(to, &aside)?;
        parked = Some(aside);
    }
    let result = fs::rename(from, to).or_else(|_| copy_then_remove(from, to));
    match (&result, parked) {
        (Ok(()), Some(aside)) => {
            let _ = fs::remove_dir_all(aside);
        }
        (Err(_), Some(aside)) => {
            let _ = fs::remove_dir_all(to);
            let _ = fs::rename(aside, to);
        }
        _ => {}
    }
    result.map_err(StoreError::Io)
}

fn copy_then_remove(from: &Path, to: &Path) -> io::Result<()> {
    fn copy(from: &Path, to: &Path) -> io::Result<()> {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy(&entry.path(), &dest)?;
            } else {
                fs::copy(entry.path(), dest)?;
            }
        }
        Ok(())
    }
    if let Err(e) = copy(from, to) {
        let _ = fs::remove_dir_all(to);
        return Err(e);
    }
    fs::remove_dir_all(from)
}

/// True when the folder looks like a Plop package, without opening it for writing.
pub fn is_package(path: &Path) -> bool {
    path.is_dir() && path.join(DB_FILE).is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "<H1>Caf\u{e9} \u{65e5}\u{672c}\u{8a9e}</H1>\nSome <Bold>bold</Bold> text \u{1f600} &lt; &amp;\n";

    #[test]
    fn save_drop_reopen_and_compare() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let mut store = Store::create(&path).unwrap();
        assert_eq!(store.load_text().unwrap(), "");
        assert_eq!(store.save_text(TEXT).unwrap(), 1);
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.load_text().unwrap(), TEXT);
        assert_eq!(store.revision().unwrap(), 1);
        assert!(store.sources_folder().is_dir());
    }

    #[test]
    fn revision_increases_each_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::create(&dir.path().join("A.plop")).unwrap();
        assert_eq!(s.save_text("a").unwrap(), 1);
        assert_eq!(s.save_text("b").unwrap(), 2);
    }

    #[test]
    fn branching_preserves_both_paths_and_the_preferred_redo_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let mut store = Store::create(&path).unwrap();
        let first = store.save_edit("first", false).unwrap();
        let second = store.save_edit("second", false).unwrap();
        assert_eq!(store.undo().unwrap().unwrap().id, first);
        let alternative = store.save_edit("alternative", false).unwrap();
        assert_eq!(store.undo().unwrap().unwrap().id, first);
        assert_eq!(store.redo().unwrap().unwrap().id, alternative);
        assert_eq!(store.checkout_revision(second).unwrap().text, "second");
        assert_eq!(store.undo().unwrap().unwrap().id, first);
        drop(store);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.history_head().unwrap().id, first);
        assert_eq!(store.redo().unwrap().unwrap().id, second);
        assert!(store.redo().unwrap().is_none());
        assert_eq!(store.revision().unwrap(), alternative);
        let revisions = store.history().unwrap();
        assert_eq!(
            revisions.iter().map(|r| (r.id, r.parent_id)).collect::<Vec<_>>(),
            vec![(0, None), (first, Some(0)), (second, Some(first)), (alternative, Some(first))]
        );
        assert_eq!(revisions[3].text, "alternative");
        assert_eq!(store.history_texts(0).unwrap(), (None, String::new()));
        assert_eq!(store.history_texts(alternative).unwrap(), (Some("first".into()), "alternative".into()));
        assert_eq!(store.history_head().unwrap().id, second);
    }

    #[test]
    fn edits_extend_only_unmarked_leaves_and_checkpoints_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let mut store = Store::create(&path).unwrap();
        assert_eq!(store.save_edit("", true).unwrap(), 0);
        let first = store.save_edit("one", true).unwrap();
        assert_eq!(first, 1);
        assert_eq!(store.save_edit("one", false).unwrap(), first);
        assert_eq!(store.save_edit("one two", true).unwrap(), first);
        store.checkpoint().unwrap();
        store.checkpoint().unwrap();
        let second = store.save_edit("one two three", true).unwrap();
        assert_eq!(second, 2);
        store.checkout_revision(0).unwrap();
        let sibling = store.save_edit("another branch", true).unwrap();
        assert_eq!(sibling, 3);
        drop(store);

        let mut store = Store::open(&path).unwrap();
        let checkpoint = store.checkout_revision(first).unwrap();
        assert!(checkpoint.checkpoint);
        assert_eq!(checkpoint.text, "one two");
        assert_eq!(store.redo().unwrap().unwrap().id, second);
        let summary = store.history_summary().unwrap();
        assert_eq!(summary.len(), 4);
        assert_eq!(
            summary[1],
            HistorySummary {
                id: checkpoint.id,
                parent_id: checkpoint.parent_id,
                created_at: checkpoint.created_at,
                checkpoint: true,
            }
        );
    }

    #[test]
    fn a_restored_or_reopened_leaf_cannot_be_coalesced_away() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let mut store = Store::create(&path).unwrap();
        let first = store.save_edit("one", false).unwrap();
        store.undo().unwrap();
        store.redo().unwrap();
        let second = store.save_edit("two", true).unwrap();
        drop(store);
        let mut store = Store::open(&path).unwrap();
        store.save_edit("three", true).unwrap();
        assert_eq!(store.checkout_revision(first).unwrap().text, "one");
        assert_eq!(store.checkout_revision(second).unwrap().text, "two");
    }

    #[test]
    fn trying_to_extend_a_nonleaf_creates_a_branch() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::create(&dir.path().join("A.plop")).unwrap();
        let first = store.save_edit("first", false).unwrap();
        let second = store.save_edit("second", false).unwrap();
        store.checkout_revision(first).unwrap();
        let third = store.save_edit("third", true).unwrap();
        assert_eq!(store.history_head().unwrap().parent_id, Some(first));
        assert_eq!(store.checkout_revision(first).unwrap().text, "first");
        assert_eq!(store.checkout_revision(second).unwrap().text, "second");
        assert_eq!(store.checkout_revision(third).unwrap().text, "third");
    }

    #[test]
    fn create_refuses_an_existing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("keep.txt"), "x").unwrap();
        assert!(matches!(Store::create(&path), Err(StoreError::Exists(_))));
        assert!(path.join("keep.txt").exists());
    }

    #[test]
    fn opening_problems_are_clear_and_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("none.plop");
        assert!(matches!(Store::open(&missing), Err(StoreError::Missing(_))));
        assert!(!missing.exists());

        let plain = dir.path().join("plain.plop");
        fs::create_dir(&plain).unwrap();
        assert!(matches!(Store::open(&plain), Err(StoreError::NotAPackage(_))));

        let bad = dir.path().join("bad.plop");
        fs::create_dir(&bad).unwrap();
        let junk = b"this is not a database at all, it is just some bytes".repeat(40);
        fs::write(bad.join(DB_FILE), &junk).unwrap();
        assert!(matches!(Store::open(&bad), Err(StoreError::Corrupt(_))));
        assert_eq!(fs::read(bad.join(DB_FILE)).unwrap(), junk);
    }

    #[test]
    fn a_newer_version_is_refused_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let mut s = Store::create(&path).unwrap();
        s.save_text("keep").unwrap();
        s.conn().execute("UPDATE store_meta SET value='99' WHERE key='store_version'", []).unwrap();
        drop(s);
        assert!(matches!(Store::open(&path), Err(StoreError::TooNew(_))));
        let raw = Connection::open(path.join(DB_FILE)).unwrap();
        let text = history_head(&raw).unwrap().text;
        assert_eq!(text, "keep");
    }

    #[test]
    fn another_connection_can_add_tables_and_the_store_still_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let mut s = Store::create(&path).unwrap();
        let other = connect(&path.join(DB_FILE), OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
        other.execute_batch("CREATE TABLE IF NOT EXISTS chunk(id INTEGER PRIMARY KEY, body TEXT);").unwrap();
        s.save_text("while open").unwrap();
        drop(other);
        drop(s);
        assert_eq!(Store::open(&path).unwrap().load_text().unwrap(), "while open");
    }

    #[test]
    fn moving_keeps_text_and_sources_and_leaves_no_old_folder() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("A.plop");
        let to = dir.path().join("sub").join("B.plop");
        let mut s = Store::create(&from).unwrap();
        s.save_text(TEXT).unwrap();
        fs::write(s.sources_folder().join("note.txt"), "n").unwrap();
        s.move_to(&to, false).unwrap();
        assert!(!from.exists());
        assert_eq!(s.path(), to);
        assert_eq!(s.save_text("after").unwrap(), 2);
        drop(s);
        let s = Store::open(&to).unwrap();
        assert_eq!(s.load_text().unwrap(), "after");
        assert!(to.join("sources/note.txt").exists());
        assert!(!to.join("plop.db-wal").exists() || fs::metadata(to.join("plop.db-wal")).unwrap().len() == 0);
    }

    #[test]
    fn moving_never_replaces_unless_asked() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("A.plop");
        let b = dir.path().join("B.plop");
        let mut sa = Store::create(&a).unwrap();
        sa.save_text("from a").unwrap();
        let mut sb = Store::create(&b).unwrap();
        sb.save_text("from b").unwrap();
        drop(sb);
        assert!(matches!(sa.move_to(&b, false), Err(StoreError::Exists(_))));
        assert_eq!(sa.path(), a);
        assert_eq!(sa.load_text().unwrap(), "from a");
        assert_eq!(Store::open(&b).unwrap().load_text().unwrap(), "from b");
        sa.move_to(&b, true).unwrap();
        assert_eq!(Store::open(&b).unwrap().load_text().unwrap(), "from a");
        assert!(!a.exists());
        assert!(!dir.path().join("B.plop.replaced").exists());
    }
}
