//! Spring motion for the floating bubbles. Pure logic: no window, no clock.
//! Positions are screen points with y growing downward, like `bubble_layout`.
//!
//! Each bubble is stored as an offset from its resting place, so a change of
//! resting place moves the bubble rigidly and only the offset springs.

use std::time::Duration;

// ---- Tuning. Everything that changes the feel lives here. ----

/// Natural frequency of the spring in radians per second. Higher is snappier:
/// 20 returns home in about a third of a second, 12 feels lazy.
pub const OMEGA: f32 = 20.0;
/// Damping ratio. 1 never overshoots; lower wobbles more. 0.72 overshoots by
/// about 4 percent and is still when the second swing would start.
pub const DAMPING_RATIO: f32 = 0.72;
/// Per-bubble spread of stiffness, as a fraction (0.04 is plus or minus 4
/// percent), derived from the index. Higher makes bubbles drift out of step.
pub const STIFFNESS_SPREAD: f32 = 0.04;
/// Longest frame time that is simulated, in seconds. A longer pause counts as
/// this long; the spring has settled by then anyway.
pub const MAX_STEP: f32 = 5.0;
/// An offset or target gap smaller than this (points) counts as arrived.
pub const REST_DISTANCE: f32 = 0.02;
/// A speed smaller than this (points per second) counts as stopped.
pub const REST_SPEED: f32 = 0.2;
/// Half the collapsed bubble, in points: where the center is from the corner.
pub const BUBBLE_HALF: f32 = 20.0;

/// How far from a bubble's center the pointer starts to pull it, in points.
/// Larger makes bubbles notice the pointer from further away.
pub const MAGNET_RADIUS: f32 = 90.0;
/// The most a bubble leans toward the pointer, in points. Larger feels more
/// magnetic but starts to pull bubbles away from their paragraph.
pub const MAGNET_MAX_LEAN: f32 = 12.0;
/// Share of the lean that is vertical. Below 1 keeps a bubble level with its
/// paragraph while it still leans sideways.
pub const MAGNET_VERTICAL_SHARE: f32 = 0.6;
/// Within this distance of the center the pull fades out, so a bubble under
/// the pointer sits still instead of trembling. Points.
pub const MAGNET_DEAD_ZONE: f32 = 20.0;
/// A bubble never leans further than this share of its distance to the
/// pointer, so it cannot reach or pass the pointer and the pointer stays on
/// the bubble it was on.
pub const MAGNET_MAX_SHARE_OF_DISTANCE: f32 = 0.6;

/// Window drag: share of each move that the bubble stays behind. Higher
/// makes a longer, floatier trail.
pub const WINDOW_LAG_GAIN: f32 = 0.35;
/// Window drag: the furthest a bubble trails behind, in points.
pub const WINDOW_LAG_MAX: f32 = 28.0;
/// Scrolling: share of each scroll step that the bubble stays behind. Lower
/// than the window value, so a bubble stays tied to its paragraph.
pub const SCROLL_LAG_GAIN: f32 = 0.12;
/// Scrolling: the furthest a bubble trails behind, in points.
pub const SCROLL_LAG_MAX: f32 = 8.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    pub fn len(self) -> f32 {
        self.x.hypot(self.y)
    }
    pub fn scaled(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k)
    }
    pub fn plus(self, o: Vec2) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
    pub fn minus(self, o: Vec2) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
}

/// What a bubble is doing, as far as motion cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Collapsed and visible: springs and may lean.
    Idle,
    /// Expanded: held completely still.
    Open,
    /// Not shown: sits at its resting place.
    Hidden,
}

#[derive(Clone, Debug)]
struct Body {
    rest: Vec2,
    offset: Vec2,
    vel: Vec2,
    state: State,
    /// Stiffness scale from the index.
    stiffness: f32,
    /// The target offset used by the last step.
    target: Vec2,
    settled: bool,
}

/// The motion of all bubbles on one side or in one window.
#[derive(Clone, Debug)]
pub struct Motion {
    bodies: Vec<Body>,
    typing: bool,
    reduce_motion: bool,
    pointer: Option<Vec2>,
}

/// Which kind of movement shifted the resting places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    /// The document window moved. macOS moves child windows with it.
    Window,
    /// The text scrolled inside the window.
    Scroll,
}

