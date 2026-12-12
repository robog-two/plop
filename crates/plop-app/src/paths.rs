//! Where the sample document package is found.

use std::path::{Path, PathBuf};

pub const SAMPLE_NAME: &str = "Sample.plop";

/// Picks the sample package. An explicit path wins. Inside an app bundle the
/// package sits in Resources. Otherwise it is the one the bundle script builds
/// under the project's target folder.
pub fn find_sample_package(
    explicit: Option<&str>,
    exe: &Path,
    project_dir: &Path,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(path) = explicit.filter(|p| !p.is_empty()) {
        return PathBuf::from(path);
    }
    if let Some(contents) = exe.parent().and_then(Path::parent) {
        let in_bundle = contents.join("Resources").join(SAMPLE_NAME);
        if exists(&in_bundle) {
            return in_bundle;
        }
    }
    project_dir.join("target").join("m0").join(SAMPLE_NAME)
}

pub fn sources_folder(package: &Path) -> PathBuf {
    package.join("sources")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_path_wins() {
        let found = find_sample_package(Some("/x/A.plop"), Path::new("/a/Plop.app/Contents/MacOS/plop"), Path::new("/p"), |_| true);
        assert_eq!(found, PathBuf::from("/x/A.plop"));
    }

    #[test]
    fn an_empty_explicit_path_is_ignored() {
        let found = find_sample_package(Some(""), Path::new("/a/bin/plop"), Path::new("/p"), |_| false);
        assert_eq!(found, PathBuf::from("/p/target/m0/Sample.plop"));
    }

    #[test]
    fn a_bundle_uses_its_own_resources() {
        let exe = Path::new("/a/Plop.app/Contents/MacOS/plop-app");
        let found = find_sample_package(None, exe, Path::new("/p"), |p| p == Path::new("/a/Plop.app/Contents/Resources/Sample.plop"));
        assert_eq!(found, PathBuf::from("/a/Plop.app/Contents/Resources/Sample.plop"));
    }

    #[test]
    fn a_bundle_without_the_package_falls_back_to_the_project() {
        let exe = Path::new("/a/Plop.app/Contents/MacOS/plop-app");
        let found = find_sample_package(None, exe, Path::new("/p"), |_| false);
        assert_eq!(found, PathBuf::from("/p/target/m0/Sample.plop"));
    }

    #[test]
    fn sources_live_inside_the_package() {
        assert_eq!(sources_folder(Path::new("/x/A.plop")), PathBuf::from("/x/A.plop/sources"));
    }
}
