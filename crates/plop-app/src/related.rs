//! Finding passages related to the paragraphs on screen. No window needed.
//!
//! The model loads once in the background. A document's indexer and searcher
//! share it, and both start at once, so the window never waits for the model.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::strings::tf;
use plop_embed::{EmbedError, Embedder, GraniteEmbedder, Vector, GRANITE_MODEL_ID};
use plop_index::{Hit, IndexError, Indexer, Progress, Query, Searcher};

/// Most passages shown for one paragraph.
pub const MAX_PER_PARAGRAPH: usize = 3;
/// Most passages shown at once.
pub const MAX_TOTAL: usize = 8;
/// Paragraphs with fewer words than this are not searched for.
pub const MIN_WORDS: usize = 4;

const MODEL_FOLDER: &str = "granite-embedding-small-english-r2";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelStatus {
    Loading,
    Ready,
    Failed(String),
}

enum State {
    Loading,
    Ready(Arc<dyn Embedder>),
    Failed(String),
}

struct Shared {
    id: String,
    state: Mutex<State>,
    changed: Condvar,
}

/// The embedding model, loading in the background.
#[derive(Clone)]
pub struct Model {
    shared: Arc<Shared>,
}

/// What the indexer and the searcher hold. The indexer's handle waits for the
/// model to load. The searcher's handle fails at once while it loads, so a
/// search never holds a document's database open for long.
struct Handle {
    shared: Arc<Shared>,
    wait: bool,
}

impl Embedder for Handle {
    fn model_id(&self) -> &str {
        &self.shared.id
    }

    fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.loaded()?.embed(texts)
    }

    fn embed_background(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
        self.loaded()?.embed_background(texts)
    }
}

impl Handle {
    /// The model, once loaded. Waits for it when this handle is one that waits.
    fn loaded(&self) -> Result<Arc<dyn Embedder>, EmbedError> {
        let mut state = self.shared.state.lock().unwrap();
        loop {
            match &*state {
                State::Ready(e) => return Ok(e.clone()),
                State::Failed(why) => return Err(EmbedError::Runtime(why.clone())),
                State::Loading if self.wait => state = self.shared.changed.wait(state).unwrap(),
                State::Loading => return Err(EmbedError::Runtime("the model is still loading".into())),
            }
        }
    }
}

impl Model {
    fn with_state(id: &str, state: State) -> Model {
        Model { shared: Arc::new(Shared { id: id.to_string(), state: Mutex::new(state), changed: Condvar::new() }) }
    }

    /// Starts loading the Granite model from `dir` on its own thread.
    pub fn load_in_background(dir: Option<PathBuf>) -> Model {
        let model = Model::with_state(GRANITE_MODEL_ID, State::Loading);
        let shared = model.shared.clone();
        std::thread::Builder::new()
            .name("plop-model".into())
            .spawn(move || {
                let next = match dir {
                    None => State::Failed("the model folder was not found".into()),
                    Some(dir) => match GraniteEmbedder::load(&dir) {
                        Ok(e) => State::Ready(Arc::new(e)),
                        Err(e) => State::Failed(e.to_string()),
                    },
                };
                *shared.state.lock().unwrap() = next;
                shared.changed.notify_all();
            })
            .ok();
        model
    }

    /// A model that is ready already, for tests.
    pub fn ready(embedder: Arc<dyn Embedder>) -> Model {
        let id = embedder.model_id().to_string();
        Model::with_state(&id, State::Ready(embedder))
    }

    pub fn status(&self) -> ModelStatus {
        match &*self.shared.state.lock().unwrap() {
            State::Loading => ModelStatus::Loading,
            State::Ready(_) => ModelStatus::Ready,
            State::Failed(why) => ModelStatus::Failed(why.clone()),
        }
    }

    fn handle(&self, wait: bool) -> Arc<dyn Embedder> {
        Arc::new(Handle { shared: self.shared.clone(), wait })
    }
}

