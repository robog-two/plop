//! Which bubble is open. At most one is, and it is also the one in front.

use crate::transition::HoverGate;

/// What the hub knows about one bubble when it decides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Candidate {
    /// The bubble is on screen and can open. False when it is hidden,
    /// dismissed, cleared or has no text.
    pub present: bool,
    /// Another card is in front of this bubble at the pointer, so the pointer
    /// is on that card and not on this bubble.
    pub covered: bool,
}

/// Remembers the open bubble and the one in front.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OpenOne {
    open: Option<usize>,
    front: Option<usize>,
}

impl OpenOne {
    /// The bubble that is open now, if any.
    pub fn open(&self) -> Option<usize> {
        self.open
    }

    /// The bubble whose window should be in front: the open one, or the last
    /// open one until it has closed again.
    pub fn front(&self) -> Option<usize> {
        self.front
    }

    /// Lets go of the front once that bubble is a droplet again.
    pub fn settle(&mut self, is_droplet: impl Fn(usize) -> bool) {
        if self.open.is_none() && self.front.is_some_and(is_droplet) {
            self.front = None;
        }
    }

    /// Lets go of bubble `i` if it is the open one, for example when its text
    /// has scrolled away. It stays in front until it is a droplet again.
    pub fn release(&mut self, i: usize) {
        if self.open == Some(i) {
            self.open = None;
        }
    }

    /// Works out which bubble is open. A bubble the pointer is over, and that
    /// nothing covers, takes over from the open one at once, and the one it
    /// replaces loses its grace. Without such a bubble the open one stays
    /// while its own gate wants it, which includes the grace. Returns the
    /// previous open bubble when it was replaced.
    pub fn decide(&mut self, gates: &mut [HoverGate], bubbles: &[Candidate], now: f64) -> Option<usize> {
        let usable = |i: usize| bubbles.get(i).is_some_and(|b| b.present);
        let before = self.open.filter(|&i| usable(i));
        let challenger = (0..gates.len()).find(|&i| usable(i) && !bubbles[i].covered && gates[i].is_over() && Some(i) != before);
        let mut replaced = None;
        self.open = match (before, challenger) {
            (Some(old), Some(new)) => {
                // The old card closes now, with no grace.
                gates[old] = HoverGate::default();
                replaced = Some(old);
                Some(new)
            }
            (None, Some(new)) => Some(new),
            (Some(old), None) if gates[old].wants_open(now) => Some(old),
            _ => None,
        };
        for (i, g) in gates.iter_mut().enumerate() {
            if Some(i) != self.open && !usable(i) {
                *g = HoverGate::default();
            }
        }
        if let Some(open) = self.open {
            self.front = Some(open);
        }
        replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transition::GRACE_MS;

    fn all_present(n: usize) -> Vec<Candidate> {
        vec![Candidate { present: true, covered: false }; n]
    }

    fn over(n: usize, which: &[usize]) -> Vec<HoverGate> {
        let mut g = vec![HoverGate::default(); n];
        for &i in which {
            g[i].enter();
        }
        g
    }

    #[test]
    fn a_second_bubble_replaces_the_first_at_once() {
        let mut one = OpenOne::default();
        let mut gates = over(3, &[0]);
        let b = all_present(3);
        assert_eq!(one.decide(&mut gates, &b, 0.0), None);
        assert_eq!(one.open(), Some(0));
        gates[0].leave(100.0);
        gates[2].enter();
        // Still inside bubble 0's grace, and bubble 2 takes over anyway.
        assert_eq!(one.decide(&mut gates, &b, 110.0), Some(0));
        assert_eq!(one.open(), Some(2));
        assert_eq!(one.front(), Some(2));
        assert!(!gates[0].wants_open(110.0), "no grace for the one that was replaced");
    }

    #[test]
    fn a_covered_bubble_cannot_take_over() {
        let mut one = OpenOne::default();
        let mut gates = over(3, &[0]);
        let mut b = all_present(3);
        one.decide(&mut gates, &b, 0.0);
        gates[1].enter();
        b[1].covered = true;
        assert_eq!(one.decide(&mut gates, &b, 10.0), None);
        assert_eq!(one.open(), Some(0));
        // The card closes, the pointer is still on bubble 1, and it may open.
        gates[0].leave(20.0);
        b[1].covered = false;
        one.decide(&mut gates, &b, 20.0 + GRACE_MS + 1.0);
        assert_eq!(one.open(), Some(1));
    }

    #[test]
    fn a_lone_card_keeps_its_grace() {
        let mut one = OpenOne::default();
        let mut gates = over(2, &[0]);
        let b = all_present(2);
        one.decide(&mut gates, &b, 0.0);
        gates[0].leave(100.0);
        one.decide(&mut gates, &b, 100.0 + GRACE_MS - 1.0);
        assert_eq!(one.open(), Some(0));
        one.decide(&mut gates, &b, 100.0 + GRACE_MS + 1.0);
        assert_eq!(one.open(), None);
        // It stays in front while it closes, and lets go once it is a droplet.
        assert_eq!(one.front(), Some(0));
        one.settle(|_| false);
        assert_eq!(one.front(), Some(0));
        one.settle(|_| true);
        assert_eq!(one.front(), None);
    }

    #[test]
    fn the_open_bubble_being_dismissed_or_hidden_closes_it() {
        let mut one = OpenOne::default();
        let mut gates = over(2, &[1]);
        let mut b = all_present(2);
        one.decide(&mut gates, &b, 0.0);
        assert_eq!(one.open(), Some(1));
        b[1].present = false;
        one.decide(&mut gates, &b, 1.0);
        assert_eq!(one.open(), None);
        assert!(!gates[1].is_over());
        // It does not come back by itself when it is shown again.
        b[1].present = true;
        one.decide(&mut gates, &b, 2.0);
        assert_eq!(one.open(), None);
    }

    #[test]
    fn a_released_bubble_closes_but_stays_in_front() {
        let mut one = OpenOne::default();
        let mut gates = over(2, &[1]);
        let b = all_present(2);
        one.decide(&mut gates, &b, 0.0);
        one.release(0);
        assert_eq!(one.open(), Some(1));
        one.release(1);
        assert_eq!(one.open(), None);
        assert_eq!(one.front(), Some(1));
    }

    #[test]
    fn a_hidden_bubble_never_opens() {
        let mut one = OpenOne::default();
        let mut gates = over(2, &[0, 1]);
        let mut b = all_present(2);
        b[0].present = false;
        one.decide(&mut gates, &b, 0.0);
        assert_eq!(one.open(), Some(1));
        assert!(!gates[0].is_over());
    }
}
