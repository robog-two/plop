//! Places inside a document package.

use std::path::{Path, PathBuf};

pub fn sources_folder(package: &Path) -> PathBuf {
    package.join("sources")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_live_inside_the_package() {
        assert_eq!(sources_folder(Path::new("/x/A.plop")), PathBuf::from("/x/A.plop/sources"));
    }
}
