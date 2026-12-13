//! Limits that keep indexing and importing out of the way of the rest of the
//! Mac. Heavy background work takes its numbers from here.

use std::ops::Range;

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

/// Most texts in one model run.
pub const MAX_BATCH_TEXTS: usize = 16;
/// Most token places in one model run: texts times the longest one, since the
/// others are padded to it. The model takes about 150 KB for each, so this is
/// about 350 MB, or 4 texts of the full 512 tokens.
pub const MAX_BATCH_TOKENS: usize = 2048;
/// A text is cut to this many characters per token the model reads, before it
/// is split into tokens. Far more than real text needs, so nothing changes
/// except for a huge paragraph, such as a file with no blank lines.
pub const MAX_CHARS_PER_TOKEN: usize = 32;

/// Splits texts, sorted shortest first and given by their token counts, into
/// model runs of at most `max_texts` and at most `max_tokens` places. A text
/// larger than that by itself runs alone.
pub fn batches(lengths: &[usize], max_texts: usize, max_tokens: usize) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &len) in lengths.iter().enumerate() {
        let count = i - start + 1;
        if count > 1 && (count > max_texts || count * len > max_tokens) {
            out.push(start..i);
            start = i;
        }
    }
    if start < lengths.len() {
        out.push(start..lengths.len());
    }
    out
}

/// The first `max_chars` characters of `text`.
pub fn cut(text: &str, max_chars: usize) -> &str {
    text.char_indices().nth(max_chars).map_or(text, |(at, _)| &text[..at])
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
    fn batches_keep_within_both_limits() {
        assert!(batches(&[], 16, 100).is_empty());
        assert_eq!(batches(&[10; 5], 2, 100), vec![0..2, 2..4, 4..5]);
        // Three of 40 would pad to 120 places.
        assert_eq!(batches(&[10, 20, 40, 40, 500, 600], 16, 100), vec![0..2, 2..4, 4..5, 5..6]);
        let lengths = vec![512; 16];
        assert!(batches(&lengths, MAX_BATCH_TEXTS, MAX_BATCH_TOKENS).iter().all(|r| r.len() == 4));
    }

    #[test]
    fn cutting_keeps_whole_characters() {
        assert_eq!(cut("h\u{e9}llo", 2), "h\u{e9}");
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(cut("", 0), "");
    }

    #[test]
    fn the_thread_cap_leaves_most_cores_free() {
        assert_eq!([2, 8, 11, 12, 64].map(threads_for), [1, 2, 2, 3, 4]);
    }
}
