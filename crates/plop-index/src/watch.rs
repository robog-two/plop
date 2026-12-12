//! Keeping the index in step with the document's `sources/` folder.
//!
//! `plan` is a pure comparison of what is in the folder with what the
//! database knows. The rest of this file lists the folder and wakes the
//! indexer when something may have changed. A wake only means "compare
//! again", so a missed or merged event costs nothing.
//!
//! Subfolders are read down to `MAX_DEPTH`, so a file moved into one is
//! recognised as moved. Hidden files and folders, temporary and partial
//! downloads, and links are left out.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const MAX_DEPTH: usize = 4;

/// A file must have kept its modified time this long before it is read.
pub const SETTLE: Duration = Duration::from_secs(2);

/// A file found in the folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Relative to the package folder, such as `sources/a.txt`.
    pub path: String,
    pub size: i64,
    /// Nanoseconds since the epoch.
    pub mtime: i64,
    /// Size and modified time have stopped changing, so the file is fully
    /// copied. Unsettled files are left alone until a later comparison.
    pub settled: bool,
}

/// What the database holds for one source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: i64,
    pub path: String,
    pub size: Option<i64>,
    pub mtime: Option<i64>,
}

/// A file already read and known to need nothing: a second copy of an
/// indexed file, or one that could not be read. Not looked at again until its
/// size or modified time changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub path: String,
    pub size: i64,
    pub mtime: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Read the file and compare its hash: it is new, edited, or has no
    /// stored size and time yet.
    Inspect { path: String },
    /// The source's file is not in the folder.
    Missing { id: i64 },
}

/// The folder listing and the records in, the actions out. Never looks at
/// the disk. Files that are not settled produce no action.
pub fn plan(listing: &[Entry], records: &[Record], known: &[Known]) -> Vec<Action> {
    let mut actions = Vec::new();
    let in_folder: HashSet<&str> = listing.iter().map(|e| e.path.as_str()).collect();
    for e in listing {
        if !e.settled {
            continue;
        }
        let unchanged = match records.iter().find(|r| r.path == e.path) {
            Some(r) => r.size == Some(e.size) && r.mtime == Some(e.mtime),
            None => known.iter().any(|k| k.path == e.path && k.size == e.size && k.mtime == e.mtime),
        };
        if !unchanged {
            actions.push(Action::Inspect { path: e.path.clone() });
        }
    }
    for r in records {
        if !in_folder.contains(r.path.as_str()) {
            actions.push(Action::Missing { id: r.id });
        }
    }
    actions
}

/// Names that are never sources: hidden files, editor and download leftovers.
pub fn ignored_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    name.starts_with('.')
        || name.starts_with("~$")
        || name.starts_with('#')
        || lower.ends_with('~')
        || [".part", ".partial", ".crdownload", ".download", ".opdownload", ".tmp", ".temp", ".swp", ".icloud"]
            .iter()
            .any(|s| lower.ends_with(s))
}

pub fn stat_of(meta: &std::fs::Metadata) -> (i64, i64) {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    (meta.len() as i64, mtime)
}

/// Lists the files under `<package>/sources`. Any error, including a missing
/// folder, is returned so the caller changes nothing. `earlier` holds what the
/// previous listing saw, to tell whether a file is still being written.
pub fn list_folder(package: &Path, earlier: &[Entry], now: SystemTime) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    walk(package, &package.join("sources"), 0, earlier, now, &mut out)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(package: &Path, dir: &Path, depth: usize, earlier: &[Entry], now: SystemTime, out: &mut Vec<Entry>) -> std::io::Result<()> {
    for item in std::fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        if ignored_name(&name) {
            continue;
        }
        let meta = item.metadata()?;
        let kind = item.file_type()?;
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                walk(package, &item.path(), depth + 1, earlier, now, out)?;
            }
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let Ok(rel) = item.path().strip_prefix(package).map(|p| p.to_string_lossy().into_owned()) else { continue };
        let (size, mtime) = stat_of(&meta);
        let age = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).unwrap_or(Duration::ZERO);
        let steady = earlier.iter().find(|e| e.path == rel).map(|e| e.size == size && e.mtime == mtime).unwrap_or(true);
        out.push(Entry { path: rel, size, mtime, settled: age >= SETTLE && steady });
    }
    Ok(())
}

