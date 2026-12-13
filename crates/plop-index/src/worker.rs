//! The background indexer. One thread per document copies dropped files into
//! the package, stores what is extracted from them, and embeds the passages in
//! random order, a few at a time, so every source fills in evenly and can be
//! searched at once. Extraction and splitting run on the threads of `pool`, so
//! a slow source holds up nothing else. Pictured pages take much longer and are
//! read a turn at a time on the pool's thread for that. Only the document's own
//! thread writes to its database.

use crate::db::{self, ErrorKind, NewParagraph, NewSource, Source};
use crate::import::{importer_for, Extracted, Pass, Scan};
use crate::pool::{JobId, Permit, Pool};
use crate::watch::{self, Action, Entry, FolderWatch, Known, Record};
use crate::{copy_hashing, hash_file, resources, split, IndexError, Result};
use plop_embed::Embedder;
use rusqlite::Connection;
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

/// How long the folder must be quiet after an event before it is compared.
const DEBOUNCE: Duration = Duration::from_millis(300);
/// A comparison happens at least this often, in case events were missed.
const FALLBACK_SCAN: Duration = Duration::from_secs(30);
/// After an extraction is cancelled, how long before the source is tried again.
const RETRY_AFTER_CANCEL: Duration = Duration::from_secs(2);

/// Texts embedded per batch. Each batch is one commit.
pub const BATCH_SIZE: usize = 16;

/// What the indexer reports. Failures carry data only; the app words them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// A file was copied in and queued.
    Queued { source_id: i64, name: String },
    /// A file with the same content is already there, so nothing changed.
    Duplicate { name: String },
    /// A source was taken out of the index because its file left `sources/`.
    Removed { source_id: i64, name: String },
    /// Pages of a source are being read from their pictures. `total` counts
    /// those pages only, and `done` how many of them have been read.
    Scanning { source_id: i64, name: String, done: usize, total: usize },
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
    /// Compare the sources folder with the database.
    Scan,
    WaitIdle(Sender<()>),
    Stop,
    /// An extraction ended. `permit` is the memory it holds, if any.
    Read { source_id: i64, outcome: Outcome, permit: Option<Permit> },
    /// A pictured page was read, of the file with this hash.
    Page { source_id: i64, hash: String, page: usize, text: String, done: usize, total: usize },
}

/// What an extraction found.
enum Outcome {
    Text { title: String, paragraphs: Vec<NewParagraph> },
    Failed(ErrorKind),
    /// Pictured pages have to be read before the text is complete.
    Scan(Box<dyn Scan>),
    /// It was cancelled.
    Stopped,
}

/// A source waiting for extraction or being extracted, as it was when asked for.
struct Reading {
    source_id: i64,
    job: JobId,
    /// As stored in the database.
    path: String,
    hash: String,
    abs: PathBuf,
    size: i64,
    mtime: i64,
    cancel: Arc<AtomicBool>,
    /// Its pictured pages are being read, which takes none of the pool's slots.
    scanning: bool,
}

/// Shared so the watcher can cancel an extraction when its file goes.
#[derive(Clone, Default)]
struct Readings(Arc<Mutex<Vec<Reading>>>);

