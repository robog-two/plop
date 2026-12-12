use crate::{normalize, EmbedError, Embedder, Vector, DIM};
use ort::session::Session;
use ort::value::Tensor;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use tokenizers::Tokenizer;

/// The id stored with every vector this model makes.
pub const GRANITE_MODEL_ID: &str = "granite-embedding-small-english-r2-q8-cls-v1";

const MODEL_FILE: &str = "model_quantized.onnx";
const TOKENIZER_FILE: &str = "tokenizer.json";

#[derive(Clone, Debug)]
pub struct GraniteConfig {
    /// Threads ONNX Runtime may use. Default is a quarter of the cores, 1 to 4,
    /// so indexing stays out of the way of typing.
    pub threads: usize,
    /// Texts per model run.
    pub batch_size: usize,
    /// Longer texts are cut at this many tokens.
    pub max_tokens: usize,
}

impl Default for GraniteConfig {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
        GraniteConfig { threads: (cores / 4).clamp(1, 4), batch_size: 16, max_tokens: 512 }
    }
}

/// Granite Embedding Small English R2, quantized. The model's own pooling
/// config (1_Pooling) asks for the CLS token, so the vector is the hidden
/// state at position 0, scaled to unit length.
pub struct GraniteEmbedder {
    session: Mutex<Session>,
    tokenizer: Tokenizer,
    config: GraniteConfig,
    wants_token_types: bool,
    pooled_output: bool,
}

fn environment() -> Result<&'static ort::environment::Environment, EmbedError> {
    static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| ort::environment::init().with_name("plop").build().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| EmbedError::Runtime(e.clone()))
}

fn rt<E: std::fmt::Display>(e: E) -> EmbedError {
    EmbedError::Runtime(e.to_string())
}

impl GraniteEmbedder {
    /// `model_dir` holds model_quantized.onnx, model_quantized.onnx_data and
    /// tokenizer.json, as put there by scripts/fetch-model.sh.
    pub fn load(model_dir: &Path) -> Result<Self, EmbedError> {
        Self::load_with(model_dir, GraniteConfig::default())
    }

    pub fn load_with(model_dir: &Path, config: GraniteConfig) -> Result<Self, EmbedError> {
        let model = model_dir.join(MODEL_FILE);
        let tok = model_dir.join(TOKENIZER_FILE);
        for p in [&model, &tok] {
            if !p.exists() {
                return Err(EmbedError::MissingFile(p.display().to_string()));
            }
        }
        let mut tokenizer = Tokenizer::from_file(&tok).map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams { max_length: config.max_tokens, ..Default::default() }))
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        let env = environment()?;
        let session = Session::builder(env)
            .map_err(rt)?
            .with_intra_threads(config.threads)
            .map_err(rt)?
            .commit_from_file(&model)
            .map_err(rt)?;
        let wants_token_types = session.inputs().iter().any(|i| i.name() == "token_type_ids");
        let pooled_output = session.outputs().iter().any(|o| o.name() == "sentence_embedding");
        Ok(GraniteEmbedder { session: Mutex::new(session), tokenizer, config, wants_token_types, pooled_output })
    }

    fn run_batch(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        let encodings = self
            .tokenizer
            .encode_batch(texts.to_vec(), true)
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        let n = encodings.len();
        let len = encodings.iter().map(|e| e.get_ids().len()).max().unwrap_or(0).max(1);
        let pad = self.tokenizer.get_padding().map(|p| p.pad_id).unwrap_or(50283) as i64;
        let mut ids = vec![pad; n * len];
        let mut mask = vec![0i64; n * len];
        for (r, e) in encodings.iter().enumerate() {
            for (c, &id) in e.get_ids().iter().enumerate() {
                ids[r * len + c] = id as i64;
                mask[r * len + c] = 1;
            }
        }
        let shape = [n, len];
        let mut inputs = ort::inputs![
            "input_ids" => Tensor::from_array((shape, ids.into_boxed_slice())).map_err(rt)?,
            "attention_mask" => Tensor::from_array((shape, mask.into_boxed_slice())).map_err(rt)?,
        ];
        if self.wants_token_types {
            let zeros = vec![0i64; n * len].into_boxed_slice();
            inputs.push(("token_type_ids".into(), Tensor::from_array((shape, zeros)).map_err(rt)?.into()));
        }
        let mut session = self.session.lock().map_err(|_| EmbedError::Runtime("session lock poisoned".into()))?;
        let outputs = session.run(inputs).map_err(rt)?;
        let (name_index, _) = if self.pooled_output { ("sentence_embedding", 0) } else { ("last_hidden_state", 0) };
        let out = &outputs[name_index];
        let (shape, data) = out.try_extract_tensor::<f32>().map_err(rt)?;
        let dims: Vec<i64> = shape.iter().copied().collect();
        let mut result = Vec::with_capacity(n);
        match dims.as_slice() {
            // (batch, tokens, hidden): CLS is the first token of each row.
            [b, t, h] if *b as usize == n && *h as usize == DIM => {
                let t = *t as usize;
                for r in 0..n {
                    let start = r * t * DIM;
                    let mut v = data[start..start + DIM].to_vec();
                    normalize(&mut v);
                    result.push(v);
                }
            }
            [b, h] if *b as usize == n && *h as usize == DIM => {
                for r in 0..n {
                    let mut v = data[r * DIM..(r + 1) * DIM].to_vec();
                    normalize(&mut v);
                    result.push(v);
                }
            }
            other => return Err(EmbedError::Output(format!("shape {other:?}"))),
        }
        Ok(result)
    }
}

impl Embedder for GraniteEmbedder {
    fn model_id(&self) -> &str {
        // Bump the suffix if pooling, truncation or normalization change.
        GRANITE_MODEL_ID
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        // Sort by length so batches pad little, then put results back in order.
        let mut order: Vec<usize> = (0..texts.len()).collect();
        order.sort_by_key(|&i| texts[i].len());
        let mut out: Vec<Vector> = vec![Vec::new(); texts.len()];
        for chunk in order.chunks(self.config.batch_size.max(1)) {
            let batch: Vec<&str> = chunk.iter().map(|&i| texts[i]).collect();
            for (&i, v) in chunk.iter().zip(self.run_batch(&batch)?) {
                out[i] = v;
            }
        }
        Ok(out)
    }
}
