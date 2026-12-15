use plop_embed::{dot, Embedder, GraniteEmbedder};
use std::path::PathBuf;

fn model_dir() -> Option<PathBuf> {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../models/granite-embedding-small-english-r2");
    d.join("model.safetensors").exists().then_some(d)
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
    let other = dot(&v[1], &v[2]);
    eprintln!("caffeine vs tax {other:.3}");
    assert!(related > unrelated + 0.1 && related > other + 0.1);
    assert!((dot(&v[0], &v[0]) - 1.0).abs() < 1e-3);
}

#[test]
fn split_batches_give_each_text_its_own_vector() {
    let Some(dir) = model_dir() else {
        eprintln!("model absent, skipped");
        return;
    };
    let e = GraniteEmbedder::load(&dir).unwrap();
    // More than one run can hold, long and short mixed, and one far past the token limit.
    let huge = "The harbour was quiet in the early morning. ".repeat(2000);
    let long = "Bees carry nectar from the flowers back to the hive. ".repeat(60);
    let mut texts = vec!["The tax deadline moves to April.", huge.as_str()];
    texts.extend([long.as_str(); 6]);
    texts.push("Caffeine improves attention.");
    let together = e.embed(&texts).unwrap();
    for (text, v) in texts.iter().zip(&together) {
        // Padding and batch company must not change a text's vector.
        assert!(dot(v, &e.embed(&[*text]).unwrap()[0]) > 0.99);
    }
}

#[test]
fn indexing_runs_give_the_same_vectors_as_searches() {
    let Some(dir) = model_dir() else {
        eprintln!("model absent, skipped");
        return;
    };
    let e = GraniteEmbedder::load(&dir).unwrap();
    let texts = ["Coffee drinkers showed better alertness in the morning.", "The tax deadline moves to April."];
    let searched = e.embed(&texts).unwrap();
    let indexed = e.embed_background(&texts).unwrap();
    for (a, b) in searched.iter().zip(&indexed) {
        assert!(dot(a, b) > 0.999);
    }
}

#[test]
fn the_real_model_gives_sane_similarities_and_times() {
    // Prints the similarities and timings for a person to read, and checks their order.
    let Some(dir) = model_dir() else {
        eprintln!("model absent, skipped");
        return;
    };
    let e = GraniteEmbedder::load(&dir).unwrap();
    let texts = [
        "The cat sat on the mat.",
        "A kitten is resting on a rug.",
        "Interest rates rose again this quarter.",
        "Central banks raised borrowing costs.",
        "Photosynthesis converts light into chemical energy.",
    ];
    let t = std::time::Instant::now();
    let v = e.embed(&texts).unwrap();
    eprintln!("{} texts in {:?}", texts.len(), t.elapsed());
    for i in 0..texts.len() {
        let row: Vec<String> = (0..texts.len()).map(|j| format!("{:.3}", dot(&v[i], &v[j]))).collect();
        eprintln!("{}", row.join(" "));
    }
    assert!(dot(&v[0], &v[1]) > dot(&v[0], &v[2]) && dot(&v[2], &v[3]) > dot(&v[2], &v[4]));
    let t = std::time::Instant::now();
    for x in texts {
        e.embed(&[x]).unwrap();
    }
    eprintln!("one at a time: {:?} per text", t.elapsed() / texts.len() as u32);
}
