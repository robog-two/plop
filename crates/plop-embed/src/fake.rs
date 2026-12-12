use crate::{normalize, EmbedError, Embedder, Vector, DIM};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Test embedder. Each lowercased word is hashed into a few slots, so texts
/// that share words score higher than texts that do not. Deterministic, and
/// it counts how many texts it was asked to embed.
#[derive(Default)]
pub struct FakeEmbedder {
    texts_embedded: AtomicUsize,
    calls: AtomicUsize,
}

impl FakeEmbedder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Total texts embedded so far.
    pub fn texts_embedded(&self) -> usize {
        self.texts_embedded.load(Ordering::SeqCst)
    }

    /// Number of calls to `embed`.
    pub fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

fn fnv(s: &str, salt: u64) -> u64 {
    let mut h = 0xcbf29ce484222325u64 ^ salt;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

impl Embedder for FakeEmbedder {
    fn model_id(&self) -> &str {
        "fake-v1"
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.texts_embedded.fetch_add(texts.len(), Ordering::SeqCst);
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0.0f32; DIM];
                for w in t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
                    let w = w.to_lowercase();
                    for salt in 0..3 {
                        v[(fnv(&w, salt) % DIM as u64) as usize] += 1.0;
                    }
                }
                normalize(&mut v);
                v
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dot;

    #[test]
    fn shared_words_score_higher() {
        let e = FakeEmbedder::new();
        let v = e.embed(&["coffee improves alertness", "coffee and alertness study", "granite quarry"]).unwrap();
        assert!(dot(&v[0], &v[1]) > dot(&v[0], &v[2]) + 0.3);
        assert_eq!(e.texts_embedded(), 3);
        assert_eq!(e.calls(), 1);
    }
}
