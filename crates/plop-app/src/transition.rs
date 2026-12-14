//! The change between the resting droplet and the open text, as pure timing
//! and geometry. Times are milliseconds from any fixed starting point.

use crate::bubble_layout::Rect;

/// The full change takes this long.
pub const DURATION_MS: f64 = 230.0;
/// With Reduce Motion on, nothing moves and the picture only fades.
pub const REDUCED_MS: f64 = 110.0;
/// After the pointer leaves, the text stays open this long, so a pointer
/// heading for Copy, or wobbling at the edge, does not close it.
pub const GRACE_MS: f64 = 180.0;

/// A soft ease in and out. 0 gives 0 and 1 gives 1, and it is steady in between.
pub fn ease(u: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// 0 below `a`, 1 above `b`, a soft ramp between.
pub fn ramp(x: f32, a: f32, b: f32) -> f32 {
    ease((x - a) / (b - a))
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn lerp_rect(a: &Rect, b: &Rect, t: f32) -> Rect {
    Rect::new(lerp(a.x, b.x, t), lerp(a.y, b.y, t), lerp(a.w, b.w, t), lerp(a.h, b.h, t))
}

/// A rectangle grown by `m` on every side.
pub fn inflate(r: &Rect, m: f32) -> Rect {
    Rect::new(r.x - m, r.y - m, r.w + 2.0 * m, r.h + 2.0 * m)
}

/// Opening or closing, which can be turned around at any moment without a jump.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transition {
    from: f32,
    target: f32,
    started: f64,
    duration: f64,
}

impl Default for Transition {
    fn default() -> Self {
        Transition { from: 0.0, target: 0.0, started: 0.0, duration: DURATION_MS }
    }
}

impl Transition {
    /// How far along, 0 closed and 1 open, before easing.
    fn u(&self, now: f64) -> f32 {
        let distance = (self.target - self.from).abs() as f64;
        if distance == 0.0 {
            return self.target;
        }
        let t = ((now - self.started) / (self.duration * distance)).clamp(0.0, 1.0) as f32;
        self.from + (self.target - self.from) * t
    }

    /// How far along, 0 closed and 1 open, after easing.
    pub fn progress(&self, now: f64) -> f32 {
        ease(self.u(now))
    }

    pub fn is_open_target(&self) -> bool {
        self.target > 0.5
    }

    /// True while the picture is still changing.
    pub fn active(&self, now: f64) -> bool {
        self.u(now) != self.target
    }

    /// Heads for open or closed from wherever it is now.
    pub fn retarget(&mut self, now: f64, open: bool, reduce_motion: bool) {
        let target = if open { 1.0 } else { 0.0 };
        if self.target == target {
            return;
        }
        *self = Transition {
            from: self.u(now),
            target,
            started: now,
            duration: if reduce_motion { REDUCED_MS } else { DURATION_MS },
        };
    }
}

/// What to draw at a given progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// How much of the way the window has grown from droplet to card.
    pub shape: f32,
    /// Opacity of the droplet picture with its bent text.
    pub droplet: f32,
    /// Opacity of the flat page colored surface.
    pub surface: f32,
    /// Opacity of the plain text and buttons.
    pub text: f32,
}

pub fn look(p: f32, reduce_motion: bool) -> Look {
    if reduce_motion {
        Look { shape: if p > 0.0 { 1.0 } else { 0.0 }, droplet: 1.0 - p, surface: p, text: p }
    } else {
        Look { shape: p, droplet: 1.0 - ramp(p, 0.0, 0.55), surface: ramp(p, 0.1, 0.6), text: ramp(p, 0.45, 0.95) }
    }
}

/// Whether the pointer counts as being over a bubble.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HoverGate {
    over: bool,
    close_at: Option<f64>,
}

impl HoverGate {
    pub fn enter(&mut self) {
        self.over = true;
        self.close_at = None;
    }

    pub fn leave(&mut self, now: f64) {
        self.leave_after(now, GRACE_MS);
    }

    pub fn leave_after(&mut self, now: f64, grace: f64) {
        if self.over {
            self.over = false;
            self.close_at = Some(now + grace);
        }
    }

    /// Should the text be open.
    pub fn wants_open(&self, now: f64) -> bool {
        self.over || self.close_at.is_some_and(|t| now < t)
    }

    /// When to look again, if the pointer is away and the grace is running.
    pub fn recheck_at(&self) -> Option<f64> {
        self.close_at
    }

    pub fn is_over(&self) -> bool {
        self.over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ease_is_soft_and_runs_from_zero_to_one() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert_eq!(ease(0.5), 0.5);
        assert!(ease(0.1) < 0.1 && ease(0.9) > 0.9);
        let mut last = 0.0;
        for i in 0..=100 {
            let v = ease(i as f32 / 100.0);
            assert!(v >= last);
            last = v;
        }
    }

    #[test]
    fn opening_takes_the_set_time() {
        let mut t = Transition::default();
        t.retarget(1000.0, true, false);
        assert_eq!(t.progress(1000.0), 0.0);
        assert!(t.active(1100.0));
        assert!(t.progress(1115.0) > 0.4 && t.progress(1115.0) < 0.6);
        assert_eq!(t.progress(1000.0 + DURATION_MS), 1.0);
        assert!(!t.active(1000.0 + DURATION_MS + 1.0));
    }

