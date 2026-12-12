use plop_embed::{dot, Embedder, GraniteEmbedder};
use std::path::PathBuf;

fn model_dir() -> Option<PathBuf> {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/granite-embedding-small-english-r2");
    d.join("model_quantized.onnx").exists().then_some(d)
}

#[test]
fn related_sentences_score_above_unrelated() {
    let Some(dir) = model_dir() else {
        eprintln!("model absent, skipped");
        return;
    };
    let e = GraniteEmbedder::load(&dir).unwrap();
    let v = e
        .embed(&[
            "Coffee drinkers showed better alertness in the morning.",
            "Caffeine improves attention and reduces sleepiness.",
            "The quarterly tax filing deadline moves to April.",
        ])
        .unwrap();
    let related = dot(&v[0], &v[1]);
    let unrelated = dot(&v[0], &v[2]);
    eprintln!("related {related:.3} unrelated {unrelated:.3}");
    assert!(related > unrelated + 0.1);
    assert!((dot(&v[0], &v[0]) - 1.0).abs() < 1e-3);
}
