//! The threads that extract sources, shared by every open document.
//!
//! There are a few of them, so only a few files are read at once, and each job
//! carries an estimate of the memory it needs, so several huge files are not
//! loaded at once. The threads never touch a database: a job sends what it
//! found back to the document it came from.

use crate::resources;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

/// How often a job that does not fit the memory budget can be passed over by
/// smaller ones behind it. After that nothing else starts until it has.
const MAX_PASSES: u32 = 4;

/// Names one job, so it can be taken back before it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobId(u64);

type Work = Box<dyn FnOnce(Permit) + Send>;

struct Job {
    id: JobId,
    cost: u64,
    passed: u32,
    work: Work,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    in_use: u64,
    next_id: u64,
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    budget: u64,
}

impl Shared {
    // Nothing panics while holding the lock, so a poisoned one is still sound.
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A job's share of the memory budget, given back when dropped. A job passes
/// it on with its result, so the memory counts until the result is stored.
pub struct Permit {
    shared: Arc<Shared>,
    cost: u64,
}

impl Drop for Permit {
    fn drop(&mut self) {
        self.shared.lock().in_use -= self.cost;
        self.shared.changed.notify_all();
    }
}

pub struct Pool {
    shared: Arc<Shared>,
    slots: usize,
}

impl Pool {
    /// A pool that runs `slots` jobs at once, within `budget` bytes.
    pub fn new(slots: usize, budget: u64) -> Pool {
        let shared = Arc::new(Shared { state: Mutex::new(State::default()), changed: Condvar::new(), budget });
        for _ in 0..slots {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("plop-extract".into())
                .spawn(move || {
                    resources::lower_thread_priority();
                    work(shared)
                })
                .expect("can't start an extraction thread");
        }
        Pool { shared, slots }
    }

    /// The one pool that all documents use.
    pub fn shared() -> Arc<Pool> {
        static SHARED: OnceLock<Arc<Pool>> = OnceLock::new();
        SHARED.get_or_init(|| Arc::new(Pool::new(resources::extraction_slots(), resources::MEMORY_BUDGET))).clone()
    }

    pub fn slots(&self) -> usize {
        self.slots
    }

    /// Queues a job that needs about `cost` bytes. Jobs start oldest first,
    /// except that smaller ones may go ahead of one that does not fit yet. A
    /// job larger than the whole budget runs when no other memory is in use.
    pub fn submit(&self, cost: u64, work: impl FnOnce(Permit) + Send + 'static) -> JobId {
        let mut state = self.shared.lock();
        state.next_id += 1;
        let id = JobId(state.next_id);
        state.queue.push_back(Job { id, cost, passed: 0, work: Box::new(work) });
        drop(state);
        self.shared.changed.notify_all();
        id
    }

    /// Takes a job back. False when it has already started.
    pub fn withdraw(&self, id: JobId) -> bool {
        let mut state = self.shared.lock();
        let Some(at) = state.queue.iter().position(|j| j.id == id) else { return false };
        // Dropped after the lock, since it may own anything.
        let job = state.queue.remove(at);
        drop(state);
        self.shared.changed.notify_all();
        drop(job);
        true
    }
}

impl Drop for Pool {
    /// The threads finish the queue and end.
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_all();
    }
}

/// The place in the queue of the job to start now, if any.
fn next_job(queue: &mut VecDeque<Job>, in_use: u64, budget: u64) -> Option<usize> {
    let fits = |cost: u64| in_use == 0 || in_use.saturating_add(cost) <= budget;
    let first = queue.front()?;
    if fits(first.cost) {
        return Some(0);
    }
    if first.passed >= MAX_PASSES {
        return None;
    }
    let at = queue.iter().position(|j| fits(j.cost))?;
    queue[0].passed += 1;
    Some(at)
}

