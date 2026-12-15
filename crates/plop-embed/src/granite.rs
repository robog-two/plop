use crate::{normalize, resources, EmbedError, Embedder, Vector, DIM};
use candle_core::{DType, Device, IndexOp, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::modernbert::{Config as BertConfig, ModernBert};
use std::path::Path;
use std::sync::Mutex;
use tokenizers::{Encoding, Tokenizer};

/// The id stored with every vector this model makes. Vectors stored under any
/// other id (the old ONNX build used "...-q8-cls-v1") are left unused and
/// made again.
pub const GRANITE_MODEL_ID: &str = "granite-embedding-small-english-r2-f32-cls-candle-v1";

const WEIGHTS_FILE: &str = "model.safetensors";
const CONFIG_FILE: &str = "config.json";
const TOKENIZER_FILE: &str = "tokenizer.json";

#[derive(Clone, Debug)]
pub struct GraniteConfig {
    /// Threads one model run may use. See `resources::model_threads`.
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

fn rt<E: std::fmt::Display>(e: E) -> EmbedError {
    EmbedError::Runtime(e.to_string())
}

/// The network without its tokenizer: token ids in, unit vectors out.
pub(crate) struct Network {
    model: ModernBert,
    device: Device,
    pad_id: u32,
}

impl Network {
    pub(crate) fn load(vb: VarBuilder, config: &BertConfig) -> Result<Self, EmbedError> {
        if config.hidden_size != DIM {
            return Err(EmbedError::Output(format!("hidden size {}", config.hidden_size)));
        }
        let device = vb.device().clone();
        let model = ModernBert::load(vb, config).map_err(rt)?;
        Ok(Network { model, device, pad_id: config.pad_token_id })
    }

    /// One vector per row of token ids, padded to the longest. The model's own
    /// pooling config (1_Pooling) asks for the CLS token, so the vector is the
    /// hidden state at position 0, scaled to unit length.
    pub(crate) fn run(&self, rows: &[&[u32]]) -> Result<Vec<Vector>, EmbedError> {
        let n = rows.len();
        let len = rows.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
        let mut ids = vec![self.pad_id; n * len];
        let mut mask = vec![0u32; n * len];
        for (r, row) in rows.iter().enumerate() {
            ids[r * len..r * len + row.len()].copy_from_slice(row);
            mask[r * len..r * len + row.len()].fill(1);
        }
        let ids = Tensor::from_vec(ids, (n, len), &self.device).map_err(rt)?;
        let mask = Tensor::from_vec(mask, (n, len), &self.device).map_err(rt)?;
        let hidden = self.model.forward(&ids, &mask).map_err(rt)?;
        let cls = hidden.i((.., 0, ..)).map_err(rt)?.to_dtype(DType::F32).map_err(rt)?;
        let mut out = cls.to_vec2::<f32>().map_err(rt)?;
        if out.len() != n || out.iter().any(|v| v.len() != DIM) {
            return Err(EmbedError::Output(format!("{} vectors", out.len())));
        }
        for v in &mut out {
            normalize(v);
        }
        Ok(out)
    }
}

/// Granite Embedding Small English R2 (ModernBERT, 384 dimensions) on the CPU
/// with Candle, from the f32 weights in model.safetensors.
///
/// Searches and indexing each run on a thread pool of their own. So a search
/// never waits for an indexing run, and only the indexing pool's threads are
/// lowered. The one indexing pool is shared by every document, which caps its
/// threads.
pub struct GraniteEmbedder {
    network: Network,
    tokenizer: Tokenizer,
    config: GraniteConfig,
    search: rayon::ThreadPool,
    /// Made when indexing first needs it. Held for one run at a time.
    background: Mutex<Option<rayon::ThreadPool>>,
    /// One search run at a time.
    searching: Mutex<()>,
}

fn pool(threads: usize, lowered: bool) -> Result<rayon::ThreadPool, EmbedError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads.max(1))
        .thread_name(move |i| format!("plop-model-{}{i}", if lowered { "bg-" } else { "" }))
        .start_handler(move |_| {
            if lowered {
                resources::lower_thread_priority();
            }
        })
        .build()
        .map_err(rt)
}

