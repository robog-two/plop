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
pub mod pdf;
pub mod pdftext;
pub mod resources;
pub mod search;
pub mod split;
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
    let mut h = 0xcbf29ce484222325u64;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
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
    #[error("stopped")]
    Stopped,
}

pub type Result<T> = std::result::Result<T, IndexError>;
