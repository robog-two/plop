//! Local text embeddings for plop.
//!
//! `Embedder` is the one interface the rest of the app uses. `FakeEmbedder`
//! is a small deterministic stand-in for tests. `GraniteEmbedder` runs
//! Granite Embedding Small English R2 on this machine with ONNX Runtime and
//! never touches the network.

mod fake;
mod granite;
pub mod resources;

pub use fake::FakeEmbedder;
pub use granite::{GraniteConfig, GraniteEmbedder, GRANITE_MODEL_ID};

/// Number of dimensions in every vector.
pub const DIM: usize = 384;

/// A unit length vector of `DIM` floats.
pub type Vector = Vec<f32>;

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("model file missing: {0}")]
    MissingFile(String),
    #[error("tokenizer: {0}")]
    Tokenizer(String),
    #[error("runtime: {0}")]
    Runtime(String),
    #[error("unexpected model output: {0}")]
    Output(String),
}

pub trait Embedder: Send + Sync {
    /// Names the model and how it is used. Stored with every vector, so a
    /// change here makes old vectors unused instead of wrong.
    fn model_id(&self) -> &str;

    /// One normalized vector per text, in the same order. Empty input gives
    /// empty output. Safe to call from several threads.
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError>;

    /// Like `embed`, for indexing: bulk work that runs below the priority of
    /// searches. The caller should have lowered its own thread.
    fn embed_background(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.embed(texts)
    }
}

pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Scales to unit length. A zero vector stays zero.
pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        for x in v {
            *x /= n;
        }
    }
}

/// Maps a unit vector to bytes. Each value is scaled by 127 and rounded, so
/// the dot product of two quantized vectors divided by 127 squared is close
/// to the float dot product.
pub fn quantize(v: &[f32]) -> Vec<i8> {
    v.iter().map(|x| (x * 127.0).round().clamp(-127.0, 127.0) as i8).collect()
}

pub fn dequantize(q: &[i8]) -> Vector {
    q.iter().map(|&x| x as f32 / 127.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantize_round_trip_is_close() {
        let mut v: Vec<f32> = (0..DIM).map(|i| ((i * 7919) % 101) as f32 - 50.0).collect();
        normalize(&mut v);
        let back = dequantize(&quantize(&v));
        let d = dot(&v, &back) / (dot(&back, &back).sqrt());
        assert!(d > 0.999, "{d}");
    }

    #[test]
    fn normalize_gives_unit_length() {
        let mut v = vec![3.0, 4.0];
        normalize(&mut v);
        assert!((dot(&v, &v) - 1.0).abs() < 1e-6);
        let mut z = vec![0.0; 3];
        normalize(&mut z);
        assert_eq!(z, vec![0.0; 3]);
    }
}