/// Where the model is. The app bundle's Resources come first, then the
/// project's models folder, then models next to the working folder.
pub fn model_dir(exe: Option<&Path>, cwd: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(contents) = exe.and_then(|e| e.parent()).and_then(|p| p.parent()) {
        candidates.push(contents.join("Resources").join("models").join(MODEL_FOLDER));
    }
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models").join(MODEL_FOLDER));
    if let Some(cwd) = cwd {
        candidates.push(cwd.join("models").join(MODEL_FOLDER));
    }
    candidates.into_iter().find(|d| ["model.safetensors", "config.json", "tokenizer.json"].iter().all(|f| d.join(f).is_file()))
}

/// The sources being indexed since the indexer was last idle, for the status
/// line. Several are extracted and embedded at once, in no set order, so one
/// is named only when it is the only one.
#[derive(Default)]
pub struct InProgress {
    files: Vec<(i64, String)>,
    /// Sources with pictured pages still to read, the latest to report last.
    scans: Vec<Scanned>,
}

struct Scanned {
    source_id: i64,
    name: String,
    done: usize,
    total: usize,
}

impl InProgress {
    pub fn queued(&mut self, source_id: i64, name: String) {
        self.gone(source_id);
        self.files.push((source_id, name));
    }

    /// Pictured pages of a source are being read. A source queued again when
    /// its document was opened is first heard of here.
    pub fn scanning(&mut self, source_id: i64, name: String, done: usize, total: usize) {
        self.scanned(source_id);
        if done < total {
            self.scans.push(Scanned { source_id, name, done, total });
        }
    }

    /// A source has no pictured pages left to read. False when it had none.
    pub fn scanned(&mut self, source_id: i64) -> bool {
        let before = self.scans.len();
        self.scans.retain(|s| s.source_id != source_id);
        self.scans.len() < before
    }

    /// A source failed or left the document. False when it was not counted.
    pub fn gone(&mut self, source_id: i64) -> bool {
        let scanned = self.scanned(source_id);
        let before = self.files.len();
        self.files.retain(|(id, _)| *id != source_id);
        self.files.len() < before || scanned
    }

    /// The indexer has nothing left to do.
    pub fn clear(&mut self) {
        self.files.clear();
        self.scans.clear();
    }

    pub fn status(&self) -> Option<String> {
        if let Some(s) = self.scans.last() {
            let key = if s.total == 1 { "source.scanning_one" } else { "source.scanning" };
            let (done, total) = (s.done.to_string(), s.total.to_string());
            return Some(tf(key, &[("name", &s.name), ("done", &done), ("total", &total)]));
        }
        match self.files.as_slice() {
            [] => None,
            [(_, name)] => Some(tf("source.indexing", &[("name", name)])),
            many => Some(tf("source.indexing_many", &[("count", &many.len().to_string())])),
        }
    }
}

/// One document's indexer and searcher on its plop.db.
pub struct DocIndex {
    package: PathBuf,
    indexer: Option<Indexer>,
    searcher: Option<Arc<Searcher>>,
    progress: Receiver<Progress>,
}

impl DocIndex {
    pub fn open(package: &Path, model: &Model) -> Result<DocIndex, IndexError> {
        Self::open_with_cutoff(package, model, plop_index::MIN_SCORE)
    }

    /// Like `open`, with another score cutoff, for tests with the fake model.
    pub fn open_with_cutoff(package: &Path, model: &Model, min_score: f32) -> Result<DocIndex, IndexError> {
        let db = package.join("plop.db");
        let (indexer, progress) = Indexer::start(&db, model.handle(true))?;
        let searcher = Searcher::open(&db, model.handle(false))?.with_min_score(min_score);
        Ok(DocIndex { package: package.to_path_buf(), indexer: Some(indexer), searcher: Some(Arc::new(searcher)), progress })
    }

    pub fn package(&self) -> &Path {
        &self.package
    }

    pub fn add_files(&self, paths: &[PathBuf]) {
        if let Some(i) = &self.indexer {
            for p in paths {
                i.add_file(p);
            }
        }
    }

