//! Indexing runs below the app's own threads.

use plop_embed::{EmbedError, Embedder, FakeEmbedder, Vector};
use plop_index::{resources, Indexer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Default)]
struct Watching {
    inner: FakeEmbedder,
    lowered: AtomicBool,
}

impl Embedder for Watching {
    fn model_id(&self) -> &str {
        self.inner.model_id()
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.inner.embed(texts)
    }

    fn embed_background(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.lowered.store(resources::thread_is_lowered(), Ordering::SeqCst);
        self.inner.embed(texts)
    }
}

#[cfg(target_os = "macos")]
#[test]
fn indexing_is_lowered_and_the_caller_is_not() {
    let dir = std::env::temp_dir().join(format!("plop-priority-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("notes.txt");
    std::fs::write(&source, "A paragraph about bees that is long enough to be kept as a passage.").unwrap();
    let embedder = Arc::new(Watching::default());
    let (indexer, _) = Indexer::start(&dir.join("plop.db"), embedder.clone()).unwrap();
    indexer.add_file(&source);
    indexer.wait_idle();
    assert!(embedder.lowered.load(Ordering::SeqCst));
    assert!(!resources::thread_is_lowered());
    drop(indexer);
    let _ = std::fs::remove_dir_all(&dir);
}