impl GraniteEmbedder {
    /// `model_dir` holds model.safetensors, config.json and tokenizer.json, as
    /// put there by scripts/fetch-model.sh.
    pub fn load(model_dir: &Path) -> Result<Self, EmbedError> {
        Self::load_with(model_dir, GraniteConfig::default())
    }

    pub fn load_with(model_dir: &Path, config: GraniteConfig) -> Result<Self, EmbedError> {
        let weights = model_dir.join(WEIGHTS_FILE);
        let settings = model_dir.join(CONFIG_FILE);
        let tok = model_dir.join(TOKENIZER_FILE);
        for p in [&weights, &settings, &tok] {
            if !p.exists() {
                return Err(EmbedError::MissingFile(p.display().to_string()));
            }
        }
        let mut tokenizer = Tokenizer::from_file(&tok).map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        tokenizer
            .with_truncation(Some(tokenizers::TruncationParams { max_length: config.max_tokens, ..Default::default() }))
            .map_err(|e| EmbedError::Tokenizer(e.to_string()))?;
        let bert: BertConfig =
            serde_json::from_slice(&std::fs::read(&settings).map_err(rt)?).map_err(|e| EmbedError::Runtime(format!("config.json: {e}")))?;
        // The weights are mapped, not read: the system pages them in as needed and
        // out again under memory pressure. They are converted to f32 as they load.
        // Safety: the file is only read, and the app's bundle is not written to.
        let vb = unsafe { VarBuilder::from_mmaped_safetensors(&[&weights], DType::F32, &Device::Cpu) }.map_err(rt)?;
        // A bare ModernBertModel stores "layers.0..."; Candle looks under "model.".
        let vb = vb.rename_f(|name| name.strip_prefix("model.").unwrap_or(name).to_string());
        let network = Network::load(vb, &bert)?;
        Ok(GraniteEmbedder {
            network,
            tokenizer,
            search: pool(config.threads, false)?,
            background: Mutex::new(None),
            searching: Mutex::new(()),
            config,
        })
    }

    /// One at a time on the calling thread: the tokenizer's batch call would
    /// use every core.
    fn encode(&self, text: &str) -> Result<Encoding, EmbedError> {
        let text = resources::cut(text, self.config.max_tokens.saturating_mul(resources::MAX_CHARS_PER_TOKEN));
        self.tokenizer.encode(text, true).map_err(|e| EmbedError::Tokenizer(e.to_string()))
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
    EmbedError::Runtime("model lock poisoned".into())
}

impl GraniteEmbedder {
    fn run_batch(&self, pool: &rayon::ThreadPool, batch: &[&Encoding]) -> Result<Vec<Vector>, EmbedError> {
        let rows: Vec<&[u32]> = batch.iter().map(|e| e.get_ids()).collect();
        pool.install(|| self.network.run(&rows))
    }
}

impl Embedder for GraniteEmbedder {
    fn model_id(&self) -> &str {
        // Bump the suffix if pooling, truncation or normalization change.
        GRANITE_MODEL_ID
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.embed_with(texts, &mut |batch| {
            let _turn = self.searching.lock().map_err(poisoned)?;
            self.run_batch(&self.search, batch)
        })
    }