    pub fn searcher(&self) -> Arc<Searcher> {
        self.searcher.clone().expect("the searcher lives until the index is closed")
    }

    /// Everything the indexer reported since the last call.
    pub fn poll(&self) -> Vec<Progress> {
        self.progress.try_iter().collect()
    }

    /// Blocks until everything added so far is indexed or has failed.
    pub fn wait_idle(&self) {
        if let Some(i) = &self.indexer {
            i.wait_idle();
        }
    }

    /// Stops the indexer and closes both database connections, so the package
    /// can be moved. Returns when nothing holds plop.db open any more.
    pub fn close(self) {}

    /// Tells the indexer to stop, without waiting for it.
    pub fn stop(&self) {
        if let Some(i) = &self.indexer {
            i.stop();
        }
    }

    /// `close` on a thread of its own. The indexer may be partway through a
    /// batch, which the interface thread must not wait for.
    pub fn close_in_background(self) -> std::thread::JoinHandle<()> {
        self.stop();
        std::thread::spawn(move || self.close())
    }
}

impl Drop for DocIndex {
    fn drop(&mut self) {
        // The indexer stops after the batch it is in. Its connection goes with it.
        self.indexer.take();
        // A search that is still running holds the searcher for a moment.
        let Some(mut searcher) = self.searcher.take() else { return };
        let give_up = Instant::now() + Duration::from_secs(3);
        loop {
            match Arc::try_unwrap(searcher) {
                Ok(s) => return drop(s),
                Err(again) => {
                    if Instant::now() > give_up {
                        return;
                    }
                    searcher = again;
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}

/// A passage found for one paragraph.
#[derive(Clone, Debug)]
pub struct Related {
    /// Index of the paragraph in the document.
    pub paragraph: usize,
    /// The paragraph's text when it was searched. Dismissals are kept per text.
    pub query: String,
    pub hit: Hit,
}

/// Keeps the paragraphs worth searching for.
pub fn worth_searching(paragraphs: Vec<(usize, String)>) -> Vec<(usize, String)> {
    paragraphs
        .into_iter()
        .map(|(i, t)| (i, t.trim().to_string()))
        .filter(|(_, t)| t.split_whitespace().count() >= MIN_WORDS)
        .collect()
}

/// Up to `MAX_PER_PARAGRAPH` passages for each paragraph and `MAX_TOTAL` in
/// all, best scores first, in document order. A passage is shown once, for the
/// paragraph it fits best.
pub fn find_related(searcher: &Searcher, paragraphs: &[(usize, String)]) -> Result<Vec<Related>, IndexError> {
    find_while_current(searcher, paragraphs, || true)
}

/// Stop between model calls when scrolling or editing supersedes this viewport.
pub fn find_while_current(searcher: &Searcher, paragraphs: &[(usize, String)], current: impl Fn() -> bool) -> Result<Vec<Related>, IndexError> {
    let mut all: Vec<Related> = Vec::new();
    for (paragraph, text) in paragraphs {
        if !current() {
            return Ok(Vec::new());
        }
        let query = Query { text: text.clone(), max_hits: MAX_PER_PARAGRAPH };
        for hit in searcher.search(&[query], MAX_PER_PARAGRAPH)? {
            all.push(Related { paragraph: *paragraph, query: text.clone(), hit });
        }
    }
    all.sort_by(|a, b| b.hit.score.partial_cmp(&a.hit.score).unwrap_or(std::cmp::Ordering::Equal));
    let mut seen = std::collections::HashSet::new();
    all.retain(|r| seen.insert(r.hit.passage_id));
    all.truncate(MAX_TOTAL);
    all.sort_by(|a, b| a.paragraph.cmp(&b.paragraph).then(b.hit.score.partial_cmp(&a.hit.score).unwrap_or(std::cmp::Ordering::Equal)));
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use plop_embed::{dot, FakeEmbedder};

    const BEES: &str = "Honey bees live in colonies of tens of thousands. A single queen lays the eggs while workers gather nectar from flowers and carry it back to the hive.\n\nWorkers pass the nectar from bee to bee, fanning it with their wings until it thickens into honey. The honey is stored in wax cells and capped for winter.\n\nWhen a scout bee finds a good patch of flowers it returns and dances on the comb. The angle of the dance shows the direction of the flowers and its length shows the distance.\n";
    const RAILWAYS: &str = "The first public railway to use steam locomotives opened in northern England in 1825. Coal wagons had run on iron rails for centuries before that, pulled by horses.\n\nRailway companies needed standard time across their lines, because every town kept its own local noon. Timetables forced clocks in different cities to agree.\n\nBy 1870 a traveller could cross the continent by rail in under a week. Steel rails replaced iron because they lasted longer under heavier locomotives and carried more weight.\n";

    fn model_for_tests() -> Option<Model> {
        let dir = model_dir(None, None)?;
        let model = Model::load_in_background(Some(dir));
        for _ in 0..600 {
            match model.status() {
                ModelStatus::Loading => std::thread::sleep(Duration::from_millis(100)),
                ModelStatus::Ready => return Some(model),
                ModelStatus::Failed(why) => panic!("the model did not load: {why}"),
            }
        }
        panic!("the model took too long to load");
    }

    fn package(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        plop_store::Store::create(&p).unwrap();
        p
    }

    #[test]
    fn model_dir_prefers_the_bundle() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("Plop.app/Contents");
        let models = app.join("Resources/models").join(MODEL_FOLDER);
        std::fs::create_dir_all(&models).unwrap();
        std::fs::create_dir_all(app.join("MacOS")).unwrap();
        std::fs::write(models.join("model.safetensors"), b"x").unwrap();
        std::fs::write(models.join("config.json"), b"x").unwrap();
        std::fs::write(models.join("tokenizer.json"), b"x").unwrap();
        assert_eq!(model_dir(Some(&app.join("MacOS/plop-app")), None), Some(models));
    }

    #[test]
    fn the_status_names_one_source_and_counts_several() {
        let mut sources = InProgress::default();
        assert_eq!(sources.status(), None);
        sources.queued(1, "a.txt".into());
        sources.queued(1, "a.txt".into());
        assert_eq!(sources.status().as_deref(), Some("Indexing a.txt"));
        sources.queued(2, "b.txt".into());
        sources.queued(3, "c.txt".into());
        assert_eq!(sources.status().as_deref(), Some("Indexing 3 files"));
        assert!(sources.gone(1));
        assert!(sources.gone(3));
        assert!(!sources.gone(3));
        assert_eq!(sources.status().as_deref(), Some("Indexing b.txt"));
        sources.clear();
        assert_eq!(sources.status(), None);
    }

    #[test]
    fn the_status_says_how_far_a_scan_has_got() {
        let mut sources = InProgress::default();
        sources.queued(1, "a.txt".into());
        sources.queued(2, "b.pdf".into());
        sources.scanning(2, "b.pdf".into(), 0, 300);
        assert_eq!(sources.status().as_deref(), Some("0 of 300 scanned pages read in b.pdf"));
        sources.scanning(2, "b.pdf".into(), 12, 300);
        assert_eq!(sources.status().as_deref(), Some("12 of 300 scanned pages read in b.pdf"));
        // One queued again on opening was never counted as a file.
        sources.scanning(3, "c.pdf".into(), 0, 1);
        assert_eq!(sources.status().as_deref(), Some("Reading a scanned page in c.pdf"));
        assert!(sources.gone(3));
        sources.scanning(2, "b.pdf".into(), 300, 300);
        assert_eq!(sources.status().as_deref(), Some("Indexing 2 files"));
        sources.scanning(2, "b.pdf".into(), 1, 3);
        assert!(sources.scanned(2));
        assert_eq!(sources.status().as_deref(), Some("Indexing 2 files"));
    }

    #[test]
    fn worth_searching_drops_short_and_blank_paragraphs() {
        let kept = worth_searching(vec![(0, "Title".into()), (1, "   ".into()), (2, " Bees make honey from nectar. ".into())]);
        assert_eq!(kept, vec![(2, "Bees make honey from nectar.".to_string())]);
    }

    #[test]
    fn a_package_moves_after_indexing_and_is_still_searched() {
        let dir = tempfile::tempdir().unwrap();
        let from = package(dir.path(), "A.plop");
        let model = Model::ready(Arc::new(FakeEmbedder::new()));
        let src = dir.path().join("bees.txt");
        std::fs::write(&src, BEES).unwrap();
        let index = DocIndex::open_with_cutoff(&from, &model, 0.3).unwrap();
        index.add_files(&[src.clone()]);
        index.wait_idle();
        let query = vec![(0, "Workers gather nectar from flowers and carry it to the hive.".to_string())];
        let before = find_related(&index.searcher(), &query).unwrap();
        assert!(!before.is_empty());
        index.close();
        assert!(!from.join("plop.db-wal").exists(), "a -wal file was left behind");

        let to = dir.path().join("B.plop");
        plop_store::Store::open(&from).unwrap().move_to(&to, false).unwrap();
        assert!(!from.exists());
        let index = DocIndex::open_with_cutoff(&to, &model, 0.3).unwrap();
        let after = find_related(&index.searcher(), &query).unwrap();
        assert_eq!(before.iter().map(|r| r.hit.text.clone()).collect::<Vec<_>>(), after.iter().map(|r| r.hit.text.clone()).collect::<Vec<_>>());
        assert!(to.join("sources/bees.txt").is_file());
        index.close();
        assert!(!to.join("plop.db-wal").exists());
    }

    /// Holds each indexing batch until the test lets it go.
    struct Held {
        inner: FakeEmbedder,
        entered: std::sync::mpsc::Sender<()>,
        release: Mutex<Receiver<()>>,
    }

    impl Embedder for Held {
        fn model_id(&self) -> &str {
            self.inner.model_id()
        }

        fn embed(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
            self.inner.embed(texts)
        }

        fn embed_background(&self, texts: &[&str]) -> Result<Vec<Vector>, EmbedError> {
            self.entered.send(()).ok();
            self.release.lock().unwrap().recv().ok();
            self.embed(texts)
        }
    }

    #[test]
    fn closing_in_the_background_does_not_wait_for_the_batch() {
        let dir = tempfile::tempdir().unwrap();
        let p = package(dir.path(), "A.plop");
        let (entered, has_entered) = std::sync::mpsc::channel();
        let (let_go, release) = std::sync::mpsc::channel();
        let model = Model::ready(Arc::new(Held { inner: FakeEmbedder::new(), entered, release: Mutex::new(release) }));
        let src = dir.path().join("bees.txt");
        std::fs::write(&src, BEES).unwrap();
        let index = DocIndex::open(&p, &model).unwrap();
        index.add_files(&[src]);
        has_entered.recv().unwrap();
        // Returns although the batch is still held. It would hang here if it waited.
        let closing = index.close_in_background();
        assert!(!closing.is_finished());
        let_go.send(()).unwrap();
        closing.join().unwrap();
        assert!(!p.join("plop.db-wal").exists());
    }

    #[test]
    fn related_passages_are_capped_and_shown_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = package(dir.path(), "A.plop");
        let model = Model::ready(Arc::new(FakeEmbedder::new()));
        let src = dir.path().join("bees.txt");
        std::fs::write(&src, BEES).unwrap();
        let index = DocIndex::open_with_cutoff(&p, &model, 0.3).unwrap();
        index.add_files(&[src]);
        index.wait_idle();
        let queries: Vec<(usize, String)> = (0..6).map(|i| (i, "Workers gather nectar from flowers and make honey in the hive.".to_string())).collect();
        let found = find_related(&index.searcher(), &queries).unwrap();
        assert!(found.len() <= MAX_TOTAL);
        let mut ids: Vec<i64> = found.iter().map(|r| r.hit.passage_id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), found.len());
        for p in 0..6 {
            assert!(found.iter().filter(|r| r.paragraph == p).count() <= MAX_PER_PARAGRAPH);
        }
    }

    #[test]
    fn a_search_before_the_model_is_ready_fails_at_once() {
        let model = Model::with_state("x", State::Loading);
        assert!(model.handle(false).embed(&["a"]).is_err());
        let failed = Model::with_state("x", State::Failed("no model".into()));
        assert!(failed.handle(true).embed(&["a"]).is_err());
    }

    #[test]
    fn a_paragraph_gets_a_passage_from_the_right_file() {
        let Some(model) = model_for_tests() else {
            println!("skipped: no model folder");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let p = package(dir.path(), "A.plop");
        let index = DocIndex::open(&p, &model).unwrap();
        let (bees, rails) = (dir.path().join("bees.txt"), dir.path().join("railways.txt"));
        std::fs::write(&bees, BEES).unwrap();
        std::fs::write(&rails, RAILWAYS).unwrap();
        index.add_files(&[bees, rails]);
        index.wait_idle();
        let searcher = index.searcher();
        let about_bees = "My grandfather kept hives in the orchard, and I loved watching the bees bring nectar back and turn it into honey.".to_string();
        let about_trains = "Before the railways every town set its own clock, and the timetables of the train companies finally made them agree.".to_string();
        let found = find_related(&searcher, &[(0, about_bees), (1, about_trains)]).unwrap();
        for r in &found {
            println!("paragraph {} score {:.3} {} : {}", r.paragraph, r.hit.score, r.hit.source_title, r.hit.text);
        }
        let first: Vec<&Related> = found.iter().filter(|r| r.paragraph == 0).collect();
        let second: Vec<&Related> = found.iter().filter(|r| r.paragraph == 1).collect();
        assert!(!first.is_empty() && !second.is_empty());
        assert!(first.iter().all(|r| r.hit.source_title.contains("bees")), "paragraph 0 got a passage from the wrong file");
        assert!(second.iter().all(|r| r.hit.source_title.contains("railways")), "paragraph 1 got a passage from the wrong file");
        // A paragraph about neither subject gets nothing.
        let none = find_related(&searcher, &[(2, "I forgot my umbrella at the dentist on Tuesday and it rained all afternoon.".to_string())]).unwrap();
        assert!(none.is_empty(), "unrelated paragraph got {:?}", none.iter().map(|r| r.hit.score).collect::<Vec<_>>());
        index.close();
    }

    #[test]
    fn a_real_package_moves_after_indexing_and_still_finds_it() {
        let Some(model) = model_for_tests() else {
            println!("skipped: no model folder");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let from = package(dir.path(), "A.plop");
        let src = dir.path().join("bees.txt");
        std::fs::write(&src, BEES).unwrap();
        let index = DocIndex::open(&from, &model).unwrap();
        index.add_files(&[src]);
        index.wait_idle();
        index.close();
        let to = dir.path().join("Moved.plop");
        plop_store::Store::open(&from).unwrap().move_to(&to, false).unwrap();
        assert!(!to.join("plop.db-wal").exists());
        let index = DocIndex::open(&to, &model).unwrap();
        let q = "Scout bees dance to tell the others where the flowers are.".to_string();
        let found = find_related(&index.searcher(), &[(0, q)]).unwrap();
        assert!(!found.is_empty());
        assert!(found[0].hit.text.contains("dance"), "{}", found[0].hit.text);
    }

    const RELATED: [(&str, &str); 10] = [
        ("My grandfather kept hives in the orchard and sold the honey at the market.", "Honey bees live in colonies, and workers gather nectar from flowers to make honey in the hive."),
        ("Trains made it necessary for towns to agree on one time.", "Railway companies needed standard time across their lines, because every town kept its own local noon."),
        ("I have been learning to bake sourdough, and the starter needs feeding every day.", "A sourdough starter is a mix of flour and water that holds wild yeast and bacteria, and it must be fed regularly."),
        ("The storm knocked out power across the coast for three days.", "Hurricanes bring high winds and heavy rain that can damage power lines and leave coastal towns without electricity."),
        ("Learning a second language as an adult is slow but it keeps the mind sharp.", "Adults who study a foreign language build vocabulary more slowly than children, but the effort has cognitive benefits."),
        ("The museum raised its ticket prices again this year.", "Admission fees at public museums have risen as funding from governments has fallen."),
        ("Our lab found that the new drug lowered blood pressure in most patients.", "In the trial, the medication reduced systolic blood pressure in a majority of the participants."),
        ("I walk to work along the canal and watch the herons.", "Grey herons stand in shallow water along rivers and canals, waiting for fish."),
        ("The startup ran out of money before it shipped a product.", "Many young companies fail because they exhaust their funding before they reach customers."),
        ("Volcanic ash grounded flights across the continent for a week.", "A volcanic eruption can throw fine ash high into the air, and aircraft engines can be damaged by it, so airspace is closed."),
    ];
    const UNRELATED: [(&str, &str); 10] = [
        ("My grandfather kept hives in the orchard and sold the honey at the market.", "Railway companies needed standard time across their lines, because every town kept its own local noon."),
        ("Trains made it necessary for towns to agree on one time.", "A sourdough starter is a mix of flour and water that holds wild yeast and bacteria, and it must be fed regularly."),
        ("I have been learning to bake sourdough, and the starter needs feeding every day.", "Hurricanes bring high winds and heavy rain that can damage power lines and leave coastal towns without electricity."),
        ("The storm knocked out power across the coast for three days.", "Adults who study a foreign language build vocabulary more slowly than children, but the effort has cognitive benefits."),
        ("Learning a second language as an adult is slow but it keeps the mind sharp.", "Admission fees at public museums have risen as funding from governments has fallen."),
        ("The museum raised its ticket prices again this year.", "In the trial, the medication reduced systolic blood pressure in a majority of the participants."),
        ("Our lab found that the new drug lowered blood pressure in most patients.", "Grey herons stand in shallow water along rivers and canals, waiting for fish."),
        ("I walk to work along the canal and watch the herons.", "Many young companies fail because they exhaust their funding before they reach customers."),
        ("The startup ran out of money before it shipped a product.", "A volcanic eruption can throw fine ash high into the air, and aircraft engines can be damaged by it, so airspace is closed."),
        ("Volcanic ash grounded flights across the continent for a week.", "Honey bees live in colonies, and workers gather nectar from flowers to make honey in the hive."),
    ];

    /// Prints the scores the cutoff in plop-index was chosen from. Run with
    /// `cargo test -p plop-app scores -- --nocapture`.
    #[test]
    fn scores_of_related_and_unrelated_pairs() {
        let Some(model) = model_for_tests() else {
            println!("skipped: no model folder");
            return;
        };
        let e = model.handle(true);
        let score = |a: &str, b: &str| {
            let v = e.embed(&[a, b]).unwrap();
            dot(&v[0], &v[1])
        };
        let related: Vec<f32> = RELATED.iter().map(|(a, b)| score(a, b)).collect();
        let unrelated: Vec<f32> = UNRELATED.iter().map(|(a, b)| score(a, b)).collect();
        println!("related   {:?}", related.iter().map(|s| format!("{s:.3}")).collect::<Vec<_>>());
        println!("unrelated {:?}", unrelated.iter().map(|s| format!("{s:.3}")).collect::<Vec<_>>());
        let lowest_related = related.iter().cloned().fold(f32::MAX, f32::min);
        let highest_unrelated = unrelated.iter().cloned().fold(f32::MIN, f32::max);
        println!("lowest related {lowest_related:.3} highest unrelated {highest_unrelated:.3} cutoff {}", plop_index::MIN_SCORE);
        assert!(lowest_related > highest_unrelated);
        assert!(plop_index::MIN_SCORE > highest_unrelated && plop_index::MIN_SCORE <= lowest_related);
    }
}