/// How far a bubble centered at `center` leans toward `pointer`. Zero at and
/// beyond the radius (with a zero slope there), at most `MAGNET_MAX_LEAN`.
pub fn magnet_lean(center: Vec2, pointer: Vec2) -> Vec2 {
    let d = pointer.minus(center);
    let dist = d.len();
    if dist < 1e-3 || dist >= MAGNET_RADIUS {
        return Vec2::ZERO;
    }
    let fade = (1.0 - dist / MAGNET_RADIUS).powi(2);
    let t = (dist / MAGNET_DEAD_ZONE).min(1.0);
    let near = t * t * (3.0 - 2.0 * t);
    let mag = (MAGNET_MAX_LEAN * fade * near).min(dist * MAGNET_MAX_SHARE_OF_DISTANCE);
    let dir = d.scaled(1.0 / dist);
    Vec2::new(dir.x * mag, dir.y * mag * MAGNET_VERTICAL_SHARE)
}

/// Stiffness scale for bubble `index`: fixed by the index, never random.
pub fn stiffness_for(index: usize) -> f32 {
    let k = ((index * 7 + 3) % 9) as f32 / 4.0 - 1.0; // -1 ..= 1
    1.0 + k * STIFFNESS_SPREAD
}

/// Exact solution of an underdamped spring after `t` seconds. `e` is the
/// position relative to the target, `v` its speed. Stable for any `t`.
fn advance(e: f32, v: f32, omega: f32, zeta: f32, t: f32) -> (f32, f32) {
    let a = zeta * omega;
    let wd = omega * (1.0 - zeta * zeta).sqrt();
    let env = (-a * t).exp();
    let (s, c) = (wd * t).sin_cos();
    let b = (v + a * e) / wd;
    let e2 = env * (e * c + b * s);
    let v2 = -a * e2 + env * wd * (b * c - e * s);
    (e2, v2)
}

impl Motion {
    pub fn new(count: usize) -> Self {
        let bodies = (0..count)
            .map(|i| Body {
                rest: Vec2::ZERO,
                offset: Vec2::ZERO,
                vel: Vec2::ZERO,
                state: State::Idle,
                stiffness: stiffness_for(i),
                target: Vec2::ZERO,
                settled: false,
            })
            .collect();
        Self { bodies, typing: false, reduce_motion: false, pointer: None }
    }

    pub fn len(&self) -> usize {
        self.bodies.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }

    /// Sets the resting places (top left of each bubble). The bubbles move with
    /// them rigidly; only the offset keeps springing. Velocity is kept.
    pub fn set_rests(&mut self, rests: &[Vec2]) {
        for (b, r) in self.bodies.iter_mut().zip(rests) {
            if b.rest != *r {
                b.rest = *r;
                b.settled = false;
            }
        }
    }

    pub fn set_state(&mut self, index: usize, state: State) {
        if let Some(b) = self.bodies.get_mut(index) {
            if b.state != state {
                b.state = state;
                b.settled = false;
            }
        }
    }

    /// While typing, bubbles sit at their resting places.
    pub fn set_typing(&mut self, typing: bool) {
        if self.typing != typing {
            self.typing = typing;
            self.mark_all_unsettled();
        }
    }

    /// With Reduce Motion on, bubbles go straight to their resting places.
    pub fn set_reduce_motion(&mut self, on: bool) {
        if self.reduce_motion != on {
            self.reduce_motion = on;
            self.mark_all_unsettled();
        }
    }

    fn mark_all_unsettled(&mut self) {
        for b in &mut self.bodies {
            b.settled = false;
        }
    }

    /// The pointer in screen points (y down), or None when it is away. Read it
    /// from `NSEvent.mouseLocation`. Wakes the bubbles only if a lean changed.
    pub fn set_pointer(&mut self, pointer: Option<Vec2>) {
        self.pointer = pointer;
        for i in 0..self.bodies.len() {
            let want = self.lean_for(i);
            let b = &mut self.bodies[i];
            if want.minus(b.target).len() > REST_DISTANCE {
                b.settled = false;
            }
        }
    }

