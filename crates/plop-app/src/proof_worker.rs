//! The thread that runs the spelling and grammar engine, so checking never
//! blocks typing. It loads Harper once, keeps what it found for each
//! paragraph, and answers one job at a time. A job that has gone stale
//! (the text changed again) stops at the next paragraph.

use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;

use futures::channel::oneshot;

use crate::proofing::{self, Cache, Mark};

struct Job {
    revision: u64,
    text: String,
    pieces: Vec<Range<usize>>,
    reply: oneshot::Sender<Option<Vec<Mark>>>,
}

pub struct Worker {
    jobs: Sender<Job>,
    /// The revision of the text now. A job for another revision is stale.
    latest: Arc<AtomicU64>,
}

impl Worker {
    /// Starts the thread. It ends when the worker is dropped.
    pub fn start() -> Worker {
        let (jobs, inbox) = channel::<Job>();
        let latest = Arc::new(AtomicU64::new(0));
        let seen = latest.clone();
        std::thread::Builder::new()
            .name("plop-proofing".into())
            .spawn(move || {
                let mut checker = plop_check::Checker::new();
                let mut cache = Cache::default();
                while let Ok(job) = inbox.recv() {
                    let revision = job.revision;
                    let marks = proofing::run(
                        &job.text,
                        &job.pieces,
                        &mut cache,
                        |piece| checker.check(piece),
                        || seen.load(Ordering::Relaxed) == revision,
                    );
                    job.reply.send(marks).ok();
                }
            })
            .ok();
        Worker { jobs, latest }
    }

    /// Tells the worker which revision of the text is the newest, so work on
    /// an older one stops.
    pub fn set_latest(&self, revision: u64) {
        self.latest.store(revision, Ordering::Relaxed);
    }

    /// Asks for the problems in `text`, split into `pieces`. The answer is
    /// None when the job went stale or the thread is gone.
    pub fn check(&self, revision: u64, text: String, pieces: Vec<Range<usize>>) -> oneshot::Receiver<Option<Vec<Mark>>> {
        let (reply, answer) = oneshot::channel();
        self.set_latest(revision);
        self.jobs.send(Job { revision, text, pieces, reply }).ok();
        answer
    }
}

impl Drop for Worker {
    /// A job still running (the window closed, checking was switched off or
    /// another document opened) is stale for good, so it stops at its next
    /// paragraph and the thread ends instead of finishing the whole text.
    fn drop(&mut self) {
        self.latest.store(u64::MAX, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_dropped_worker_abandons_the_job_it_was_given() {
        let worker = Worker::start();
        let text = "teh cat. ".repeat(50);
        let pieces = (0..50).map(|i| i * 9..i * 9 + 9).collect();
        let mut answer = worker.check(1, text, pieces);
        drop(worker);
        let started = Instant::now();
        loop {
            match answer.try_recv() {
                Ok(Some(result)) => {
                    assert!(result.is_none(), "the job ran to the end for a window that is gone");
                    break;
                }
                // The sender went away with the thread: nothing was drawn either.
                Err(_) => break,
                Ok(None) => {
                    assert!(started.elapsed() < Duration::from_secs(60), "the worker never answered");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
    }
}
