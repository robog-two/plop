//! The threads that extract sources, shared by every open document.
//!
//! There are a few of them, so only a few files are read at once, and each job
//! carries an estimate of the memory it needs, so several huge files are not
//! loaded at once. The threads never touch a database: a job sends what it
//! found back to the document it came from.
//!
//! Very long work, such as reading a scan, has one thread of its own, so it
//! never holds up the others. It is done a turn at a time, and several such
//! jobs take turns.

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
/// One turn of a long job. True when it wants another.
type Turns = Box<dyn FnMut() -> bool + Send>;

struct Job {
    id: JobId,
    cost: u64,
    passed: u32,
    work: Work,
}

struct Long {
    cost: u64,
    work: Turns,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Job>,
    /// Long jobs waiting for their turn.
    long: VecDeque<Long>,
    /// Memory of the long job whose turn it is.
    long_in_use: u64,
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
        let long = shared.clone();
        std::thread::Builder::new()
            .name("plop-scan".into())
            .spawn(move || {
                resources::lower_thread_priority();
                take_turns(long)
            })
            .expect("can't start the scan thread");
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

    /// Queues a long job that needs about `cost` bytes while it works. `turn`
    /// is called again and again, after the other long jobs have had theirs,
    /// until it says it is done. Only one turn runs at a time, on a thread of
    /// its own, so it takes no slot. It cannot be taken back: a cancelled one
    /// is expected to say it is done at its next turn.
    pub fn submit_turns(&self, cost: u64, turn: impl FnMut() -> bool + Send + 'static) {
        self.shared.lock().long.push_back(Long { cost, work: Box::new(turn) });
        self.shared.changed.notify_all();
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

/// The place in the queue of the job to start now, if any. `long` is the
/// memory a long job holds meanwhile. It is not waited for, since that could
/// take hours: a job too large to run beside it runs once no other one is.
fn next_job(queue: &mut VecDeque<Job>, in_use: u64, long: u64, budget: u64) -> Option<usize> {
    let fits = |cost: u64| in_use == 0 || in_use.saturating_add(long).saturating_add(cost) <= budget;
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
        let (in_use, long) = (state.in_use, state.long_in_use);
        if let Some(job) = next_job(&mut state.queue, in_use, long, shared.budget).and_then(|at| state.queue.remove(at)) {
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

fn take_turns(shared: Arc<Shared>) {
    let mut state = shared.lock();
    loop {
        let fits = |cost: u64| state.in_use == 0 || state.in_use.saturating_add(cost) <= shared.budget;
        if state.long.front().is_some_and(|j| fits(j.cost)) {
            let Some(mut job) = state.long.pop_front() else { continue };
            state.long_in_use = job.cost;
            drop(state);
            // A job that panics gets no more turns.
            let again = catch_unwind(AssertUnwindSafe(|| (job.work)())).unwrap_or(false);
            if !again {
                // Dropped before the lock is taken, since it may own anything.
                drop(job);
                state = shared.lock();
            } else {
                state = shared.lock();
                state.long.push_back(job);
            }
            state.long_in_use = 0;
            shared.changed.notify_all();
        } else if state.closed && state.long.is_empty() {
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
            assert_eq!(next_job(&mut queue, 50, 0, 100), Some(1));
        }
        assert_eq!(next_job(&mut queue, 50, 0, 100), None);
        assert_eq!(next_job(&mut queue, 0, 0, 100), Some(0));
    }

    #[test]
    fn long_jobs_take_turns_and_hold_up_nothing() {
        let pool = Pool::new(1, 100);
        let (tx, turns) = channel();
        let (go, wait) = channel::<()>();
        let mut left = 3;
        let first = tx.clone();
        pool.submit_turns(30, move || {
            first.send("a").unwrap();
            wait.recv_timeout(SOON).unwrap();
            left -= 1;
            left > 0
        });
        assert_eq!(turns.recv_timeout(SOON).unwrap(), "a");
        // Another job runs while the long one is in its turn.
        let (started_tx, started) = channel();
        let _other = held(&pool, 70, 1, &started_tx);
        assert_eq!(next(&started), 1);
        // The memory of both is counted.
        let waiting = held(&pool, 80, 2, &started_tx);
        let second = tx.clone();
        let mut again = true;
        pool.submit_turns(10, move || {
            second.send("b").unwrap();
            std::mem::replace(&mut again, false)
        });
        assert!(turns.recv_timeout(A_WHILE).is_err());
        drop(_other);
        assert_eq!(next(&started), 2);
        drop(waiting);
        for _ in 0..3 {
            go.send(()).unwrap();
        }
        let order: Vec<&str> = (0..4).map(|_| turns.recv_timeout(SOON).unwrap()).collect();
        assert_eq!(order, ["b", "a", "b", "a"]);
    }

    #[test]
    fn a_huge_job_does_not_wait_for_a_long_one_to_end() {
        let mut queue: VecDeque<Job> = VecDeque::from([Job { id: JobId(1), cost: 90, passed: 0, work: Box::new(|_| {}) }]);
        assert_eq!(next_job(&mut queue, 0, 30, 100), Some(0));
        assert_eq!(next_job(&mut queue, 5, 30, 100), None);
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
