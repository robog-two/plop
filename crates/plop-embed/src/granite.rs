use crate::{normalize, resources, EmbedError, Embedder, Vector, DIM};
use ort::environment::ThreadManager;
use ort::session::builder::AutoDevicePolicy;
use ort::session::Session;
use ort::value::Tensor;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;
use tokenizers::{Encoding, Tokenizer};

/// The id stored with every vector this model makes.
pub const GRANITE_MODEL_ID: &str = "granite-embedding-small-english-r2-q8-cls-v1";

const MODEL_FILE: &str = "model_quantized.onnx";
const TOKENIZER_FILE: &str = "tokenizer.json";

#[derive(Clone, Debug)]
pub struct GraniteConfig {
    /// Threads ONNX Runtime may use. See `resources::model_threads`.
    pub threads: usize,
    /// Most texts per model run.
    pub batch_size: usize,
    /// Most token places per model run. See `resources::MAX_BATCH_TOKENS`.
    pub max_batch_tokens: usize,
    /// Longer texts are cut at this many tokens.
    pub max_tokens: usize,
}

impl Default for GraniteConfig {
    fn default() -> Self {
        GraniteConfig {
            threads: resources::model_threads(),
            batch_size: resources::MAX_BATCH_TEXTS,
            max_batch_tokens: resources::MAX_BATCH_TOKENS,
            max_tokens: 512,
        }
    }
}

/// Granite Embedding Small English R2, quantized. The model's own pooling
/// config (1_Pooling) asks for the CLS token, so the vector is the hidden
/// state at position 0, scaled to unit length.
///
/// Searches and indexing have a session each. So a search never waits for an
/// indexing run, and only the indexing session's threads are lowered. The one
/// indexing session is shared by every document, which caps its threads.
pub struct GraniteEmbedder {
    session: Mutex<Session>,
    /// Made when indexing first needs it.
    background: Mutex<Option<Session>>,
    model: PathBuf,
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

/// A session on the CPU only. Left to choose, ONNX Runtime adds CoreML on a
/// Mac, which took about ten times the memory and twice the time for this model.
fn build_session(model: &Path, threads: usize, lowered: bool) -> Result<Session, EmbedError> {
    let mut builder = Session::builder(environment()?)
        .map_err(rt)?
        .with_auto_device(AutoDevicePolicy::PreferCPU)
        .map_err(rt)?
        .with_intra_threads(threads)
        .map_err(rt)?
        // Idle threads sleep instead of spinning.
        .with_intra_op_spinning(false)
        .map_err(rt)?
        // Batches differ in shape, so remembering each shape's layout only costs memory.
        .with_memory_pattern(false)
        .map_err(rt)?;
    if lowered {
        builder = builder.with_thread_manager(LoweredThreads).map_err(rt)?;
    }
    builder.commit_from_file(model).map_err(rt)
}

/// Starts ONNX Runtime's own threads at indexing priority. They would not take
/// it from the thread that asks for a run.
struct LoweredThreads;

impl ThreadManager for LoweredThreads {
    type Thread = JoinHandle<()>;

    fn create(&self, work: impl FnOnce() + Send + 'static) -> ort::Result<JoinHandle<()>> {
        std::thread::Builder::new()
            .name("plop-onnx".into())
            .spawn(move || {
                resources::lower_thread_priority();
                work()
            })
            .map_err(|e| ort::Error::new(e.to_string()))
    }

    fn join(thread: JoinHandle<()>) -> ort::Result<()> {
        thread.join().map_err(|_| ort::Error::new("a model thread panicked"))
    }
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
        let session = build_session(&model, config.threads, false)?;
        let wants_token_types = session.inputs().iter().any(|i| i.name() == "token_type_ids");
        let pooled_output = session.outputs().iter().any(|o| o.name() == "sentence_embedding");
        Ok(GraniteEmbedder {
            session: Mutex::new(session),
            background: Mutex::new(None),
            model,
            tokenizer,
            config,
            wants_token_types,
            pooled_output,
        })
    }

    /// One at a time on the calling thread: the tokenizer's batch call would
    /// use every core.
    fn encode(&self, text: &str) -> Result<Encoding, EmbedError> {
        let text = resources::cut(text, self.config.max_tokens.saturating_mul(resources::MAX_CHARS_PER_TOKEN));
        self.tokenizer.encode(text, true).map_err(|e| EmbedError::Tokenizer(e.to_string()))
    }

    fn run_batch(&self, session: &mut Session, encodings: &[&Encoding]) -> Result<Vec<Vector>, EmbedError> {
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

    /// Splits the texts into runs for `run`, and returns the vectors in the order given.
    fn embed_with(
        &self,
        texts: &[&str],
        run: &mut dyn FnMut(&[&Encoding]) -> Result<Vec<Vector>, EmbedError>,
    ) -> Result<Vec<Vector>, EmbedError> {
        let encodings = texts.iter().map(|t| self.encode(t)).collect::<Result<Vec<_>, _>>()?;
        // Sort by length so batches pad little, then put results back in order.
        let mut order: Vec<usize> = (0..texts.len()).collect();
        order.sort_by_key(|&i| encodings[i].get_ids().len());
        let lengths: Vec<usize> = order.iter().map(|&i| encodings[i].get_ids().len()).collect();
        let mut out: Vec<Vector> = vec![Vec::new(); texts.len()];
        for range in resources::batches(&lengths, self.config.batch_size.max(1), self.config.max_batch_tokens) {
            let chunk = &order[range];
            let batch: Vec<&Encoding> = chunk.iter().map(|&i| &encodings[i]).collect();
            for (&i, v) in chunk.iter().zip(run(&batch)?) {
                out[i] = v;
            }
        }
        Ok(out)
    }
}

fn poisoned<T>(_: T) -> EmbedError {
    EmbedError::Runtime("session lock poisoned".into())
}

impl Embedder for GraniteEmbedder {
    fn model_id(&self) -> &str {
        // Bump the suffix if pooling, truncation or normalization change.
        GRANITE_MODEL_ID
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.embed_with(texts, &mut |batch| {
            let mut session = self.session.lock().map_err(poisoned)?;
            self.run_batch(&mut session, batch)
        })
    }

    fn embed_background(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        // Locked for one run at a time, so documents take turns.
        self.embed_with(texts, &mut |batch| {
            let mut slot = self.background.lock().map_err(poisoned)?;
            let session = match &mut *slot {
                Some(s) => s,
                None => slot.insert(build_session(&self.model, self.config.threads, true)?),
            };
            self.run_batch(session, batch)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn model_threads_start_lowered() {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = LoweredThreads.create(move || tx.send(resources::thread_is_lowered()).unwrap()).unwrap();
        LoweredThreads::join(thread).unwrap();
        assert!(rx.recv().unwrap());
    }
}
