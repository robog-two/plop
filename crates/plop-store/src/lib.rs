//! A Plop document is a folder ending in .plop. It holds plop.db and a
//! sources folder. This crate owns the document text and the package folder.
//! Other crates open the same plop.db through their own connections, so this
//! one uses WAL and a busy timeout, creates its tables only if missing, and
//! keeps its version in store_meta rather than in the SQLite user_version.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

pub const DB_FILE: &str = "plop.db";
pub const SOURCES_FOLDER: &str = "sources";
pub const SCHEMA_VERSION: i64 = 1;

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

pub struct Store {
    conn: Option<Connection>,
    path: PathBuf,
}

fn connect(db: &Path, flags: OpenFlags) -> Result<Connection> {
    let conn = Connection::open_with_flags(db, flags)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS store_meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS document(
             id INTEGER PRIMARY KEY CHECK(id=1), text TEXT NOT NULL, revision INTEGER NOT NULL);
         INSERT OR IGNORE INTO document(id, text, revision) VALUES (1, '', 0);",
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO store_meta(key, value) VALUES ('store_version', ?1)",
        [SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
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
            let conn = connect(
                &path.join(DB_FILE),
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
            )?;
            conn.pragma_update(None, "journal_mode", "WAL")?;
            create_tables(&conn)?;
            Ok(conn)
        })();
        match made {
            Ok(conn) => Ok(Store { conn: Some(conn), path: path.to_path_buf() }),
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
        let conn = connect(&db, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(|_| StoreError::Corrupt(path.to_path_buf()))?;
        let has_meta: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('store_meta','document')", [], |r| r.get(0))
            .map_err(corrupt)?;
        if has_meta != 2 {
            return Err(StoreError::NotAPackage(path.to_path_buf()));
        }
        let version: Option<String> = conn
            .query_row("SELECT value FROM store_meta WHERE key='store_version'", [], |r| r.get(0))
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
            .map_err(corrupt)?;
        match version.and_then(|v| v.parse::<i64>().ok()) {
            None => return Err(StoreError::Corrupt(path.to_path_buf())),
            Some(v) if v > SCHEMA_VERSION => return Err(StoreError::TooNew(path.to_path_buf())),
            Some(_) => {}
        }
        let rows: i64 = conn.query_row("SELECT count(*) FROM document WHERE id=1", [], |r| r.get(0)).map_err(corrupt)?;
        if rows != 1 {
            return Err(StoreError::Corrupt(path.to_path_buf()));
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let _ = fs::create_dir_all(path.join(SOURCES_FOLDER));
        Ok(Store { conn: Some(conn), path: path.to_path_buf() })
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
        Ok(self.conn().query_row("SELECT text FROM document WHERE id=1", [], |r| r.get(0))?)
    }

    pub fn revision(&self) -> Result<i64> {
        Ok(self.conn().query_row("SELECT revision FROM document WHERE id=1", [], |r| r.get(0))?)
    }

    /// Writes the text in one transaction and returns the new revision.
    pub fn save_text(&mut self, text: &str) -> Result<i64> {
        let conn = self.conn.as_mut().expect("the connection is only absent inside move_to");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("UPDATE document SET text=?1, revision=revision+1 WHERE id=1", [text])?;
        let revision = tx.query_row("SELECT revision FROM document WHERE id=1", [], |r| r.get(0))?;
        tx.commit()?;
        Ok(revision)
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
        let text: String = raw.query_row("SELECT text FROM document", [], |r| r.get(0)).unwrap();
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
