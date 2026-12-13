//! Limits that keep indexing and importing out of the way of the rest of the
//! Mac. Heavy background work takes its numbers from here.

/// Lowers the calling thread to macOS's utility class, for indexing, file
/// watching and the like: work the user started but is not waiting on. The
/// lower background class is not used, because macOS keeps it on the
/// efficiency cores and slows its disk access so much that a book would take
/// far longer, holding its database and memory all that time.
pub fn lower_thread_priority() {
    #[cfg(target_os = "macos")]
    // Only changes the calling thread. A failure leaves it as it was.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
}

/// Whether the calling thread was lowered. Always false off macOS.
pub fn thread_is_lowered() -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut class = libc::qos_class_t::QOS_CLASS_UNSPECIFIED;
        let mut relative = 0;
        // Reads the calling thread's class into the two locals.
        let failed = unsafe { libc::pthread_get_qos_class_np(libc::pthread_self(), &mut class, &mut relative) };
        failed == 0 && matches!(class, libc::qos_class_t::QOS_CLASS_UTILITY)
    }
    #[cfg(not(target_os = "macos"))]
    false
}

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

    #[cfg(target_os = "macos")]
    #[test]
    fn lowering_applies_to_the_calling_thread_only() {
        let lowered = std::thread::spawn(|| {
            lower_thread_priority();
            thread_is_lowered()
        });
        assert!(lowered.join().unwrap());
        assert!(!thread_is_lowered());
    }

    #[test]
    fn the_thread_cap_leaves_most_cores_free() {
        assert_eq!([2, 8, 11, 12, 64].map(threads_for), [1, 2, 2, 3, 4]);
    }
}
