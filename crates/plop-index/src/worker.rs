//! The background indexer. One thread copies dropped files into the package,
//! extracts and splits them, and embeds the passages in random order, a few
//! at a time, so every source fills in evenly and can be searched at once.

use crate::db::{self, ErrorKind, NewParagraph, NewSource, Source};
use crate::import::importer_for;
use crate::watch::{self, Action, Entry, FolderWatch, Known, Record};
use crate::{copy_hashing, hash_file, resources, split, IndexError, Result};
use plop_embed::Embedder;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
}

/// The extraction under way, so the watcher can cancel it when its file goes.
struct Current {
    abs: PathBuf,
    size: i64,
    mtime: i64,
    cancel: Arc<AtomicBool>,
}

type CurrentSlot = Arc<Mutex<Option<Current>>>;

pub struct Indexer {
    tx: Sender<Msg>,
    stop: Arc<AtomicBool>,
    current: CurrentSlot,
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
        let conn = db::open(db_path)?;
        let package = db_path.parent().map(Path::to_path_buf).unwrap_or_default();
        let (tx, rx) = channel();
        let (ptx, prx) = channel();
        // Files that failed as unsupported may be readable now.
        let _ = db::requeue_unsupported(&conn, &|ext| importer_for(ext).is_some());
        let stop = Arc::new(AtomicBool::new(false));
        let current: CurrentSlot = Arc::new(Mutex::new(None));
        let mut w = Worker {
            stop: stop.clone(),
            conn,
            package: package.clone(),
            embedder,
            progress: ptx,
            rng: seed(db_path),
            rx,
            idle_waiters: Vec::new(),
            announced_idle: true,
            current: current.clone(),
            earlier: Vec::new(),
            extras: Vec::new(),
            rescan_at: None,
            hold_until: None,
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
            let (tx, stop, current) = (tx.clone(), stop.clone(), current.clone());
            std::thread::Builder::new().name("plop-watch".into()).spawn(move || {
                resources::lower_thread_priority();
                watch_loop(wake_rx, tx, stop, current)
            })?
        };
        Ok((Indexer { tx, stop, current, handle: Some(handle), watch, wake: Some(wake), watch_handle: Some(watch_handle) }, prx))
    }

    /// Queues a file. The copy, extraction and embedding happen on the thread.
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
        // Tells a long extraction to give up; the Stop message covers the rest.
        self.stop.store(true, Ordering::Relaxed);
        if let Some(c) = self.current.lock().ok().and_then(|g| g.as_ref().map(|c| c.cancel.clone())) {
            c.store(true, Ordering::Relaxed);
        }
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
/// asks for a comparison, and asks again every `FALLBACK_SCAN`. While a
/// source is being read it also checks that its file is still there and
/// unchanged, and cancels the reading if not.
fn watch_loop(events: Receiver<()>, tx: Sender<Msg>, stop: Arc<AtomicBool>, current: CurrentSlot) {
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
        if let Ok(guard) = current.lock() {
            if let Some(c) = guard.as_ref() {
                let gone = match std::fs::metadata(&c.abs) {
                    Ok(m) => watch::stat_of(&m) != (c.size, c.mtime),
                    Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                };
                if gone {
                    c.cancel.store(true, Ordering::Relaxed);
                }
            }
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
    current: CurrentSlot,
    /// The listing at the last comparison, to see whether files are still changing.
    earlier: Vec<Entry>,
    /// Files in the folder that need no record, each with its content hash:
    /// a second copy of an indexed file, or a file that can't be read (empty hash).
    extras: Vec<(Known, String)>,
    /// Compare again at this time, because a file was still being copied.
    rescan_at: Option<Instant>,
    /// Leave queued sources alone until this time.
    hold_until: Option<Instant>,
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
                        if !matches!(m, Msg::WaitIdle(_) | Msg::Scan) {
                            embed_blocked = false;
                        }
                        self.handle(m);
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            let now = Instant::now();
            if self.rescan_at.is_some_and(|t| t <= now) {
                self.scan();
            }
            if self.hold_until.is_some_and(|t| t <= now) {
                self.hold_until = None;
            }
            let queued = match db::queued_sources(&self.conn) {
                Ok(q) if self.hold_until.is_none() => q,
                Ok(_) => Vec::new(),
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
            let wake = [self.rescan_at, self.hold_until].into_iter().flatten().min();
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
                    if !matches!(m, Msg::WaitIdle(_) | Msg::Scan) {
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
            Msg::Scan => self.scan(),
            Msg::WaitIdle(tx) => self.idle_waiters.push(tx),
            Msg::Stop => {}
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

    fn extract(&mut self, src: &Source) {
        let ext = Path::new(&src.path).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let file_name = Path::new(&src.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(importer) = importer_for(&ext) else {
            return self.fail_source(src.id, &src.title, ErrorKind::Unsupported(ext));
        };
        let abs = self.package.join(&src.path);
        let bytes = match resources::read_up_to(&abs, resources::max_source_bytes(&ext)) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return self.fail_source(src.id, &src.title, ErrorKind::TooLarge),
            Err(_) => return self.fail_source(src.id, &src.title, ErrorKind::Unreadable),
        };
        // Tell the watcher what is being read, so it can cancel if the file goes.
        let cancel = Arc::new(AtomicBool::new(self.stop.load(Ordering::Relaxed)));
        let (size, mtime) = std::fs::metadata(&abs).map(|m| watch::stat_of(&m)).unwrap_or((src.size.unwrap_or(0), src.mtime.unwrap_or(0)));
        if let Ok(mut g) = self.current.lock() {
            *g = Some(Current { abs, size, mtime, cancel: cancel.clone() });
        }
        let result = importer.extract_stoppable(&bytes, &file_name, &cancel);
        if let Ok(mut g) = self.current.lock() {
            *g = None;
        }
        let extracted = match result {
            Ok(e) => e,
            // Quitting or file gone: leave the source queued. A comparison follows.
            Err(IndexError::Stopped) => return self.cancelled(),
            Err(IndexError::Protected) => return self.fail_source(src.id, &src.title, ErrorKind::Protected),
            Err(IndexError::Locked) => return self.fail_source(src.id, &src.title, ErrorKind::Locked),
            Err(IndexError::Unsupported(_)) => return self.fail_source(src.id, &src.title, ErrorKind::Unsupported(ext)),
            Err(_) => return self.fail_source(src.id, &src.title, ErrorKind::Unreadable),
        };
        let mut paragraphs: Vec<NewParagraph> = Vec::new();
        for (i, p) in extracted.paragraphs.iter().enumerate() {
            if i % 256 == 0 && (self.stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed)) {
                return self.cancelled();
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

    /// An extraction was cancelled. When not quitting, compare the folder at
    /// once and leave the source alone for a moment.
    fn cancelled(&mut self) {
        if !self.stop.load(Ordering::Relaxed) {
            self.hold_until = Some(Instant::now() + RETRY_AFTER_CANCEL);
            self.rescan_at = Some(Instant::now());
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