impl Readings {
    // Nothing panics while holding the lock, so a poisoned one is still sound.
    fn lock(&self) -> MutexGuard<'_, Vec<Reading>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn cancel_all(&self) {
        for r in self.lock().iter() {
            r.cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub struct Indexer {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
    readings: Readings,
    handle: Option<JoinHandle<()>>,
    watch: Option<FolderWatch>,
    wake: Option<Sender<()>>,
    watch_handle: Option<JoinHandle<()>>,
}

impl Indexer {
    /// Opens `db_path` (a plop.db inside the package folder), resumes any
    /// unfinished work and returns the receiver for progress. Sources are
    /// kept in `sources/` next to the db. Drop the receiver if not needed.
    pub fn start(db_path: &Path, embedder: Arc<dyn Embedder>) -> Result<(Indexer, Receiver<Progress>)> {
        Self::start_with_pool(db_path, embedder, Pool::shared())
    }

    fn start_with_pool(db_path: &Path, embedder: Arc<dyn Embedder>, pool: Arc<Pool>) -> Result<(Indexer, Receiver<Progress>)> {
        let conn = db::open(db_path)?;
        let package = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let (tx, rx) = channel();
        let (ptx, prx) = channel();
        // Files that failed as unsupported may be readable now.
        let _ = db::requeue_unsupported(&conn, &|ext| importer_for(ext).is_some());
        // So may PDFs with no text, now that pictured pages are read.
        if importer_for("pdf").is_some() {
            let _ = db::requeue_scans_once(&conn);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let readings = Readings::default();
        let mut w = Worker {
            stop: stop.clone(),
            conn,
            package: package.clone(),
            embedder,
            progress: ptx,
            rng: seed(db_path),
            rx,
            tx: tx.clone(),
            pool,
            idle_waiters: Vec::new(),
            announced_idle: true,
            readings: readings.clone(),
            earlier: Vec::new(),
            extras: Vec::new(),
            rescan_at: None,
            hold: HashMap::new(),
        };
        // Compare the folder with the database as soon as the thread starts.
        let _ = tx.send(Msg::Scan);
        let handle = std::thread::Builder::new().name("plop-index".into()).spawn(move || {
            resources::lower_thread_priority();
            w.run()
        })?;
        // The watch is a convenience: without it the periodic comparison still runs.
        let (wake, wake_rx) = channel();
        let watch = FolderWatch::start(&package, wake.clone()).ok();
        let watch_handle = {
            let (tx, stop, readings) = (tx.clone(), stop.clone(), readings.clone());
            std::thread::Builder::new().name("plop-watch".into()).spawn(move || {
                resources::lower_thread_priority();
                watch_loop(wake_rx, tx, stop, readings)
            })?
        };
        Ok((Indexer { tx, stop, readings, handle: Some(handle), watch, wake: Some(wake), watch_handle: Some(watch_handle) }, prx))
    }

    /// Queues a file. The copy, extraction and embedding happen in the background.
    pub fn add_file(&self, path: impl Into<PathBuf>) {
        let _ = self.tx.send(Msg::Add(path.into()));
    }

    /// Compares the sources folder with the index now, without waiting for the watcher.
    pub fn rescan(&self) {
        let _ = self.tx.send(Msg::Scan);
    }

    /// Tells the indexer to give up what it is doing, without waiting for it.
    /// Dropping it waits.
    pub fn stop(&self) {
        // Tells long extractions to give up; the Stop message covers the rest.
        self.stop.store(true, Ordering::Relaxed);
        self.readings.cancel_all();
        let _ = self.tx.send(Msg::Stop);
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
        self.stop();
        // Ending the watch closes the wake channel, which ends the watch thread.
        self.watch.take();
        self.wake.take();
        if let Some(h) = self.watch_handle.take() {
            let _ = h.join();
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Turns folder events into comparisons: waits for the folder to go quiet,
/// asks for a comparison, and asks again every `FALLBACK_SCAN`. While sources
/// are being read it also checks that their files are still there and
/// unchanged, and cancels a reading if not.
fn watch_loop(events: Receiver<()>, tx: Sender<Msg>, stop: Arc<AtomicBool>, readings: Readings) {
    use std::sync::mpsc::RecvTimeoutError::{Disconnected, Timeout};
    let mut last_scan = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match events.recv_timeout(Duration::from_millis(500)) {
            Ok(()) => {
                let first = Instant::now();
                loop {
                    match events.recv_timeout(DEBOUNCE) {
                        Ok(()) if first.elapsed() < Duration::from_secs(2) => {}
                        Ok(()) | Err(Timeout) => break,
                        Err(Disconnected) => return,
                    }
                }
                last_scan = Instant::now();
                if tx.send(Msg::Scan).is_err() {
                    return;
                }
            }
            Err(Timeout) => {}
            Err(Disconnected) => return,
        }
        if last_scan.elapsed() >= FALLBACK_SCAN {
            last_scan = Instant::now();
            if tx.send(Msg::Scan).is_err() {
                return;
            }
        }
        let mut cancelled = false;
        for r in readings.lock().iter() {
            let gone = match std::fs::metadata(&r.abs) {
                Ok(m) => watch::stat_of(&m) != (r.size, r.mtime),
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
            if gone && !r.cancel.swap(true, Ordering::Relaxed) {
                cancelled = true;
            }
        }
        // A comparison takes back a reading that has not started.
        if cancelled && tx.send(Msg::Scan).is_err() {
            return;
        }
    }
}

/// Reads one file and splits it into passages. Runs on an extraction thread.
fn read_source(abs: &Path, ext: &str, file_name: &str, cancel: &AtomicBool) -> Outcome {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Outcome::Stopped;
    }
    let Some(importer) = importer_for(ext) else { return Outcome::Failed(ErrorKind::Unsupported(ext.to_string())) };
    let bytes = match resources::read_up_to(abs, resources::max_source_bytes(ext)) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Outcome::Failed(ErrorKind::TooLarge),
        Err(_) => return Outcome::Failed(ErrorKind::Unreadable),
    };
    match importer.first_pass(&bytes, file_name, cancel) {
        Ok(Pass::Done(extracted)) => text_outcome(extracted, cancel),
        Ok(Pass::Scan(scan)) => Outcome::Scan(scan),
        Err(error) => error_outcome(error, ext),
    }
}

fn error_outcome(error: IndexError, ext: &str) -> Outcome {
    match error {
        IndexError::Stopped => Outcome::Stopped,
        IndexError::Protected => Outcome::Failed(ErrorKind::Protected),
        IndexError::Locked => Outcome::Failed(ErrorKind::Locked),
        IndexError::Unsupported(_) => Outcome::Failed(ErrorKind::Unsupported(ext.to_string())),
        _ => Outcome::Failed(ErrorKind::Unreadable),
    }
}

/// Splits what was extracted into passages.
fn text_outcome(extracted: Extracted, cancel: &AtomicBool) -> Outcome {
    let mut paragraphs: Vec<NewParagraph> = Vec::new();
    for (i, p) in extracted.paragraphs.iter().enumerate() {
        if i % 256 == 0 && cancel.load(Ordering::Relaxed) {
            return Outcome::Stopped;
        }
        if let Some(piece) = split::piece(&p.text) {
            paragraphs.push(NewParagraph { text: piece.text, locator: p.locator.clone(), sentences: piece.sentences });
        }
    }
    if paragraphs.is_empty() {
        return Outcome::Failed(ErrorKind::NoText);
    }
    Outcome::Text { title: extracted.title, paragraphs }
}

/// One turn of a scan, on the pool's thread for those. True while pages are
/// left. When none are, or it failed or was cancelled, the document hears.
fn scan_turn(
    scan: &mut Option<Box<dyn Scan>>,
    source_id: i64,
    hash: &str,
    abs: &Path,
    cancel: &AtomicBool,
    tx: &Sender<Msg>,
) -> bool {
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        if cancel.load(Ordering::Relaxed) {
            return Some(Outcome::Stopped);
        }
        let Some(pages) = scan.as_mut() else { return Some(Outcome::Stopped) };
        let total = pages.total();
        let turn = pages.turn(abs, resources::SCAN_PAGES_PER_TURN, cancel, &mut |page, text, done| {
            let _ = tx.send(Msg::Page { source_id, hash: hash.to_string(), page, text: text.to_string(), done, total });
        });
        match turn {
            Ok(false) => None,
            Ok(true) => scan.take().map(|s| match s.finish() {
                Ok(extracted) => text_outcome(extracted, cancel),
                Err(error) => error_outcome(error, "pdf"),
            }),
            Err(error) => Some(error_outcome(error, "pdf")),
        }
    }))
    .unwrap_or(Some(Outcome::Failed(ErrorKind::Unreadable)));
    let Some(outcome) = outcome else { return true };
    let _ = tx.send(Msg::Read { source_id, outcome, permit: None });
    false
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
    /// Handed to extraction jobs, to send back what they found.
    tx: Sender<Msg>,
    pool: Arc<Pool>,
    idle_waiters: Vec<Sender<()>>,
    announced_idle: bool,
    readings: Readings,
    /// The listing at the last comparison, to see whether files are still changing.
    earlier: Vec<Entry>,
    /// Files in the folder that need no record, each with its content hash:
    /// a second copy of an indexed file, or a file that can't be read (empty hash).
    extras: Vec<(Known, String)>,
    /// Compare again at this time, because a file was still being copied.
    rescan_at: Option<Instant>,
    /// Sources whose extraction was cancelled, left alone until this time.
    hold: HashMap<i64, Instant>,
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
        self.work();
        self.wind_down();
    }

