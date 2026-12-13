//! Limits that keep indexing and importing out of the way of the rest of the
//! Mac. Heavy background work takes its numbers from here.

/// Threads one model session computes with, counting the thread that calls it:
/// a quarter of the cores, 1 to 4. That is 2 on an 11 core Mac.
pub fn model_threads() -> usize {
    threads_for(std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2))
}

fn threads_for(cores: usize) -> usize {
    (cores / 4).clamp(1, 4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thread_cap_leaves_most_cores_free() {
        assert_eq!([2, 8, 11, 12, 64].map(threads_for), [1, 2, 2, 3, 4]);
    }
}