    #[test]
    fn turning_around_halfway_continues_from_where_it_is() {
        let mut t = Transition::default();
        t.retarget(0.0, true, false);
        let before = t.progress(80.0);
        t.retarget(80.0, false, false);
        assert!((t.progress(80.0) - before).abs() < 1e-6, "jumped");
        assert!(t.progress(100.0) < before);
        // It needs less time to get back to closed than a full close.
        assert_eq!(t.progress(80.0 + DURATION_MS * 0.4), 0.0);
    }

    #[test]
    fn closing_is_exactly_opening_run_backwards() {
        let mut open = Transition::default();
        open.retarget(0.0, true, false);
        let mut close = Transition::default();
        close.retarget(0.0, true, false);
        close.retarget(DURATION_MS, false, false);
        for i in 0..=23 {
            let t = i as f64 * 10.0;
            let opening = open.progress(t);
            let closing = close.progress(DURATION_MS + t);
            assert!((opening + closing - 1.0).abs() < 1e-5 || (closing - (1.0 - opening)).abs() < 1e-5, "at {t}");
        }
    }

    #[test]
    fn turning_around_retraces_the_same_path() {
        let mut t = Transition::default();
        t.retarget(0.0, true, false);
        let turn = 140.0;
        let forward: Vec<f32> = (0..=14).map(|i| t.progress(turn - i as f64 * 10.0)).collect();
        t.retarget(turn, false, false);
        let back: Vec<f32> = (0..=14).map(|i| t.progress(turn + i as f64 * 10.0)).collect();
        for (f, b) in forward.iter().zip(&back) {
            assert!((f - b).abs() < 1e-5, "{f} vs {b}");
        }
    }

    #[test]
    fn asking_for_what_it_is_already_doing_changes_nothing() {
        let mut t = Transition::default();
        t.retarget(0.0, true, false);
        let copy = t;
        t.retarget(50.0, true, false);
        assert_eq!(t, copy);
    }

    #[test]
    fn reduced_motion_is_shorter() {
        let mut t = Transition::default();
        t.retarget(0.0, true, true);
        assert_eq!(t.progress(REDUCED_MS), 1.0);
    }

    #[test]
    fn the_droplet_fades_out_while_the_text_fades_in() {
        let start = look(0.0, false);
        assert_eq!((start.shape, start.droplet, start.surface, start.text), (0.0, 1.0, 0.0, 0.0));
        let end = look(1.0, false);
        assert_eq!((end.shape, end.droplet, end.surface, end.text), (1.0, 0.0, 1.0, 1.0));
        let mid = look(0.5, false);
        assert!(mid.droplet > 0.0 && mid.droplet < 1.0);
        assert!(mid.text < 0.5, "plain text should arrive after the shape has grown");
    }

    #[test]
    fn reduced_motion_does_not_move_the_shape_and_only_fades() {
        assert_eq!(look(0.0, true).shape, 0.0);
        for p in [0.01, 0.3, 0.7, 1.0] {
            let l = look(p, true);
            assert_eq!(l.shape, 1.0);
            assert!((l.droplet + l.text - 1.0).abs() < 1e-6);
        }
    }

    #[test]
    fn rectangles_blend_and_grow() {
        let a = Rect::new(0.0, 0.0, 40.0, 40.0);
        let b = Rect::new(-260.0, 10.0, 300.0, 200.0);
        assert_eq!(lerp_rect(&a, &b, 0.0), a);
        assert_eq!(lerp_rect(&a, &b, 1.0), b);
        assert_eq!(lerp_rect(&a, &b, 0.5), Rect::new(-130.0, 5.0, 170.0, 120.0));
        assert_eq!(inflate(&a, 16.0), Rect::new(-16.0, -16.0, 72.0, 72.0));
    }

    #[test]
    fn leaving_keeps_the_text_open_through_the_grace_period() {
        let mut g = HoverGate::default();
        assert!(!g.wants_open(0.0));
        g.enter();
        assert!(g.wants_open(10.0));
        g.leave(100.0);
        assert!(g.wants_open(100.0 + GRACE_MS - 1.0));
        assert!(!g.wants_open(100.0 + GRACE_MS));
        assert_eq!(g.recheck_at(), Some(100.0 + GRACE_MS));
    }

    #[test]
    fn a_fast_exit_reverses_before_opening_finishes_and_reentry_is_continuous() {
        let mut g = HoverGate::default();
        let mut t = Transition::default();
        g.enter();
        t.retarget(0.0, true, false);
        g.leave_after(40.0, 32.0);
        assert!(g.wants_open(71.0));
        assert!(!g.wants_open(72.0));
        let before = t.progress(72.0);
        t.retarget(72.0, false, false);
        assert_eq!(t.progress(72.0), before);
        let returning = t.progress(90.0);
        assert!(returning < before);
        g.enter();
        t.retarget(90.0, g.wants_open(90.0), false);
        assert_eq!(t.progress(90.0), returning);
        assert_eq!(t.progress(400.0), 1.0);
    }

    #[test]
    fn coming_back_within_the_grace_cancels_it() {
        let mut g = HoverGate::default();
        g.enter();
        g.leave(100.0);
        g.enter();
        assert!(g.wants_open(5000.0));
        assert_eq!(g.recheck_at(), None);
    }

    #[test]
    fn flicker_at_the_edge_does_not_close_it() {
        let mut g = HoverGate::default();
        g.enter();
        for i in 0..10 {
            let now = i as f64 * 30.0;
            g.leave(now);
            assert!(g.wants_open(now + 10.0));
            g.enter();
        }
        assert!(g.is_over());
    }
}