    fn lean_for(&self, i: usize) -> Vec2 {
        let b = &self.bodies[i];
        match self.pointer {
            Some(p) if b.state == State::Idle && !self.typing && !self.reduce_motion => {
                magnet_lean(b.rest.plus(Vec2::new(BUBBLE_HALF, BUBBLE_HALF)), p)
            }
            _ => Vec2::ZERO,
        }
    }

    /// The resting places moved by `delta` on screen (the caller also passes
    /// the new places to `set_rests`). The bubbles keep their screen position
    /// in part and trail behind. For `Window`, macOS has already moved the
    /// child windows by `delta`, so call this once per move event and place the
    /// bubbles from `position()` afterward; nothing else may add the move.
    pub fn shifted(&mut self, kind: Shift, delta: Vec2) {
        if self.reduce_motion {
            return;
        }
        let (gain, cap) = match kind {
            Shift::Window => (WINDOW_LAG_GAIN, WINDOW_LAG_MAX),
            Shift::Scroll => (SCROLL_LAG_GAIN, SCROLL_LAG_MAX),
        };
        for b in &mut self.bodies {
            if b.state != State::Idle {
                continue;
            }
            let old = b.offset.len();
            let mut new = b.offset.minus(delta.scaled(gain));
            let limit = cap.max(old);
            if new.len() > limit {
                new = new.scaled(limit / new.len());
            }
            b.offset = new;
            b.settled = false;
        }
    }

    /// Top left of bubble `index` right now.
    pub fn position(&self, index: usize) -> Vec2 {
        let b = &self.bodies[index];
        b.rest.plus(b.offset)
    }

    pub fn offset(&self, index: usize) -> Vec2 {
        self.bodies[index].offset
    }

    pub fn velocity(&self, index: usize) -> Vec2 {
        self.bodies[index].vel
    }

    /// True when a frame loop has nothing to do and may stop.
    pub fn is_at_rest(&self) -> bool {
        self.bodies.iter().all(|b| b.settled)
    }