    /// Takes back the extractions that have not started and waits for the
    /// others, so nothing reads from the package once the indexer is gone. A
    /// scan is not waited for, since a page can take a while and another
    /// document's turn may come first. It ends itself at its next page.
    fn wind_down(&mut self) {
        self.readings.cancel_all();
        self.readings.lock().retain(|r| !r.scanning && !self.pool.withdraw(r.job));
        loop {
            // Once no reading is left to wait for, take what has arrived.
            let msg = if self.readings.lock().is_empty() { self.rx.try_recv().ok() } else { self.rx.recv().ok() };
            match msg {
                Some(Msg::Read { source_id, .. }) => self.readings.lock().retain(|r| r.source_id != source_id),
                Some(Msg::Page { hash, page, text, .. }) => self.save_page(&hash, page, &text),
                Some(_) => {}
                None => return,
            }
        }
    }

    /// A page that can't be saved is only read again if the scan is interrupted.
    fn save_page(&self, hash: &str, page: usize, text: &str) {
        let _ = db::save_page(&self.conn, hash, page, text);
    }

    fn work(&mut self) {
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
                        if matches!(m, Msg::Add(_)) {
                            embed_blocked = false;
                        }
                        self.handle(m);
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            let now = Instant::now();
            if self.rescan_at.is_some_and(|t| t <= now) {
                self.compare();
            }
            self.hold.retain(|_, t| *t > now);
            self.start_readings();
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
            // Nothing to do until an extraction ends or a message comes. With
            // none under way, tell everyone first.
            if self.readings.lock().is_empty() {
                if !self.announced_idle && !embed_blocked {
                    self.report(Progress::Idle);
                }
                self.announced_idle = true;
                for w in self.idle_waiters.drain(..) {
                    let _ = w.send(());
                }
            }
            let wake = self.rescan_at.into_iter().chain(self.hold.values().copied()).min();
            let msg = match wake {
                Some(t) => match self.rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                    Ok(m) => Some(m),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                    Err(_) => return,
                },
                None => match self.rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => return,
                },
            };
            match msg {
                Some(Msg::Stop) => return,
                Some(m) => {
                    if matches!(m, Msg::Add(_)) {
                        embed_blocked = false;
                    }
                    self.handle(m);
                }
                None => {}
            }
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Add(path) => {
                self.announced_idle = false;
                self.add(&path)
            }
            Msg::Scan => self.compare(),
            Msg::WaitIdle(tx) => self.idle_waiters.push(tx),
            Msg::Stop => {}
            Msg::Read { source_id, outcome, permit } => {
                self.finish_reading(source_id, outcome);
                // The memory counts until the text is stored.
                drop(permit);
            }
            Msg::Page { source_id, hash, page, text, done, total } => {
                self.save_page(&hash, page, &text);
                if let Some(name) = self.scan_name(source_id) {
                    self.report(Progress::Scanning { source_id, name, done, total });
                }
            }
        }
    }

    fn fail_copy(&self, name: String) {
        self.report(Progress::Failed { source_id: None, name, error: ErrorKind::Unreadable });
    }

    fn add(&mut self, path: &Path) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Ok(hash) = hash_file(path) else { return self.fail_copy(name) };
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
        // The record takes the hash of what was copied, in case the file changed meanwhile.
        let Ok((rel, hash)) = self.copy_into_package(path, &name, &hash) else { return self.fail_copy(name) };
        let ext = Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        // The copy is recorded with its own size and time, so the next folder comparison finds nothing to do.
        let (size, mtime) = std::fs::metadata(self.package.join(&rel)).map(|m| watch::stat_of(&m)).map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
        let new = NewSource { kind: if ext.is_empty() { "file" } else { &ext }, title: &name, origin_url: None, path: &rel, content_hash: &hash, size, mtime };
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

    /// Copies the file at `from` to sources/<name>, choosing "name 2.ext" and so
    /// on when a different file already has that name. `hash` is the file's.
    /// Returns the relative path and the hash of the copy.
    fn copy_into_package(&self, from: &Path, name: &str, hash: &str) -> std::io::Result<(String, String)> {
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
                Ok(f) => {
                    let copied = std::fs::File::open(from).and_then(|source| copy_hashing(source, f));
                    if copied.is_err() {
                        let _ = std::fs::remove_file(&target);
                    }
                    return Ok((format!("sources/{candidate}"), copied?));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    // A leftover from a stopped copy with the same bytes can be reused.
                    if hash_file(&target).is_ok_and(|h| h == hash) {
                        return Ok((format!("sources/{candidate}"), hash.to_string()));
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

    /// Asks for queued sources to be extracted, oldest first, up to as many as
    /// the pool runs at once, so that documents take turns.
    fn start_readings(&mut self) {
        let queued = match db::queued_sources(&self.conn) {
            Ok(q) => q,
            Err(e) => return self.report(Progress::EmbedFailed { detail: e.to_string() }),
        };
        for src in queued {
            {
                let readings = self.readings.lock();
                if readings.iter().filter(|r| !r.scanning).count() >= self.pool.slots() {
                    return;
                }
                if readings.iter().any(|r| r.source_id == src.id) {
                    continue;
                }
            }
            if !self.hold.contains_key(&src.id) {
                self.announced_idle = false;
                self.start_reading(src);
            }
        }
    }

    fn start_reading(&mut self, src: Source) {
        let ext = Path::new(&src.path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let file_name = Path::new(&src.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if importer_for(&ext).is_none() {
            return self.fail_source(src.id, &src.title, ErrorKind::Unsupported(ext));
        }
        let abs = self.package.join(&src.path);
        let Ok((size, mtime)) = std::fs::metadata(&abs).map(|m| watch::stat_of(&m)) else {
            return self.fail_source(src.id, &src.title, ErrorKind::Unreadable);
        };
        if size as u64 > resources::max_source_bytes(&ext) {
            return self.fail_source(src.id, &src.title, ErrorKind::TooLarge);
        }
        let cancel = Arc::new(AtomicBool::new(self.stop.load(Ordering::Relaxed)));
        let job = {
            let (tx, abs, cancel, source_id) = (self.tx.clone(), abs.clone(), cancel.clone(), src.id);
            self.pool.submit(resources::extraction_cost(size as u64), move |permit| {
                // The document must hear back even if an importer panics.
                let outcome = catch_unwind(AssertUnwindSafe(|| read_source(&abs, &ext, &file_name, &cancel)))
                    .unwrap_or(Outcome::Failed(ErrorKind::Unreadable));
                let _ = tx.send(Msg::Read { source_id, outcome, permit: Some(permit) });
            })
        };
        let reading = Reading { source_id: src.id, job, path: src.path, hash: src.content_hash, abs, size, mtime, cancel, scanning: false };
        self.readings.lock().push(reading);
    }

    /// The file name of a source whose scan is still wanted.
    fn scan_name(&self, source_id: i64) -> Option<String> {
        let readings = self.readings.lock();
        let r = readings.iter().find(|r| r.source_id == source_id && !r.cancel.load(Ordering::Relaxed))?;
        Path::new(&r.path).file_name().map(|n| n.to_string_lossy().into_owned())
    }

    /// Queues the reading of a source's pictured pages.
    fn start_scan(&mut self, mut reading: Reading, mut scan: Box<dyn Scan>) {
        reading.scanning = true;
        scan.restore(db::saved_pages(&self.conn, &reading.hash).unwrap_or_default());
        let (source_id, done, total) = (reading.source_id, scan.done(), scan.total());
        let (tx, abs, cancel) = (self.tx.clone(), reading.abs.clone(), reading.cancel.clone());
        let hash = reading.hash.clone();
        let mut scan = Some(scan);
        self.readings.lock().push(reading);
        if let Some(name) = self.scan_name(source_id) {
            self.report(Progress::Scanning { source_id, name, done, total });
        }
        self.pool.submit_turns(resources::RECOGNITION_MEMORY, move || {
            scan_turn(&mut scan, source_id, &hash, &abs, &cancel, &tx)
        });
    }

    /// Stores what an extraction found, unless the source or its file changed
    /// while it was being read.
    fn finish_reading(&mut self, source_id: i64, outcome: Outcome) {
        let reading = {
            let mut readings = self.readings.lock();
            let Some(at) = readings.iter().position(|r| r.source_id == source_id) else { return };
            readings.remove(at)
        };
        self.announced_idle = false;
        if self.stop.load(Ordering::Relaxed) {
            return;
        }
        // Removed, renamed or edited: the comparison that saw it reported that,
        // and a source still queued is asked for again.
        let Some(src) = self.still_wanted(&reading) else { return };
        let changed = std::fs::metadata(&reading.abs).map(|m| watch::stat_of(&m)).ok() != Some((reading.size, reading.mtime));
        if changed || reading.cancel.load(Ordering::Relaxed) {
            return self.try_later(source_id);
        }
        match outcome {
            Outcome::Scan(scan) => self.start_scan(reading, scan),
            Outcome::Stopped => self.try_later(source_id),
            Outcome::Failed(error) => self.fail_source(source_id, &src.title, error),
            Outcome::Text { title, paragraphs } => {
                let count: usize = paragraphs.iter().map(|p| 1 + p.sentences.len()).sum();
                let mut rng = self.rng;
                let mut next = || {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    (rng >> 1) as i64
                };
                let res = db::store_passages(&mut self.conn, source_id, &title, &paragraphs, &mut next);
                self.rng = rng;
                match res {
                    Ok(()) => self.report(Progress::Extracted { source_id, passages: count }),
                    Err(_) => self.fail_source(source_id, &src.title, ErrorKind::Unreadable),
                }
            }
        }
    }

    /// The source a reading is for, when it is still queued with the same file.
    fn still_wanted(&self, reading: &Reading) -> Option<Source> {
        let src = db::get_source(&self.conn, reading.source_id).ok().flatten()?;
        (src.status == db::Status::Queued && src.content_hash == reading.hash && src.path == reading.path).then_some(src)
    }

    /// An extraction was cancelled. Compare the folder at once and leave the
    /// source alone for a moment.
    fn try_later(&mut self, source_id: i64) {
        self.hold.insert(source_id, Instant::now() + RETRY_AFTER_CANCEL);
        self.rescan_at = Some(Instant::now());
    }

    /// Compares the folder, then cancels the readings the result has overtaken.
    fn compare(&mut self) {
        self.scan();
        let mut held = Vec::new();
        self.readings.lock().retain(|r| {
            let wanted = self.still_wanted(r).is_some();
            if !wanted {
                r.cancel.store(true, Ordering::Relaxed);
            }
            // One that has started is left to notice and report back.
            if r.cancel.load(Ordering::Relaxed) && self.pool.withdraw(r.job) {
                if wanted {
                    held.push(r.source_id);
                }
                return false;
            }
            true
        });
        for id in held {
            self.try_later(id);
        }
    }

    /// Compares `sources/` with the database and applies the difference.
    /// Quiet about everything it can't read. A folder that can't be listed
    /// changes nothing, and records are only removed when their file is
    /// confirmed to be not found.
    fn scan(&mut self) {
        self.rescan_at = None;
        let now = SystemTime::now();
        let Ok(listing) = watch::list_folder(&self.package, &self.earlier, now) else { return };
        self.earlier = listing.clone();
        let Ok(sources) = db::list_sources(&self.conn) else { return };
        let records: Vec<Record> = sources.iter().map(|s| Record { id: s.id, path: s.path.clone(), size: s.size, mtime: s.mtime }).collect();
        self.extras.retain(|(k, _)| listing.iter().any(|e| e.path == k.path && e.size == k.size && e.mtime == k.mtime));
        let known: Vec<Known> = self.extras.iter().map(|(k, _)| k.clone()).collect();
        if listing.iter().any(|e| !e.settled) {
            self.rescan_at = Some(Instant::now() + Duration::from_secs(1));
        }
        let actions = watch::plan(&listing, &records, &known);
        let in_folder = |p: &str| listing.iter().any(|e| e.path == p);
        let mut changed = false;
        // First the files that are new or different.
        for action in &actions {
            let Action::Inspect { path } = action else { continue };
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            let Some(entry) = listing.iter().find(|e| &e.path == path) else { continue };
            let known_entry = Known { path: path.clone(), size: entry.size, mtime: entry.mtime };
            let Ok(hash) = hash_file(&self.package.join(path)) else {
                self.extras.push((known_entry, String::new()));
                continue;
            };
            let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let same_path = sources.iter().find(|s| &s.path == path).map(|s| s.id).and_then(|id| db::get_source(&self.conn, id).ok().flatten());
            let by_hash = db::source_id_by_hash(&self.conn, &hash).ok().flatten().and_then(|id| db::get_source(&self.conn, id).ok().flatten());
            if let Some(rec) = same_path {
                if rec.content_hash == hash {
                    let _ = db::set_stat(&self.conn, rec.id, entry.size, entry.mtime);
                } else if by_hash.is_some() {
                    // Edited into a copy of another source: that one stays, this record goes.
                    if db::remove_source(&mut self.conn, rec.id).is_ok() {
                        self.report(Progress::Removed { source_id: rec.id, name: rec.title.clone() });
                        self.extras.push((known_entry, hash));
                        changed = true;
                    }
                } else if db::reset_for_reindex(&mut self.conn, rec.id, &hash, entry.size, entry.mtime).is_ok() {
                    self.report(Progress::Removed { source_id: rec.id, name: rec.title.clone() });
                    self.report(Progress::Queued { source_id: rec.id, name });
                    changed = true;
                }
            } else if let Some(rec) = by_hash {
                if in_folder(&rec.path) {
                    // A second copy of an indexed file: nothing to index.
                    self.extras.push((known_entry, hash));
                } else if db::set_path(&self.conn, rec.id, path, entry.size, entry.mtime).is_ok() {
                    // Moved or renamed: same content, so the path changes, and so does a title that was only the file name.
                    if self.retitle(&rec, path) {
                        changed = true;
                    }
                }
            } else {
                let ext = Path::new(path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                let new = NewSource {
                    kind: if ext.is_empty() { "file" } else { &ext },
                    title: &name,
                    origin_url: None,
                    path,
                    content_hash: &hash,
                    size: Some(entry.size),
                    mtime: Some(entry.mtime),
                };
                if let Ok(Some(id)) = db::add_source(&self.conn, &new) {
                    changed = true;
                    self.report(Progress::Queued { source_id: id, name: name.clone() });
                    if importer_for(&ext).is_none() {
                        self.fail_source(id, &name, ErrorKind::Unsupported(ext));
                    }
                }
            }
        }
        // Then the sources whose file is gone.
        for action in &actions {
            let Action::Missing { id } = action else { continue };
            let Ok(Some(rec)) = db::get_source(&self.conn, *id) else { continue };
            if in_folder(&rec.path) {
                continue;
            }
            // Only a clear "not found" counts. Anything else may be a read problem.
            match std::fs::symlink_metadata(self.package.join(&rec.path)) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                _ => continue,
            }
            // Another copy with the same content takes over the passages.
            if let Some(pos) = self.extras.iter().position(|(k, h)| *h == rec.content_hash && in_folder(&k.path)) {
                let (k, _) = self.extras.remove(pos);
                if db::set_path(&self.conn, rec.id, &k.path, k.size, k.mtime).is_ok() && self.retitle(&rec, &k.path) {
                    changed = true;
                }
                continue;
            }
            if db::remove_source(&mut self.conn, rec.id).is_ok() {
                self.report(Progress::Removed { source_id: rec.id, name: rec.title });
                changed = true;
            }
        }
        if changed {
            self.announced_idle = false;
        }
    }

    /// After a rename, a title that was only the old file name follows the new one.
    /// A title from the book's own metadata stays. True when the title changed.
    fn retitle(&mut self, rec: &db::Source, new_path: &str) -> bool {
        let file = |p: &str| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let (old_name, new_name) = (file(&rec.path), file(new_path));
        if old_name == new_name {
            return false;
        }
        let new_title = if rec.title == old_name {
            new_name
        } else if rec.title == crate::import::stem(&old_name) {
            crate::import::stem(&new_name)
        } else {
            return false;
        };
        if db::set_title(&self.conn, rec.id, &new_title).is_err() {
            return false;
        }
        self.report(Progress::Removed { source_id: rec.id, name: rec.title.clone() });
        true
    }

    /// Embeds and commits one batch. False when nothing was pending.
    fn embed_batch(&mut self) -> Result<bool> {
        let model = self.embedder.model_id().to_string();
        let pending = db::pending_texts(&self.conn, &model, BATCH_SIZE)?;
        if pending.is_empty() {
            return Ok(false);
        }
        let texts: Vec<&str> = pending.iter().map(|(_, t)| t.as_str()).collect();
        let vectors = self.embedder.embed_background(&texts)?;
        let items: Vec<(String, Vec<f32>)> = pending.iter().map(|(h, _)| h.clone()).zip(vectors).collect();
        db::store_vectors(&mut self.conn, &model, &items)?;
        let remaining = db::pending_count(&self.conn, &model)?;
        self.report(Progress::Embedded { remaining });
        let _ = self.next_random();
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plop_embed::FakeEmbedder;

    const SOON: Duration = Duration::from_secs(10);
    const A: &str = "Coffee improves alertness in tired adults. The caffeine in coffee blocks adenosine receptors.";
    const B: &str = "Granite quarries in Vermont supply stone for buildings and monuments across the country.";

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("plop-worker-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("package/sources")).unwrap();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        dir
    }

    fn input(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join("in").join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    fn start(dir: &Path, pool: &Arc<Pool>) -> (Indexer, Receiver<Progress>) {
        Indexer::start_with_pool(&dir.join("package/plop.db"), Arc::new(FakeEmbedder::new()), pool.clone()).unwrap()
    }

    fn sources(dir: &Path) -> Vec<Source> {
        db::list_sources(&db::open(&dir.join("package/plop.db")).unwrap()).unwrap()
    }

    /// Fills one slot, as a slow source would, until the sender is dropped.
    fn occupy(pool: &Pool) -> Sender<()> {
        let (release, wait) = channel::<()>();
        let (started, has_started) = channel();
        pool.submit(1, move |_permit| {
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        has_started.recv_timeout(SOON).unwrap();
        release
    }

    fn until(rx: &Receiver<Progress>, wanted: impl Fn(&Progress) -> bool) -> Vec<Progress> {
        let mut seen = Vec::new();
        loop {
            let p = rx.recv_timeout(SOON).unwrap_or_else(|_| panic!("not reported, only {seen:?}"));
            let done = wanted(&p);
            seen.push(p);
            if done {
                return seen;
            }
        }
    }

    #[test]
    fn while_extraction_waits_drops_are_taken_and_embedding_goes_on() {
        let dir = temp("busy");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        // A source extracted earlier whose passages still have no vectors.
        {
            let mut conn = db::open(&dir.join("package/plop.db")).unwrap();
            let new = NewSource { kind: "txt", title: "old", origin_url: None, path: "sources/old.txt", content_hash: "old", size: None, mtime: None };
            std::fs::write(dir.join("package/sources/old.txt"), B).unwrap();
            let id = db::add_source(&conn, &new).unwrap().unwrap();
            let paragraphs = [NewParagraph { text: B.into(), locator: String::new(), sentences: vec![] }];
            db::store_passages(&mut conn, id, "old", &paragraphs, &mut || 1).unwrap();
        }
        let slow = occupy(&pool);
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(input(&dir, "a.txt", A));
        let seen = until(&rx, |p| matches!(p, Progress::Queued { .. }));
        if !seen.iter().any(|p| matches!(p, Progress::Embedded { .. })) {
            until(&rx, |p| matches!(p, Progress::Embedded { .. }));
        }
        // Not idle while a source waits.
        let (done, waited) = channel();
        ix.tx.send(Msg::WaitIdle(done)).unwrap();
        assert!(waited.recv_timeout(Duration::from_millis(200)).is_err());
        drop(slow);
        waited.recv_timeout(SOON).unwrap();
        until(&rx, |p| matches!(p, Progress::Idle));
        assert!(sources(&dir).iter().all(|s| s.status == db::Status::Ready));
    }

    #[test]
    fn many_files_are_all_extracted() {
        let dir = temp("many");
        let pool = Arc::new(Pool::new(3, resources::MEMORY_BUDGET));
        let (ix, rx) = start(&dir, &pool);
        for i in 0..12 {
            ix.add_file(input(&dir, &format!("{i}.txt"), &format!("File number {i} says something useful about subject{i} here.")));
        }
        ix.wait_idle();
        assert_eq!(rx.try_iter().filter(|p| matches!(p, Progress::Extracted { .. })).count(), 12);
        assert!(sources(&dir).iter().all(|s| s.status == db::Status::Ready));
    }

    #[test]
    fn closing_does_not_wait_for_a_slot() {
        let dir = temp("close");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let slow = occupy(&pool);
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(input(&dir, "a.txt", A));
        until(&rx, |p| matches!(p, Progress::Queued { .. }));
        // Would hang here if it waited for the other work.
        drop(ix);
        assert_eq!(sources(&dir)[0].status, db::Status::Queued);
        drop(slow);
        // The work left behind is picked up on the next open.
        let (ix, _rx) = start(&dir, &pool);
        ix.wait_idle();
        assert_eq!(sources(&dir)[0].status, db::Status::Ready);
    }

    #[test]
    fn a_file_removed_while_it_waits_is_not_extracted() {
        let dir = temp("removed");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let slow = occupy(&pool);
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(input(&dir, "a.txt", A));
        until(&rx, |p| matches!(p, Progress::Queued { .. }));
        std::fs::remove_file(dir.join("package/sources/a.txt")).unwrap();
        ix.rescan();
        until(&rx, |p| matches!(p, Progress::Removed { .. }));
        // The slot is still taken, and the document is done all the same.
        ix.wait_idle();
        assert!(sources(&dir).is_empty());
        assert!(!rx.try_iter().any(|p| matches!(p, Progress::Failed { .. })));
        drop(slow);
    }

    #[cfg(target_os = "macos")]
    fn scan_input(dir: &Path, name: &str, pages: usize) -> PathBuf {
        use crate::testpdf::{pdf, Page};
        // Pages that say the same would be taken for running headers.
        const WORDS: [&str; 11] =
            ["granite", "lichen", "coffee", "harbour", "violin", "orchard", "glacier", "lantern", "meadow", "copper", "falcon"];
        let lines: Vec<[String; 2]> = WORDS[..pages]
            .iter()
            .map(|w| [format!("The {w} is described on this page in some detail,"), format!("and more about the {w} follows underneath it.")])
            .collect();
        let lines: Vec<[&str; 2]> = lines.iter().map(|[a, b]| [a.as_str(), b.as_str()]).collect();
        let pages: Vec<Page> = lines.iter().map(|l| Page::scan(l)).collect();
        let p = dir.join("in").join(name);
        std::fs::write(&p, pdf(&pages)).unwrap();
        p
    }

    /// Keeps the scan thread busy until the sender is dropped.
    #[cfg(target_os = "macos")]
    fn occupy_scans(pool: &Pool) -> Sender<()> {
        let (release, wait) = channel::<()>();
        let (started, has_started) = channel();
        pool.submit_turns(1, move || {
            let _ = started.send(());
            let _ = wait.recv();
            false
        });
        has_started.recv_timeout(SOON).unwrap();
        release
    }

    /// Recognition can take half a minute the first time a program uses it.
    #[cfg(target_os = "macos")]
    fn read_scan(rx: &Receiver<Progress>) -> Vec<usize> {
        let mut pages = Vec::new();
        loop {
            match rx.recv_timeout(Duration::from_secs(120)).expect("the scan goes on") {
                Progress::Scanning { done, .. } => pages.push(done),
                Progress::Extracted { .. } => return pages,
                p @ Progress::Failed { .. } => panic!("{p:?} after pages {pages:?}"),
                _ => {}
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_scan_reports_its_pages_and_takes_no_slot() {
        let dir = temp("scan");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let slow = occupy_scans(&pool);
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(scan_input(&dir, "scan.pdf", 2));
        let seen = until(&rx, |p| matches!(p, Progress::Scanning { done: 0, total: 2, .. }));
        assert!(matches!(seen.last(), Some(Progress::Scanning { name, .. }) if name == "scan.pdf"));
        // The only slot is free for another file while the scan waits.
        ix.add_file(input(&dir, "a.txt", A));
        until(&rx, |p| matches!(p, Progress::Extracted { .. }));
        drop(slow);
        assert_eq!(read_scan(&rx), [1, 2]);
        ix.wait_idle();
        assert!(sources(&dir).iter().all(|s| s.status == db::Status::Ready));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn closing_does_not_wait_for_a_scan_and_removing_one_ends_it() {
        let dir = temp("scan-close");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let slow = occupy_scans(&pool);
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(scan_input(&dir, "scan.pdf", 1));
        until(&rx, |p| matches!(p, Progress::Scanning { .. }));
        // Would hang here if it waited for the scan's turn.
        drop(ix);
        assert_eq!(sources(&dir)[0].status, db::Status::Queued);

        let (ix, rx) = start(&dir, &pool);
        until(&rx, |p| matches!(p, Progress::Scanning { .. }));
        std::fs::remove_file(dir.join("package/sources/scan.pdf")).unwrap();
        ix.rescan();
        until(&rx, |p| matches!(p, Progress::Removed { .. }));
        drop(slow);
        ix.wait_idle();
        assert!(sources(&dir).is_empty());
        assert!(!rx.try_iter().any(|p| matches!(p, Progress::Failed { .. } | Progress::Extracted { .. })));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_interrupted_scan_goes_on_where_it_was() {
        let dir = temp("scan-resume");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let pages = resources::SCAN_PAGES_PER_TURN + 1;
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(scan_input(&dir, "scan.pdf", pages));
        let done = |n: usize| move |p: &Progress| matches!(p, Progress::Scanning { done, .. } if *done >= n);
        let long = Duration::from_secs(120);
        while !done(1)(&rx.recv_timeout(long).unwrap()) {}
        // Takes the scan thread when the first turn ends, so the last page waits.
        let (release, wait) = channel::<()>();
        pool.submit_turns(1, move || {
            let _ = wait.recv();
            false
        });
        while !done(pages - 1)(&rx.recv_timeout(long).unwrap()) {}
        drop(ix);
        drop(release);
        let conn = db::open(&dir.join("package/plop.db")).unwrap();
        let hash = sources(&dir)[0].content_hash.clone();
        assert_eq!(db::saved_pages(&conn, &hash).unwrap().len(), pages - 1);
        // Stands for the first page, to show it is not read a second time.
        db::save_page(&conn, &hash, 0, "This sentence was saved earlier and stands for the first page.").unwrap();

        let (ix, rx) = start(&dir, &pool);
        let seen = until(&rx, |p| matches!(p, Progress::Scanning { .. }));
        assert!(matches!(seen.last(), Some(Progress::Scanning { done, total, .. }) if (*done, *total) == (pages - 1, pages)));
        assert_eq!(read_scan(&rx), [pages]);
        ix.wait_idle();
        let stored: i64 = conn
            .query_row("SELECT COUNT(*) FROM passage WHERE text LIKE 'This sentence was saved earlier%'", [], |r| r.get(0))
            .unwrap();
        assert!(stored > 0);
        assert!(db::saved_pages(&conn, &hash).unwrap().is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_scan_that_failed_before_is_read_on_opening_and_an_empty_one_only_once() {
        use crate::testpdf::{pdf, Page};
        let dir = temp("scan-retry");
        // A document from before scans could be read.
        {
            let conn = db::open(&dir.join("package/plop.db")).unwrap();
            std::fs::copy(scan_input(&dir, "scan.pdf", 1), dir.join("package/sources/scan.pdf")).unwrap();
            std::fs::write(dir.join("package/sources/blank.pdf"), pdf(&[Page::scan(&[])])).unwrap();
            for name in ["scan", "blank"] {
                let path = format!("sources/{name}.pdf");
                let hash = hash_file(&dir.join("package").join(&path)).unwrap();
                let new = NewSource { kind: "pdf", title: name, origin_url: None, path: &path, content_hash: &hash, size: None, mtime: None };
                let id = db::add_source(&conn, &new).unwrap().unwrap();
                db::set_failed(&conn, id, &ErrorKind::NoText).unwrap();
            }
        }
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let statuses = || sources(&dir).iter().map(|s| s.status).collect::<Vec<_>>();
        let (ix, rx) = start(&dir, &pool);
        read_scan(&rx);
        // The blank one is read too, and fails again.
        until(&rx, |p| matches!(p, Progress::Idle));
        assert_eq!(statuses(), [db::Status::Ready, db::Status::Failed]);
        drop(ix);
        let (ix, rx) = start(&dir, &pool);
        ix.wait_idle();
        assert_eq!(statuses(), [db::Status::Ready, db::Status::Failed]);
        assert!(!rx.try_iter().any(|p| matches!(p, Progress::Scanning { .. } | Progress::Failed { .. })));
    }

    #[test]
    fn a_file_renamed_while_it_waits_is_read_under_its_new_name() {
        let dir = temp("renamed");
        let pool = Arc::new(Pool::new(1, resources::MEMORY_BUDGET));
        let slow = occupy(&pool);
        let (ix, rx) = start(&dir, &pool);
        ix.add_file(input(&dir, "a.txt", A));
        until(&rx, |p| matches!(p, Progress::Queued { .. }));
        let (from, to) = (dir.join("package/sources/a.txt"), dir.join("package/sources/b.txt"));
        // Old enough to count as fully copied.
        let file = std::fs::OpenOptions::new().write(true).open(&from).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(30)).unwrap();
        std::fs::rename(&from, &to).unwrap();
        ix.rescan();
        until(&rx, |p| matches!(p, Progress::Removed { .. }));
        drop(slow);
        ix.wait_idle();
        let s = sources(&dir);
        assert_eq!((s.len(), s[0].path.as_str(), s[0].title.as_str(), s[0].status), (1, "sources/b.txt", "b", db::Status::Ready));
    }
}