/// An FSEvents watch on the package folder. Each event under `sources/` sends
/// a unit on `wake`. The package folder is watched, not `sources/`, so the
/// watch survives the folder being removed and made again. Dropping this
/// stops the watch.
pub struct FolderWatch {
    _watcher: notify::RecommendedWatcher,
}

impl FolderWatch {
    pub fn start(package: &Path, wake: Sender<()>) -> notify::Result<FolderWatch> {
        use notify::{RecursiveMode, Watcher};
        // Events carry real paths, so compare against the real folder.
        let real: PathBuf = package.canonicalize().unwrap_or_else(|_| package.to_path_buf());
        let sources = real.join("sources");
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let relevant = match res {
                Ok(ev) => ev.paths.is_empty() || ev.paths.iter().any(|p| p.starts_with(&sources)),
                Err(_) => true,
            };
            if relevant {
                let _ = wake.send(());
            }
        })?;
        watcher.watch(&real, RecursiveMode::Recursive)?;
        Ok(FolderWatch { _watcher: watcher })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(path: &str, size: i64, mtime: i64, settled: bool) -> Entry {
        Entry { path: path.into(), size, mtime, settled }
    }
    fn r(id: i64, path: &str, size: Option<i64>, mtime: Option<i64>) -> Record {
        Record { id, path: path.into(), size, mtime }
    }

    #[test]
    fn unchanged_files_need_nothing() {
        let l = [e("sources/a.txt", 5, 9, true)];
        assert!(plan(&l, &[r(1, "sources/a.txt", Some(5), Some(9))], &[]).is_empty());
    }

    #[test]
    fn new_edited_and_unstamped_files_are_inspected() {
        let l = [e("sources/new.txt", 1, 1, true), e("sources/a.txt", 6, 9, true), e("sources/b.txt", 2, 2, true)];
        let rec = [r(1, "sources/a.txt", Some(5), Some(9)), r(2, "sources/b.txt", None, None)];
        let paths: Vec<_> = plan(&l, &rec, &[]).into_iter().map(|a| a).collect();
        assert_eq!(
            paths,
            vec![
                Action::Inspect { path: "sources/new.txt".into() },
                Action::Inspect { path: "sources/a.txt".into() },
                Action::Inspect { path: "sources/b.txt".into() },
            ]
        );
    }

    #[test]
    fn missing_records_are_reported_and_unsettled_files_wait() {
        let l = [e("sources/copying.txt", 1, 1, false)];
        let rec = [r(7, "sources/gone.txt", Some(1), Some(1)), r(8, "sources/copying.txt", Some(1), Some(0))];
        assert_eq!(plan(&l, &rec, &[]), vec![Action::Missing { id: 7 }]);
    }

    #[test]
    fn an_empty_listing_with_records_reports_each_missing() {
        let rec = [r(1, "sources/a", None, None), r(2, "sources/b", None, None)];
        assert_eq!(plan(&[], &rec, &[]), vec![Action::Missing { id: 1 }, Action::Missing { id: 2 }]);
    }

    #[test]
    fn known_files_are_skipped_until_they_change() {
        let k = [Known { path: "sources/copy.txt".into(), size: 3, mtime: 4 }];
        assert!(plan(&[e("sources/copy.txt", 3, 4, true)], &[], &k).is_empty());
        assert_eq!(plan(&[e("sources/copy.txt", 3, 5, true)], &[], &k).len(), 1);
    }

    #[test]
    fn hidden_and_partial_names_are_ignored() {
        for n in [".DS_Store", "x.crdownload", "x.part", "~$doc.docx", "notes.txt~", "a.download", ".hidden.txt"] {
            assert!(ignored_name(n), "{n}");
        }
        for n in ["book.epub", "notes.txt", "a.pdf", "noext"] {
            assert!(!ignored_name(n), "{n}");
        }
    }
}
