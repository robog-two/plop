//! Where documents live and which one opens at launch. No window needed.

use std::fs;
use std::path::{Path, PathBuf};

pub const SUPPORT_ENV: &str = "PLOP_SUPPORT_DIR";
const UNTITLED_FILE: &str = "Untitled.plop";
const LAST_FILE: &str = "last-document.txt";
const EXTENSION: &str = "plop";

/// The folder for the untitled document and the last-open record. The
/// environment variable wins, which keeps tests and trial runs away from the
/// real folder.
pub fn support_dir(env: Option<&str>, home: Option<&Path>) -> PathBuf {
    if let Some(dir) = env.filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    home.unwrap_or(Path::new(".")).join("Library").join("Application Support").join("Plop")
}

pub fn untitled_package(support: &Path) -> PathBuf {
    support.join(UNTITLED_FILE)
}

/// True for the documents the app keeps for itself, such as Untitled.plop and
/// Untitled 2.plop, which have not been saved to a place the writer chose.
pub fn is_untitled(package: &Path, support: &Path) -> bool {
    package.parent() == Some(support)
        && package.file_stem().is_some_and(|s| s.to_string_lossy().starts_with("Untitled"))
}

/// A path in the support folder for a new untitled document that does not exist yet.
pub fn fresh_untitled(support: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let first = untitled_package(support);
    if !exists(&first) {
        return first;
    }
    (2..)
        .map(|n| support.join(format!("Untitled {n}.plop")))
        .find(|p| !exists(p))
        .expect("an unused name exists")
}

/// The name shown in the window title, without the .plop ending.
pub fn display_name(package: &Path) -> String {
    package.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

pub fn read_last(support: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(support.join(LAST_FILE)).ok()?;
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| PathBuf::from(line))
}

pub fn write_last(support: &Path, package: &Path) -> std::io::Result<()> {
    fs::create_dir_all(support)?;
    let temp = support.join(format!("{LAST_FILE}.new"));
    fs::write(&temp, package.to_string_lossy().as_bytes())?;
    fs::rename(temp, support.join(LAST_FILE))
}

/// Which package to try at launch: an explicit one, else the last one that was
/// open, else the untitled one.
pub fn start_package(explicit: Option<&str>, last: Option<PathBuf>, support: &Path) -> PathBuf {
    if let Some(path) = explicit.filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    last.unwrap_or_else(|| untitled_package(support))
}

/// Which package a new blank document uses: an existing untitled one that is
/// still empty, else a fresh untitled name. Never the last open document.
pub fn blank_package(support: &Path, exists: impl Fn(&Path) -> bool, is_empty: impl Fn(&Path) -> bool) -> PathBuf {
    let mut n = 1;
    loop {
        let path = if n == 1 { untitled_package(support) } else { support.join(format!("Untitled {n}.plop")) };
        if !exists(&path) || is_empty(&path) {
            return path;
        }
        n += 1;
    }
}

/// Result of turning a name from the save panel into a package path.
#[derive(Debug, PartialEq, Eq)]
pub struct SaveTarget {
    pub path: PathBuf,
    /// The panel already asked about replacing, and what is there is a Plop
    /// package, so replacing is what the writer chose.
    pub replace: bool,
    /// The target exists but may not be replaced.
    pub blocked: bool,
}

pub fn save_target(chosen: &Path, exists: bool, is_package: bool) -> SaveTarget {
    let has_ending = chosen.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
    if has_ending {
        SaveTarget { path: chosen.to_path_buf(), replace: exists && is_package, blocked: exists && !is_package }
    } else {
        // The panel asked about the name without the ending, so a clash with the
        // longer name was never confirmed.
        let mut name = chosen.as_os_str().to_os_string();
        name.push(".");
        name.push(EXTENSION);
        let path = PathBuf::from(name);
        SaveTarget { blocked: path.exists(), path, replace: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_overrides_the_support_folder() {
        assert_eq!(support_dir(Some("/t/x"), Some(Path::new("/Users/a"))), PathBuf::from("/t/x"));
        assert_eq!(
            support_dir(None, Some(Path::new("/Users/a"))),
            PathBuf::from("/Users/a/Library/Application Support/Plop")
        );
        assert_eq!(support_dir(Some(""), Some(Path::new("/h"))), PathBuf::from("/h/Library/Application Support/Plop"));
    }

    #[test]
    fn start_prefers_explicit_then_last_then_untitled() {
        let s = Path::new("/s");
        assert_eq!(start_package(Some("/x/A.plop"), Some("/l.plop".into()), s), PathBuf::from("/x/A.plop"));
        assert_eq!(start_package(None, Some("/l.plop".into()), s), PathBuf::from("/l.plop"));
        assert_eq!(start_package(Some(""), None, s), PathBuf::from("/s/Untitled.plop"));
    }

    #[test]
    fn the_last_document_is_remembered() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_last(dir.path()), None);
        write_last(dir.path(), Path::new("/a/B C.plop")).unwrap();
        assert_eq!(read_last(dir.path()), Some(PathBuf::from("/a/B C.plop")));
    }

    #[test]
    fn names_show_without_the_ending() {
        assert_eq!(display_name(Path::new("/a/My Essay.plop")), "My Essay");
        assert!(is_untitled(Path::new("/s/Untitled.plop"), Path::new("/s")));
        assert!(is_untitled(Path::new("/s/Untitled 2.plop"), Path::new("/s")));
        assert!(!is_untitled(Path::new("/a/Untitled.plop"), Path::new("/s")));
        assert!(!is_untitled(Path::new("/s/Essay.plop"), Path::new("/s")));
    }

    #[test]
    fn a_fresh_untitled_name_skips_taken_ones() {
        let s = Path::new("/s");
        assert_eq!(fresh_untitled(s, |_| false), PathBuf::from("/s/Untitled.plop"));
        let taken = |p: &Path| p == Path::new("/s/Untitled.plop") || p == Path::new("/s/Untitled 2.plop");
        assert_eq!(fresh_untitled(s, taken), PathBuf::from("/s/Untitled 3.plop"));
    }

    #[test]
    fn launch_reopens_the_last_document_but_reopen_starts_blank() {
        let s = Path::new("/s");
        let last = Some(PathBuf::from("/a/Essay.plop"));
        assert_eq!(start_package(None, last, s), PathBuf::from("/a/Essay.plop"));
        let taken = |p: &Path| p == Path::new("/s/Untitled.plop");
        assert_eq!(blank_package(s, taken, |_| false), PathBuf::from("/s/Untitled 2.plop"));
        assert_eq!(blank_package(s, taken, |_| true), PathBuf::from("/s/Untitled.plop"));
        assert_eq!(blank_package(s, |_| false, |_| false), PathBuf::from("/s/Untitled.plop"));
    }

    #[test]
    fn save_targets_never_replace_unasked() {
        let t = save_target(Path::new("/a/B.plop"), false, false);
        assert_eq!((t.replace, t.blocked), (false, false));
        let t = save_target(Path::new("/a/B.plop"), true, true);
        assert_eq!((t.replace, t.blocked), (true, false));
        let t = save_target(Path::new("/a/B.plop"), true, false);
        assert_eq!((t.replace, t.blocked), (false, true));
        let t = save_target(Path::new("/nonexistent-dir/B"), false, false);
        assert_eq!(t.path, PathBuf::from("/nonexistent-dir/B.plop"));
        assert!(!t.replace && !t.blocked);
    }
}
