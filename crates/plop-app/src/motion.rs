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
        Self { bodies, typing: false, reduce_motion: false }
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
        for b in &mut self.bodies {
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
}
