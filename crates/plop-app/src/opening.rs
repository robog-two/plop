//! Which documents to open when the system hands the app files, and whether a
//! document is already open. No window needed.

use std::path::{Component, Path, PathBuf};

/// The file paths in a list of URLs from the system. Other kinds of URL are
/// left out.
pub fn urls_to_paths(urls: &[String]) -> Vec<PathBuf> {
    urls.iter().filter_map(|u| url_to_path(u)).collect()
}

fn url_to_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // An optional host (usually empty or localhost) comes before the path.
    let path = &rest[rest.find('/')?..];
    let decoded = percent_decode(path)?;
    Some(clean(Path::new(&decoded)))
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The path without a trailing slash or `.` parts.
pub fn clean(path: &Path) -> PathBuf {
    path.components().filter(|c| !matches!(c, Component::CurDir)).collect()
}

/// A path that names the same place however it was written: symlinks and
/// /private resolved when the path exists, else just cleaned.
pub fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| clean(path))
}

pub fn has_plop_ending(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("plop"))
}

/// True when both paths are the same document. Resolved paths are compared,
/// then the files themselves, which also catches different upper and lower case
/// spellings on a disk that ignores case.
pub fn same_document(a: &Path, b: &Path) -> bool {
    let (ra, rb) = (resolve(a), resolve(b));
    if ra == rb {
        return true;
    }
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(&ra), std::fs::metadata(&rb)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenAction {
    /// Make a window for it.
    Open,
    /// It is already open in the window at this index: bring that forward.
    Focus(usize),
    /// Not something to open at all.
    Refuse,
}

/// What to do with a wanted document, given the paths of the open ones.
pub fn open_action(wanted: &Path, open: &[PathBuf]) -> OpenAction {
    if let Some(i) = open.iter().position(|p| same_document(wanted, p)) {
        return OpenAction::Focus(i);
    }
    if has_plop_ending(wanted) {
        OpenAction::Open
    } else {
        OpenAction::Refuse
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        let urls = vec![
            "file:///Users/a/My%20Essay.plop/".to_string(),
            "https://example.com/x.plop".to_string(),
            "file://localhost/tmp/B%C3%A9.plop".to_string(),
            "file:///bad%zz.plop".to_string(),
        ];
        assert_eq!(
            urls_to_paths(&urls),
            vec![PathBuf::from("/Users/a/My Essay.plop"), PathBuf::from("/tmp/B\u{e9}.plop")]
        );
    }

    #[test]
    fn a_trailing_slash_does_not_make_a_different_document() {
        assert!(same_document(Path::new("/nope/A.plop/"), Path::new("/nope/A.plop")));
        assert!(!same_document(Path::new("/nope/A.plop"), Path::new("/nope/B.plop")));
    }

    #[test]
    fn links_and_private_prefix_name_the_same_document() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("A.plop");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("Link.plop");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(same_document(&real, &link));
        let canonical = std::fs::canonicalize(&real).unwrap();
        assert!(same_document(&real, &canonical));
        if let Ok(rest) = Path::new("/private/tmp").strip_prefix("/private") {
            // /tmp is a link to /private/tmp on a Mac.
            let a = Path::new("/").join(rest);
            assert!(same_document(&a, Path::new("/private/tmp")) || !a.exists());
        }
    }

    #[test]
    fn the_same_path_twice_opens_once() {
        // The first request is reserved before its window exists, so the
        // second sees it among the taken packages.
        let wanted = [PathBuf::from("/x/A.plop"), PathBuf::from("/x/A.plop/")];
        let mut taken: Vec<PathBuf> = Vec::new();
        let mut windows = 0;
        for path in &wanted {
            if open_action(path, &taken) == OpenAction::Open {
                windows += 1;
                taken.push(path.clone());
            }
        }
        assert_eq!(windows, 1);
    }

    #[test]
    fn open_documents_are_focused_not_doubled() {
        let open = vec![PathBuf::from("/x/A.plop"), PathBuf::from("/x/B.plop")];
        assert_eq!(open_action(Path::new("/x/B.plop/"), &open), OpenAction::Focus(1));
        assert_eq!(open_action(Path::new("/x/C.plop"), &open), OpenAction::Open);
        assert_eq!(open_action(Path::new("/x/C.txt"), &open), OpenAction::Refuse);
        assert_eq!(open_action(Path::new("/x/C.PLOP"), &[]), OpenAction::Open);
    }
}
