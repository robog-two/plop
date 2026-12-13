//! Limits for importing and indexing, in one place so that anything heavy
//! added later keeps to them. The model's own limits live in `plop-embed`,
//! next to the model, and are passed on here.

pub use plop_embed::resources::*;

use std::io::{self, Read};
use std::path::Path;

/// The largest plain text or Markdown file that is indexed. All of it becomes
/// passages, and this is already several long books.
pub const MAX_TEXT_BYTES: u64 = 16 * 1024 * 1024;
/// The largest file of any other kind, such as a PDF or a book, much of which
/// is pictures and fonts. Extraction holds the whole file in memory.
pub const MAX_SOURCE_BYTES: u64 = 512 * 1024 * 1024;

/// The size limit for a file with this lowercase extension.
pub fn max_source_bytes(extension: &str) -> u64 {
    match extension {
        "txt" | "text" | "md" | "markdown" => MAX_TEXT_BYTES,
        _ => MAX_SOURCE_BYTES,
    }
}

/// The whole file, or `None` when it holds more than `max` bytes, in which
/// case no more than that is read.
pub fn read_up_to(path: &Path, max: u64) -> io::Result<Option<Vec<u8>>> {
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    if size > max {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    // The limit holds even if the file grows while it is read.
    file.take(max + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_over_the_limit_is_not_loaded() {
        let path = std::env::temp_dir().join(format!("plop-read-up-to-{}", std::process::id()));
        std::fs::write(&path, b"12345").unwrap();
        assert_eq!(read_up_to(&path, 5).unwrap().as_deref(), Some(b"12345".as_slice()));
        assert_eq!(read_up_to(&path, 4).unwrap(), None);
        std::fs::remove_file(&path).unwrap();
        assert!(read_up_to(&path, 4).is_err());
    }

    #[test]
    fn text_files_have_the_lower_limit() {
        assert_eq!(max_source_bytes("md"), MAX_TEXT_BYTES);
        assert_eq!(max_source_bytes("pdf"), MAX_SOURCE_BYTES);
    }
}