fn work(shared: Arc<Shared>) {
    let mut state = shared.lock();
    loop {
        let in_use = state.in_use;
        if let Some(job) = next_job(&mut state.queue, in_use, shared.budget).and_then(|at| state.queue.remove(at)) {
            state.in_use += job.cost;
            drop(state);
            let permit = Permit { shared: shared.clone(), cost: job.cost };
            // A panicking job must not take the slot with it.
            let _ = catch_unwind(AssertUnwindSafe(|| (job.work)(permit)));
            state = shared.lock();
        } else if state.closed && state.queue.is_empty() {
            return;
        } else {
            state = shared.changed.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;

    const SOON: Duration = Duration::from_secs(5);
    const A_WHILE: Duration = Duration::from_millis(200);

    /// Submits a job that reports when it starts and ends when told to.
    fn held(pool: &Pool, cost: u64, name: u32, started: &Sender<u32>) -> Sender<()> {
        let (release, wait) = channel::<()>();
        let started = started.clone();
        pool.submit(cost, move |_permit| {
            started.send(name).unwrap();
            let _ = wait.recv();
        });
        release
    }

    fn next(started: &Receiver<u32>) -> u32 {
        started.recv_timeout(SOON).unwrap()
    }

    #[test]
    fn no_more_jobs_run_at_once_than_there_are_slots() {
        let pool = Pool::new(2, 100);
        let (tx, started) = channel();
        let a = held(&pool, 1, 1, &tx);
        let _b = held(&pool, 1, 2, &tx);
        let _c = held(&pool, 1, 3, &tx);
        let mut first = [next(&started), next(&started)];
        first.sort();
        assert_eq!(first, [1, 2]);
        assert!(started.recv_timeout(A_WHILE).is_err());
        drop(a);
        assert_eq!(next(&started), 3);
    }

    #[test]
    fn a_job_over_the_whole_budget_runs_alone() {
        let pool = Pool::new(2, 100);
        let (tx, started) = channel();
        let small = held(&pool, 10, 1, &tx);
        assert_eq!(next(&started), 1);
        let huge = held(&pool, 500, 2, &tx);
        assert!(started.recv_timeout(A_WHILE).is_err());
        drop(small);
        assert_eq!(next(&started), 2);
        let _other = held(&pool, 1, 3, &tx);
        assert!(started.recv_timeout(A_WHILE).is_err());
        drop(huge);
        assert_eq!(next(&started), 3);
    }

    #[test]
    fn memory_is_held_until_the_permit_is_dropped() {
        let pool = Pool::new(2, 100);
        let (keep, kept) = channel();
        pool.submit(80, move |permit| keep.send(permit).unwrap());
        let permit = kept.recv_timeout(SOON).unwrap();
        let (tx, started) = channel();
        let _next = held(&pool, 80, 1, &tx);
        assert!(started.recv_timeout(A_WHILE).is_err());
        drop(permit);
        assert_eq!(next(&started), 1);
    }

    #[test]
    fn a_big_job_is_only_passed_over_a_few_times() {
        let mut queue: VecDeque<Job> = [80, 10, 10]
            .iter()
            .map(|&cost| Job { id: JobId(cost), cost, passed: 0, work: Box::new(|_| {}) })
            .collect();
        for _ in 0..MAX_PASSES {
            assert_eq!(next_job(&mut queue, 50, 100), Some(1));
        }
        assert_eq!(next_job(&mut queue, 50, 100), None);
        assert_eq!(next_job(&mut queue, 0, 100), Some(0));
    }

    #[test]
    fn a_waiting_job_can_be_taken_back_and_a_panic_keeps_the_slot() {
        let pool = Pool::new(1, 100);
        let (tx, started) = channel();
        let first = held(&pool, 1, 1, &tx);
        assert_eq!(next(&started), 1);
        let taken = tx.clone();
        let id = pool.submit(1, move |_| taken.send(2).unwrap());
        assert!(pool.withdraw(id));
        assert!(!pool.withdraw(id));
        pool.submit(1, |_| panic!("a job failed"));
        let _last = held(&pool, 1, 3, &tx);
        drop(first);
        assert_eq!(next(&started), 3);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_threads_are_lowered() {
        let pool = Pool::new(1, 100);
        let (tx, rx) = channel();
        pool.submit(1, move |_| tx.send(resources::thread_is_lowered()).unwrap());
        assert!(rx.recv_timeout(SOON).unwrap());
    }
}
