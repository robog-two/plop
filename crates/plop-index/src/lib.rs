//! Indexing and search of the sources behind a document.
//!
//! Text goes in through an `Importer`, is split into paragraphs and
//! sentences, stored in the document's plop.db, embedded in a random order by
//! a background thread, and searched for passages related to what the user is
//! writing. Everything runs on this machine.

pub mod db;
pub mod epub;
pub mod import;
pub mod markup;
#[cfg(target_os = "macos")]
mod ocr;
pub mod ocr_layout;
#[cfg(target_os = "macos")]
pub mod pdf;
pub mod pdftext;
pub mod pool;
pub mod resources;
pub mod search;
pub mod split;
#[cfg(all(test, target_os = "macos"))]
mod testpdf;
pub mod watch;
pub mod worker;

pub use import::{Extracted, ExtractedParagraph, Importer, MarkdownImporter, PlainTextImporter};
pub use search::{Hit, Query, Searcher, MIN_SCORE};
pub use worker::{Indexer, Progress};

/// A short stable hash of text, as 16 hex digits (FNV-1a, 64 bit). Used for
/// the keys of vectors and dismissals, so it must never change.
pub fn hash_text(text: &str) -> String {
    hash_bytes(text.as_bytes())
}

pub fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:016x}", fnv(FNV_START, bytes))
}

/// How much of a file is held while it is hashed or copied.
const CHUNK: usize = 64 * 1024;

const FNV_START: u64 = 0xcbf29ce484222325;

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// Copies everything from `from` to `to` a chunk at a time, and returns the
/// same hash `hash_bytes` gives for it.
pub fn copy_hashing(mut from: impl std::io::Read, mut to: impl std::io::Write) -> std::io::Result<String> {
    let mut chunk = vec![0u8; CHUNK];
    let mut h = FNV_START;
    loop {
        let n = match from.read(&mut chunk) {
            Ok(0) => return Ok(format!("{h:016x}")),
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        h = fnv(h, &chunk[..n]);
        to.write_all(&chunk[..n])?;
    }
}

/// `hash_bytes` of a file, without loading it whole.
pub fn hash_file(path: &std::path::Path) -> std::io::Result<String> {
    copy_hashing(std::fs::File::open(path)?, std::io::sink())
}

#[derive(Debug, thiserror::Error)]
pub enum IndexError {
    #[error("database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("embedding: {0}")]
    Embed(#[from] plop_embed::EmbedError),
    #[error("file: {0}")]
    Io(#[from] std::io::Error),
    #[error("can't read {0} files")]
    Unsupported(String),
    #[error("the book is copy protected")]
    Protected,
    #[error("the file needs a password")]
    Locked,
    #[error("the file is damaged: {0}")]
    Malformed(String),
    #[error("reading a scanned page: {0}")]
    Recognition(String),
    #[error("stopped")]
    Stopped,
}

pub type Result<T> = std::result::Result<T, IndexError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_never_change_and_streaming_gives_the_same_ones() {
        assert_eq!(hash_bytes(b""), "cbf29ce484222325");
        assert_eq!(hash_text("a"), "af63dc4c8601ec8c");
        assert_eq!(hash_bytes(b"foobar"), "85944171f73967e8");
        let long: Vec<u8> = (0..3 * CHUNK + 7).map(|i| (i % 251) as u8).collect();
        let mut copy = Vec::new();
        assert_eq!(copy_hashing(long.as_slice(), &mut copy).unwrap(), hash_bytes(&long));
        assert_eq!(copy, long);
    }
}
