//! Bubbles hide on the first keystroke and come back one second after the last.

use std::time::Duration;

pub const RETURN_DELAY: Duration = Duration::from_secs(1);

/// Remembers when the last key was pressed. Times are measured from any fixed
/// start, so tests can pass plain durations.
#[derive(Debug, Default)]
pub struct TypingGate {
    last_key: Option<Duration>,
}

impl TypingGate {
    pub fn key_pressed(&mut self, now: Duration) {
        self.last_key = Some(now);
    }

    /// True while bubbles should stay hidden.
    pub fn hidden(&self, now: Duration) -> bool {
        self.last_key.is_some_and(|last| now.saturating_sub(last) < RETURN_DELAY)
    }

    /// When the bubbles should come back, if a key was pressed.
    pub fn returns_at(&self) -> Option<Duration> {
        self.last_key.map(|last| last + RETURN_DELAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn bubbles_show_before_any_key() {
        assert!(!TypingGate::default().hidden(ms(0)));
    }

    #[test]
    fn the_first_key_hides_them_at_once() {
        let mut gate = TypingGate::default();
        gate.key_pressed(ms(5000));
        assert!(gate.hidden(ms(5000)));
    }

    #[test]
    fn they_return_one_second_after_the_last_key() {
        let mut gate = TypingGate::default();
        gate.key_pressed(ms(5000));
        assert!(gate.hidden(ms(5999)));
        assert!(!gate.hidden(ms(6000)));
    }

    #[test]
    fn each_key_restarts_the_wait() {
        let mut gate = TypingGate::default();
        gate.key_pressed(ms(0));
        gate.key_pressed(ms(800));
        assert!(gate.hidden(ms(1500)));
        assert!(!gate.hidden(ms(1800)));
        assert_eq!(gate.returns_at(), Some(ms(1800)));
    }
}
