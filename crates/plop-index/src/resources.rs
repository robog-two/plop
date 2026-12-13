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

/// Memory that the extractions under way may need between them, as estimated by
/// `extraction_cost`. Sized for an 18 GB Mac.
pub const MEMORY_BUDGET: u64 = 1536 * 1024 * 1024;

/// About how much memory extracting a file of this size takes: the file
/// itself, the copy and caches an importer keeps, and the text that comes out.
/// Anything heavier added to extraction, such as reading pictures of pages,
/// is counted here.
pub fn extraction_cost(file_bytes: u64) -> u64 {
    64 * 1024 * 1024 + file_bytes.saturating_mul(3)
}

/// Memory that reading a pictured page takes, however long the scan: one
/// picture of at most 9 MB, Vision's models and what PDFKit keeps of a page.
/// About 200 MB was measured. Held only while a turn of a scan runs.
pub const RECOGNITION_MEMORY: u64 = 384 * 1024 * 1024;
/// Pages of a scan read before other scans get a turn, and before the file is
/// opened afresh.
pub const SCAN_PAGES_PER_TURN: usize = 10;

/// Extractions that run at once, across all open documents. A third of the
/// cores the model leaves, 1 to 3. That is 3 on an 11 core Mac, which with the
/// model's 2 threads leaves 6 cores free.
pub fn extraction_slots() -> usize {
    slots_for(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2), model_threads())
}

fn slots_for(cores: usize, model: usize) -> usize {
    (cores.saturating_sub(model) / 3).clamp(1, 3)
}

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
    fn few_extractions_run_at_once() {
        assert_eq!([(2, 1), (4, 1), (8, 2), (11, 2), (24, 4)].map(|(c, m)| slots_for(c, m)), [1, 1, 2, 3, 3]);
    }

    #[test]
    fn usual_books_share_the_budget_and_the_largest_file_does_not() {
        assert!(extraction_slots() as u64 * extraction_cost(20 * 1024 * 1024) <= MEMORY_BUDGET);
        assert!(extraction_cost(MAX_SOURCE_BYTES) > MEMORY_BUDGET);
    }

    #[test]
    fn text_files_have_the_lower_limit() {
        assert_eq!(max_source_bytes("md"), MAX_TEXT_BYTES);
        assert_eq!(max_source_bytes("pdf"), MAX_SOURCE_BYTES);
    }
}
