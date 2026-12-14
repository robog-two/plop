//! Disk writes happen on their own thread so typing never waits for them.
//! The thread owns the store and handles jobs in order.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;

use plop_store::{Store, StoreError};

use crate::strings::{t, tf};

enum Job {
    Edit(String, bool, Sender<Result<i64, StoreError>>),
    History(Box<dyn FnOnce(&mut Store) + Send>),
    Move(PathBuf, bool, Sender<Result<(), StoreError>>),
    Run(Box<dyn FnOnce() + Send>),
}

pub struct Writer {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

pub fn disconnected() -> StoreError {
    std::io::Error::new(std::io::ErrorKind::BrokenPipe, t("problem.writer_stopped")).into()
}

impl Writer {
    pub fn start(mut store: Store) -> Writer {
        let (tx, rx) = channel::<Job>();
        let thread = std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                match job {
                    Job::Edit(text, extend, reply) => {
                        reply.send(store.save_edit(&text, extend)).ok();
                    }
                    Job::History(work) => work(&mut store),
                    Job::Move(target, replace, reply) => {
                        reply.send(store.move_to(&target, replace)).ok();
                    }
                    Job::Run(work) => work(),
                }
            }
        });
        Writer { jobs: Some(tx), thread: Some(thread) }
    }

    /// Queues a save and returns where the answer will arrive.
    pub fn save(&self, text: String) -> Receiver<Result<i64, StoreError>> {
        self.edit(text, false)
    }

    pub fn edit(&self, text: String, extend: bool) -> Receiver<Result<i64, StoreError>> {
        let (tx, rx) = channel();
        if let Some(jobs) = &self.jobs {
            jobs.send(Job::Edit(text, extend, tx)).ok();
        }
        rx
    }

    /// Serialize history reads and checkouts with writes and package moves.
    pub fn history<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store) -> plop_store::Result<T> + Send + 'static,
    ) -> plop_store::Result<T> {
        let (tx, rx) = channel();
        if let Some(jobs) = &self.jobs {
            jobs.send(Job::History(Box::new(move |store| {
                tx.send(work(store)).ok();
            }))).map_err(|_| disconnected())?;
        } else {
            return Err(disconnected());
        }
        rx.recv().map_err(|_| disconnected())?
    }

    /// Queue a read without blocking the UI while a history row is being laid out.
    pub fn read_history<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> plop_store::Result<T> + Send + 'static,
    ) -> futures::channel::oneshot::Receiver<plop_store::Result<T>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        if let Some(jobs) = &self.jobs {
            jobs.send(Job::History(Box::new(move |store| {
                if !tx.is_canceled() {
                    tx.send(work(store)).ok();
                }
            }))).ok();
        }
        rx
    }

    /// Runs `work` after the jobs queued so far and before those queued later.
    pub fn run(&self, work: impl FnOnce() + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            jobs.send(Job::Run(Box::new(work))).ok();
        }
    }

    pub fn move_to(&self, target: &Path, replace: bool) -> Receiver<Result<(), StoreError>> {
        let (tx, rx) = channel();
        if let Some(jobs) = &self.jobs {
            jobs.send(Job::Move(target.to_path_buf(), replace, tx)).ok();
        }
        rx
    }

    /// Finishes every queued job and closes the store.
    pub fn close(mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

/// Says what went wrong in plain words, from the strings file.
pub fn problem_text(error: &StoreError) -> String {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    match error {
        StoreError::Missing(p) => tf("problem.missing", &[("name", &name(p))]),
        StoreError::NotAPackage(p) => tf("problem.not_a_package", &[("name", &name(p))]),
        StoreError::Corrupt(p) => tf("problem.damaged", &[("name", &name(p))]),
        StoreError::TooNew(p) => tf("problem.too_new", &[("name", &name(p))]),
        StoreError::Exists(p) => tf("problem.exists", &[("name", &name(p))]),
        other => tf("problem.disk", &[("detail", &other.to_string())]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_run_in_order_and_close_waits_for_them() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("A.plop");
        let writer = Writer::start(Store::create(&path).unwrap());
        let first = writer.save("one".into());
        let second = writer.save("two \u{e9}".into());
        writer.close();
        assert_eq!(first.recv().unwrap().unwrap(), 1);
        assert_eq!(second.recv().unwrap().unwrap(), 2);
        assert_eq!(Store::open(&path).unwrap().load_text().unwrap(), "two \u{e9}");
    }

    #[test]
    fn a_move_goes_between_saves() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("A.plop");
        let to = dir.path().join("B.plop");
        let writer = Writer::start(Store::create(&from).unwrap());
        writer.save("before".into());
        let moved = writer.move_to(&to, false);
        let after = writer.save("after".into());
        assert!(moved.recv().unwrap().is_ok());
        assert!(after.recv().unwrap().is_ok());
        writer.close();
        assert!(!from.exists());
        assert_eq!(Store::open(&to).unwrap().load_text().unwrap(), "after");
    }

    #[test]
    fn a_move_waits_for_work_queued_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("A.plop");
        let to = dir.path().join("B.plop");
        let writer = Writer::start(Store::create(&from).unwrap());
        let (let_go, release) = channel::<()>();
        let (seen, saw) = channel();
        let old = from.clone();
        writer.run(move || {
            release.recv().unwrap();
            seen.send(old.exists()).unwrap();
        });
        let moved = writer.move_to(&to, false);
        assert!(moved.try_recv().is_err());
        let_go.send(()).unwrap();
        assert!(saw.recv().unwrap());
        assert!(moved.recv().unwrap().is_ok());
        writer.close();
    }

    #[test]
    fn problems_read_as_plain_sentences() {
        let text = problem_text(&StoreError::Exists(PathBuf::from("/a/B.plop")));
        assert_eq!(text, "B.plop already exists");
        assert!(!problem_text(&StoreError::Missing(PathBuf::from("/a/B.plop"))).contains('{'));
    }

    #[test]
    fn a_blocked_move_reports_and_keeps_saving() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("A.plop");
        let other = dir.path().join("B.plop");
        Store::create(&other).unwrap();
        let writer = Writer::start(Store::create(&from).unwrap());
        assert!(matches!(writer.move_to(&other, false).recv().unwrap(), Err(StoreError::Exists(_))));
        assert!(writer.save("still here".into()).recv().unwrap().is_ok());
        writer.close();
        assert_eq!(Store::open(&from).unwrap().load_text().unwrap(), "still here");
    }
}