    fn embed_background(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        // Locked for one run at a time, so documents take turns.
        self.embed_with(texts, &mut |batch| {
            let mut slot = self.background.lock().map_err(poisoned)?;
            let pool = match &mut *slot {
                Some(p) => p,
                None => slot.insert(pool(self.config.threads, true)?),
            };
            self.run_batch(pool, batch)
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::dot;
    use candle_nn::VarMap;

    fn tiny_config() -> BertConfig {
        serde_json::from_str(
            r#"{"vocab_size": 64, "hidden_size": 384, "num_hidden_layers": 3, "num_attention_heads": 6,
                "intermediate_size": 64, "max_position_embeddings": 64, "layer_norm_eps": 1e-5,
                "pad_token_id": 0, "global_attn_every_n_layers": 2, "global_rope_theta": 80000.0,
                "local_attention": 4, "local_rope_theta": 10000.0}"#,
        )
        .unwrap()
    }

    /// A small network with weights that are pseudo random but always the same.
    fn tiny_network() -> Network {
        let vars = VarMap::new();
        let vb = VarBuilder::from_varmap(&vars, DType::F32, &Device::Cpu);
        let config = tiny_config();
        Network::load(vb.clone(), &config).unwrap();
        let mut state = 12345u64;
        let names: Vec<String> = vars.data().lock().unwrap().keys().cloned().collect();
        for name in names {
            let var = vars.data().lock().unwrap()[&name].clone();
            let values: Vec<f32> = (0..var.elem_count())
                .map(|_| {
                    state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    ((state >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * if name.ends_with("norm.weight") { 1.0 } else { 0.2 }
                        + if name.ends_with("norm.weight") { 1.0 } else { 0.0 }
                })
                .collect();
            var.set(&Tensor::from_vec(values, var.shape().clone(), &Device::Cpu).unwrap()).unwrap();
        }
        Network::load(vb, &config).unwrap()
    }

    #[test]
    fn vectors_are_unit_length_with_the_right_size() {
        let net = tiny_network();
        let v = net.run(&[&[1, 5, 9, 2], &[1, 7, 2]]).unwrap();
        assert_eq!(v.len(), 2);
        for row in &v {
            assert_eq!(row.len(), DIM);
            assert!((dot(row, row) - 1.0).abs() < 1e-4);
        }
        assert!(dot(&v[0], &v[1]) < 0.9999);
    }

    #[test]
    fn padding_and_company_do_not_change_a_vector() {
        let net = tiny_network();
        let long: Vec<u32> = (1..30).collect();
        let short = [1u32, 5, 9, 2];
        let alone = net.run(&[&short]).unwrap();
        let together = net.run(&[&long, &short, &long[..7]]).unwrap();
        assert!(dot(&alone[0], &together[1]) > 0.9999, "{}", dot(&alone[0], &together[1]));
        // Order follows the input.
        let swapped = net.run(&[&short, &long]).unwrap();
        assert!(dot(&swapped[0], &together[1]) > 0.9999 && dot(&swapped[1], &together[0]) > 0.9999);
    }

    #[test]
    fn the_pooled_token_is_the_first_one() {
        let net = tiny_network();
        let a = net.run(&[&[1, 5, 9, 2]]).unwrap();
        let b = net.run(&[&[3, 5, 9, 2]]).unwrap();
        let c = net.run(&[&[1, 5, 9, 8]]).unwrap();
        // The first token reads the rest through attention, so all three differ.
        assert!(dot(&a[0], &b[0]) < 0.9999 && dot(&a[0], &c[0]) < 0.9999);
    }

    #[test]
    fn a_wrong_hidden_size_is_refused() {
        let mut config = tiny_config();
        config.hidden_size = 48;
        let vb = VarBuilder::zeros(DType::F32, &Device::Cpu);
        assert!(matches!(Network::load(vb, &config), Err(EmbedError::Output(_))));
    }

    #[test]
    fn a_folder_without_the_model_is_reported() {
        let dir = std::env::temp_dir().join(format!("plop-embed-empty-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = GraniteEmbedder::load(&dir).err().unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert!(matches!(err, EmbedError::MissingFile(_)));
    }

    #[test]
    fn the_model_id_names_the_candle_build() {
        // The old ONNX build stored "granite-embedding-small-english-r2-q8-cls-v1".
        assert_ne!(GRANITE_MODEL_ID, "granite-embedding-small-english-r2-q8-cls-v1");
        assert!(GRANITE_MODEL_ID.contains("candle"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn indexing_threads_start_lowered_and_search_threads_do_not() {
        let lowered = pool(1, true).unwrap().install(resources::thread_is_lowered);
        let normal = pool(1, false).unwrap().install(resources::thread_is_lowered);
        assert!(lowered && !normal);
    }
}