    /// Advances by `dt`. Any `dt` is fine, including a long pause.
    pub fn step(&mut self, dt: Duration) {
        let t = dt.as_secs_f32().clamp(0.0, MAX_STEP);
        let still = self.typing || self.reduce_motion;
        let lean: Vec<Vec2> = (0..self.bodies.len()).map(|i| self.lean_for(i)).collect();
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if b.state == State::Open {
                b.vel = Vec2::ZERO;
                b.settled = true;
                continue;
            }
            if still || b.state == State::Hidden {
                b.offset = Vec2::ZERO;
                b.vel = Vec2::ZERO;
                b.target = Vec2::ZERO;
                b.settled = true;
                continue;
            }
            b.target = lean[i];
            let omega = OMEGA * b.stiffness.sqrt();
            let (ex, vx) = advance(b.offset.x - b.target.x, b.vel.x, omega, DAMPING_RATIO, t);
            let (ey, vy) = advance(b.offset.y - b.target.y, b.vel.y, omega, DAMPING_RATIO, t);
            b.offset = b.target.plus(Vec2::new(ex, ey));
            b.vel = Vec2::new(vx, vy);
            if ex.hypot(ey) < REST_DISTANCE && b.vel.len() < REST_SPEED {
                b.offset = b.target;
                b.vel = Vec2::ZERO;
                b.settled = true;
            } else {
                b.settled = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn kicked(offset: Vec2) -> Motion {
        let mut m = Motion::new(1);
        m.set_rests(&[Vec2::new(100.0, 100.0)]);
        m.step(ms(0));
        m.bodies[0].offset = offset;
        m.bodies[0].settled = false;
        m
    }

    #[test]
    fn settles_on_target_and_reports_rest() {
        let mut m = kicked(Vec2::new(-20.0, 15.0));
        assert!(!m.is_at_rest());
        for _ in 0..120 {
            m.step(ms(16));
        }
        assert!(m.is_at_rest());
        assert_eq!(m.position(0), Vec2::new(100.0, 100.0));
        assert_eq!(m.velocity(0), Vec2::ZERO);
    }

    #[test]
    fn overshoot_is_small_and_bounded() {
        let mut m = kicked(Vec2::new(-20.0, 0.0));
        let mut worst = 0.0f32;
        for _ in 0..300 {
            m.step(ms(8));
            worst = worst.max(m.offset(0).x);
        }
        // Past the target by at most about 5 percent of the start distance.
        assert!(worst > 0.0 && worst < 1.2, "overshoot {worst}");
    }

    #[test]
    fn same_result_at_30_60_and_120_fps() {
        let end = |fps: u64| {
            let mut m = kicked(Vec2::new(-18.0, 9.0));
            for _ in 0..(fps / 10) {
                m.step(Duration::from_secs_f64(1.0 / fps as f64));
            }
            m.offset(0)
        };
        let (a, b, c) = (end(30), end(60), end(120));
        assert!(a.minus(b).len() < 0.01 && b.minus(c).len() < 0.01, "{a:?} {b:?} {c:?}");
    }

    #[test]
    fn stable_after_a_two_second_gap() {
        let mut m = kicked(Vec2::new(-30.0, 30.0));
        m.step(Duration::from_secs(2));
        assert!(m.offset(0).len() < 0.5);
        let mut m = kicked(Vec2::new(-30.0, 30.0));
        m.step(Duration::from_secs(3600));
        assert!(m.is_at_rest() && m.offset(0) == Vec2::ZERO);
    }

    #[test]
    fn interrupted_motion_keeps_its_velocity() {
        let mut m = kicked(Vec2::new(-20.0, 0.0));
        m.step(ms(50));
        let (v, p) = (m.velocity(0), m.position(0));
        m.set_rests(&[Vec2::new(130.0, 100.0)]);
        m.set_state(0, State::Idle);
        m.step(ms(0));
        assert_eq!(m.velocity(0), v);
        // The bubble moved rigidly with its resting place.
        assert!((m.position(0).x - (p.x + 30.0)).abs() < 1e-4);
    }

    #[test]
    fn reduce_motion_goes_straight_to_rest() {
        let mut m = kicked(Vec2::new(-20.0, 5.0));
        m.set_reduce_motion(true);
        m.step(ms(16));
        assert_eq!(m.position(0), Vec2::new(100.0, 100.0));
        assert!(m.is_at_rest());
    }

    #[test]
    fn open_is_held_still_and_hidden_snaps_home() {
        let mut m = kicked(Vec2::new(-20.0, 5.0));
        m.set_state(0, State::Open);
        m.step(ms(500));
        assert_eq!(m.offset(0), Vec2::new(-20.0, 5.0));
        assert!(m.is_at_rest());
        m.set_state(0, State::Hidden);
        m.step(ms(16));
        assert_eq!(m.offset(0), Vec2::ZERO);
    }

    #[test]
    fn typing_returns_bubbles_to_rest() {
        let mut m = kicked(Vec2::new(-20.0, 5.0));
        m.set_typing(true);
        m.step(ms(16));
        assert_eq!(m.offset(0), Vec2::ZERO);
    }

    #[test]
    fn stiffness_differs_by_index_and_stays_close() {
        assert_eq!(stiffness_for(3), stiffness_for(3));
        let all: Vec<f32> = (0..8).map(stiffness_for).collect();
        assert!(all.windows(2).all(|w| w[0] != w[1]));
        assert!(all.iter().all(|k| (k - 1.0).abs() <= STIFFNESS_SPREAD + 1e-6));
    }

    fn at(x: f32, y: f32) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn magnet_is_continuous_at_the_edge_and_capped() {
        let c = at(0.0, 0.0);
        assert_eq!(magnet_lean(c, at(MAGNET_RADIUS, 0.0)), Vec2::ZERO);
        assert_eq!(magnet_lean(c, at(MAGNET_RADIUS + 50.0, 0.0)), Vec2::ZERO);
        assert!(magnet_lean(c, at(MAGNET_RADIUS - 0.01, 0.0)).len() < 0.001);
        let mut last = 0.0;
        for i in 0..=2000 {
            let d = i as f32 * 0.05;
            let l = magnet_lean(c, at(d, 0.0)).len();
            assert!(l <= MAGNET_MAX_LEAN + 1e-4 && l <= d * MAGNET_MAX_SHARE_OF_DISTANCE + 1e-4);
            assert!((l - last).abs() < 0.2, "jump at {d}");
            last = l;
        }
    }

    #[test]
    fn magnet_points_at_the_pointer_and_never_passes_it() {
        let c = at(50.0, 50.0);
        for p in [at(80.0, 50.0), at(50.0, 90.0), at(20.0, 20.0), at(52.0, 51.0)] {
            let l = magnet_lean(c, p);
            let to = p.minus(c);
            assert!(l.x * to.x + l.y * to.y >= 0.0);
            assert!(l.len() < to.len());
        }
    }

    #[test]
    fn bubble_leans_then_returns_when_pointer_leaves() {
        let mut m = Motion::new(1);
        m.set_rests(&[at(100.0, 100.0)]);
        m.set_pointer(Some(at(150.0, 120.0)));
        for _ in 0..120 {
            m.step(ms(16));
        }
        assert!(m.is_at_rest());
        assert!(m.offset(0).x > 1.0);
        m.set_pointer(None);
        assert!(!m.is_at_rest());
        for _ in 0..120 {
            m.step(ms(16));
        }
        assert!(m.is_at_rest() && m.offset(0) == Vec2::ZERO);
    }

    #[test]
    fn no_pull_while_open_hidden_or_typing() {
        for how in 0..3 {
            let mut m = Motion::new(1);
            m.set_rests(&[at(100.0, 100.0)]);
            match how {
                0 => m.set_state(0, State::Open),
                1 => m.set_state(0, State::Hidden),
                _ => m.set_typing(true),
            }
            m.set_pointer(Some(at(150.0, 120.0)));
            for _ in 0..60 {
                m.step(ms(16));
            }
            assert_eq!(m.offset(0), Vec2::ZERO, "case {how}");
        }
    }

    #[test]
    fn pointer_that_does_not_change_the_lean_keeps_the_loop_stopped() {
        let mut m = Motion::new(1);
        m.set_rests(&[at(100.0, 100.0)]);
        m.set_pointer(Some(at(400.0, 400.0)));
        m.step(ms(16));
        assert!(m.is_at_rest());
        m.set_pointer(Some(at(401.0, 400.0)));
        assert!(m.is_at_rest());
    }

    #[test]
    fn window_move_trails_then_returns_without_a_double_move() {
        let mut m = Motion::new(1);
        m.set_rests(&[at(100.0, 100.0)]);
        m.step(ms(16));
        // The window moved 50 right: new rest, and macOS moved the bubble too.
        m.set_rests(&[at(150.0, 100.0)]);
        m.shifted(Shift::Window, at(50.0, 0.0));
        let shown = m.position(0).x;
        assert!((shown - (150.0 - 50.0 * WINDOW_LAG_GAIN)).abs() < 1e-4);
        assert!(shown < 150.0 && shown > 100.0);
        for _ in 0..120 {
            m.step(ms(16));
        }
        assert_eq!(m.position(0), at(150.0, 100.0));
    }

    #[test]
    fn scroll_is_tighter_than_window_and_trail_is_capped() {
        let trail = |kind, d| {
            let mut m = Motion::new(1);
            m.set_rests(&[at(0.0, 0.0)]);
            m.step(ms(16));
            m.shifted(kind, at(0.0, d));
            m.offset(0).len()
        };
        assert!(trail(Shift::Scroll, 30.0) < trail(Shift::Window, 30.0));
        assert!((trail(Shift::Window, 10000.0) - WINDOW_LAG_MAX).abs() < 1e-3);
        assert!((trail(Shift::Scroll, 10000.0) - SCROLL_LAG_MAX).abs() < 1e-3);
    }

    #[test]
    fn shifts_do_nothing_with_reduce_motion_or_an_open_bubble() {
        let mut m = Motion::new(2);
        m.set_rests(&[at(0.0, 0.0), at(0.0, 80.0)]);
        m.set_state(1, State::Open);
        m.shifted(Shift::Window, at(40.0, 0.0));
        assert_eq!(m.offset(1), Vec2::ZERO);
        m.set_reduce_motion(true);
        m.step(ms(16));
        m.shifted(Shift::Window, at(40.0, 0.0));
        assert_eq!(m.offset(0), Vec2::ZERO);
    }
}
