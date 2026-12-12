//! The background indexer. One thread copies dropped files into the package,
//! extracts and splits them, and embeds the passages in random order, a few
//! at a time, so every source fills in evenly and can be searched at once.

use crate::db::{self, ErrorKind, NewParagraph, NewSource, Source};
use crate::import::importer_for;
use crate::{hash_bytes, split, IndexError, Result};
use plop_embed::Embedder;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Texts embedded per batch. Each batch is one commit.
pub const BATCH_SIZE: usize = 16;

/// What the indexer reports. Failures carry data only; the app words them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// A file was copied in and queued.
    Queued { source_id: i64, name: String },
    /// A file with the same content is already there, so nothing changed.
    Duplicate { name: String },
    /// A source holds passages now.
    Extracted { source_id: i64, passages: usize },
    /// A file failed. `source_id` is empty when it could not even be copied.
    Failed { source_id: Option<i64>, name: String, error: ErrorKind },
    /// A batch was embedded and committed. `remaining` counts texts still waiting.
    Embedded { remaining: usize },
    /// The embedding model failed. Work resumes on the next add or restart.
    EmbedFailed { detail: String },
    /// Nothing is left to do.
    Idle,
}

enum Msg {
    Add(PathBuf),
    WaitIdle(Sender<()>),
    Stop,
}

pub struct Indexer {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Indexer {
    /// Opens `db_path` (a plop.db inside the package folder), resumes any
    /// unfinished work and returns the receiver for progress. Sources are
    /// kept in `sources/` next to the db. Drop the receiver if not needed.
    pub fn start(db_path: &Path, embedder: Arc<dyn Embedder>) -> Result<(Indexer, Receiver<Progress>)> {
        let conn = db::open(db_path)?;
        let package = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let (tx, rx) = channel();
        let (ptx, prx) = channel();
        // Files that failed as unsupported may be readable now.
        let _ = db::requeue_unsupported(&conn, &|ext| importer_for(ext).is_some());
        let stop = Arc::new(AtomicBool::new(false));
        let mut w = Worker { stop: stop.clone(), conn, package, embedder, progress: ptx, rng: seed(db_path), rx, idle_waiters: Vec::new(), announced_idle: true };
        let handle = std::thread::Builder::new().name("plop-index".into()).spawn(move || w.run())?;
        Ok((Indexer { tx, stop, handle: Some(handle) }, prx))
    }

    /// Queues a file. The copy, extraction and embedding happen on the thread.
    pub fn add_file(&self, path: impl Into<PathBuf>) {
        let _ = self.tx.send(Msg::Add(path.into()));
    }

    /// Blocks until everything queued so far is done or has failed.
    pub fn wait_idle(&self) {
        let (tx, rx) = channel();
        if self.tx.send(Msg::WaitIdle(tx)).is_ok() {
            let _ = rx.recv();
        }
    }
}

impl Drop for Indexer {
    fn drop(&mut self) {
        // Tells a long extraction to give up; the Stop message covers the rest.
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn seed(path: &Path) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let s = t ^ ((std::process::id() as u64) << 32) ^ u64::from_str_radix(&crate::hash_text(&path.to_string_lossy()), 16).unwrap_or(7);
    if s == 0 { 0x9e3779b97f4a7c15 } else { s }
}

struct Worker {
    stop: Arc<AtomicBool>,
    conn: Connection,
    package: PathBuf,
    embedder: Arc<dyn Embedder>,
    progress: Sender<Progress>,
    rng: u64,
    rx: Receiver<Msg>,
    idle_waiters: Vec<Sender<()>>,
    announced_idle: bool,
}

impl Worker {
    fn next_random(&mut self) -> i64 {
        // xorshift64
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        (x >> 1) as i64
    }

    fn report(&self, p: Progress) {
        let _ = self.progress.send(p);
    }

    fn run(&mut self) {
        // After an embedding failure, wait for a new message before retrying.
        let mut embed_blocked = false;
        loop {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            // Take every message that is waiting.
            loop {
                match self.rx.try_recv() {
                    Ok(Msg::Stop) | Err(TryRecvError::Disconnected) => return,
                    Ok(m) => {
                        if !matches!(m, Msg::WaitIdle(_)) {
                            embed_blocked = false;
                        }
                        self.handle(m);
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            let queued = match db::queued_sources(&self.conn) {
                Ok(q) => q,
                Err(e) => {
                    self.report(Progress::EmbedFailed { detail: e.to_string() });
                    Vec::new()
                }
            };
            if let Some(src) = queued.into_iter().next() {
                self.announced_idle = false;
                self.extract(&src);
                continue;
            }
            if !embed_blocked {
                match self.embed_batch() {
                    Ok(true) => {
                        self.announced_idle = false;
                        continue;
                    }
                    Ok(false) => {}
                    Err(e) => {
                        self.report(Progress::EmbedFailed { detail: e.to_string() });
                        embed_blocked = true;
                    }
                }
            }
            // Nothing to do: tell everyone, then sleep until a message comes.
            if !self.announced_idle && !embed_blocked {
                self.report(Progress::Idle);
            }
            self.announced_idle = true;
            for w in self.idle_waiters.drain(..) {
                let _ = w.send(());
            }
            match self.rx.recv() {
                Ok(Msg::Stop) | Err(_) => return,
                Ok(m) => {
                    if !matches!(m, Msg::WaitIdle(_)) {
                        embed_blocked = false;
                    }
                    self.handle(m);
                }
            }
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Add(path) => {
                self.announced_idle = false;
                self.add(&path)
            }
            Msg::WaitIdle(tx) => self.idle_waiters.push(tx),
            Msg::Stop => {}
        }
    }

    fn fail_copy(&self, name: String) {
        self.report(Progress::Failed { source_id: None, name, error: ErrorKind::Unreadable });
    }

    fn add(&mut self, path: &Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Ok(bytes) = std::fs::read(path) else { return self.fail_copy(name) };
        let hash = hash_bytes(&bytes);
        match db::source_id_by_hash(&self.conn, &hash) {
            Ok(Some(id)) => {
                // Dropping a file that failed before, and is readable now, tries it again.
                let retry = matches!(db::get_source(&self.conn, id), Ok(Some(s)) if matches!(&s.error, Some(ErrorKind::Unsupported(e)) if importer_for(e).is_some()));
                if retry && db::requeue(&self.conn, id).unwrap_or(false) {
                    return self.report(Progress::Queued { source_id: id, name });
                }
                return self.report(Progress::Duplicate { name });
            }
            Ok(None) => {}
            Err(_) => return self.fail_copy(name),
        }
        let Ok(rel) = self.copy_into_package(&name, &bytes) else { return self.fail_copy(name) };
        let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let new = NewSource { kind: if ext.is_empty() { "file" } else { &ext }, title: &name, origin_url: None, path: &rel, content_hash: &hash };
        match db::add_source(&self.conn, &new) {
            Ok(Some(id)) => {
                self.report(Progress::Queued { source_id: id, name: name.clone() });
                if importer_for(&ext).is_none() {
                    self.fail_source(id, &name, ErrorKind::Unsupported(ext));
                }
            }
            Ok(None) => self.report(Progress::Duplicate { name }),
            Err(_) => self.fail_copy(name),
        }
    }

    /// Writes the bytes to sources/<name>, choosing "name 2.ext" and so on
    /// when a different file already has that name. Returns the relative path.
    fn copy_into_package(&self, name: &str, bytes: &[u8]) -> std::io::Result<String> {
        let dir = self.package.join("sources");
        std::fs::create_dir_all(&dir)?;
        let p = Path::new(name);
        let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut n = 1;
        loop {
            let candidate = if n == 1 { name.to_string() } else { format!("{stem} {n}{ext}") };
            let target = dir.join(&candidate);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
                Ok(mut f) => {
                    use std::io::Write;
                    f.write_all(bytes)?;
                    return Ok(format!("sources/{candidate}"));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A leftover from a stopped copy with the same bytes can be reused.
                    if std::fs::read(&target).map(|b| b == bytes).unwrap_or(false) {
                        return Ok(format!("sources/{candidate}"));
                    }
                    n += 1;
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn fail_source(&self, id: i64, name: &str, error: ErrorKind) {
        match db::set_failed(&self.conn, id, &error) {
            Ok(()) => self.report(Progress::Failed { source_id: Some(id), name: name.to_string(), error }),
            Err(e) => self.report(Progress::EmbedFailed { detail: e.to_string() }),
        }
    }

    fn extract(&mut self, src: &Source) {
        let ext = Path::new(&src.path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let file_name = Path::new(&src.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(importer) = importer_for(&ext) else {
            return self.fail_source(src.id, &src.title, ErrorKind::Unsupported(ext));
        };
        let Ok(bytes) = std::fs::read(self.package.join(&src.path)) else {
            return self.fail_source(src.id, &src.title, ErrorKind::Unreadable);
        };
        let extracted = match importer.extract_stoppable(&bytes, &file_name, &self.stop) {
            Ok(e) => e,
            // Quitting: leave the source queued so it is read next time.
            Err(IndexError::Stopped) => return,
            Err(IndexError::Protected) => return self.fail_source(src.id, &src.title, ErrorKind::Protected),
            Err(IndexError::Locked) => return self.fail_source(src.id, &src.title, ErrorKind::Locked),
            Err(IndexError::Unsupported(_)) => return self.fail_source(src.id, &src.title, ErrorKind::Unsupported(ext)),
            Err(_) => return self.fail_source(src.id, &src.title, ErrorKind::Unreadable),
        };
        let mut paragraphs: Vec<NewParagraph> = Vec::new();
        for (i, p) in extracted.paragraphs.iter().enumerate() {
            if i % 256 == 0 && self.stop.load(Ordering::Relaxed) {
                return;
            }
            if let Some(piece) = split::piece(&p.text) {
                paragraphs.push(NewParagraph { text: piece.text, locator: p.locator.clone(), sentences: piece.sentences });
            }
        }
        if paragraphs.is_empty() {
            return self.fail_source(src.id, &src.title, ErrorKind::NoText);
        }
        let count: usize = paragraphs.iter().map(|p| 1 + p.sentences.len()).sum();
        let mut rng = self.rng;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 1) as i64
        };
        let res = db::store_passages(&mut self.conn, src.id, &extracted.title, &paragraphs, &mut next);
        self.rng = rng;
        match res {
            Ok(()) => self.report(Progress::Extracted { source_id: src.id, passages: count }),
            Err(_) => self.fail_source(src.id, &src.title, ErrorKind::Unreadable),
        }
    }

    /// Embeds and commits one batch. False when nothing was pending.
    fn embed_batch(&mut self) -> Result<bool> {
        let model = self.embedder.model_id().to_string();
        let pending = db::pending_texts(&self.conn, &model, BATCH_SIZE)?;
        if pending.is_empty() {
            return Ok(false);
        }
        let texts: Vec<&str> = pending.iter().map(|(_, t)| t.as_str()).collect();
        let vectors = self.embedder.embed(&texts)?;
        let items: Vec<(String, Vec<f32>)> = pending.iter().map(|(h, _)| h.clone()).zip(vectors).collect();
        db::store_vectors(&mut self.conn, &model, &items)?;
        let remaining = db::pending_count(&self.conn, &model)?;
        self.report(Progress::Embedded { remaining });
        let _ = self.next_random();
        Ok(true)
    }
}
