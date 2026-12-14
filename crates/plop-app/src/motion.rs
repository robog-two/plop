//! Spring motion for the floating bubbles. Pure logic: no window, no clock.
//! Positions are screen points with y growing downward, like `bubble_layout`.
//!
//! Each bubble is stored as an offset from its resting place, so a change of
//! resting place moves the bubble rigidly and only the offset springs.

use crate::bubble_layout::Rect;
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

/// Diameter of a collapsed bubble, in points.
pub const BUBBLE_SIZE: f32 = BUBBLE_HALF * 2.0;
/// Least space kept between two leaning bubbles, in points. Larger keeps
/// neighbours visibly apart; resting bubbles are never pushed by it unless
/// they already overlap.
pub const MIN_GAP: f32 = 1.0;

// ---- Shrinking at the edges of the document. ----

/// Scroll distance (points of the text still in view) over which a bubble goes
/// from full size to nothing. Larger gives a longer, gentler shrink; shorter
/// paragraphs use their own height.
pub const SHRINK_DEPTH: f32 = 72.0;
/// Steepness of the exponential shrink. Higher stays big longer and then drops
/// faster at the end. The curve starts flat, so it begins smoothly.
pub const SHRINK_STEEPNESS: f32 = 3.0;
/// A bubble must shrink below this before its next arrival may pop. Stops a
/// pop on every wiggle at the edge. 0 to 1.
pub const POP_REARM_BELOW: f32 = 0.25;
/// How far past full size the pop swells, as a fraction (0.065 is 6.5 percent).
pub const POP_OVERSHOOT: f32 = 0.065;
/// Pop frequency in radians per second. Higher is a snappier pop.
pub const POP_OMEGA: f32 = 30.0;
/// Pop damping ratio. Lower rings longer.
pub const POP_DAMPING: f32 = 0.45;
/// Seconds after which the pop has died away and counts as finished.
pub const POP_DURATION: f32 = 0.5;
/// Under this scale a bubble gets no magnetism and does not react to hover.
pub const INTERACTIVE_MIN_SCALE: f32 = 0.5;
/// An open bubble is asked to close when its scale falls under this.
pub const CLOSE_BELOW_SCALE: f32 = 0.5;

/// Share of the text's height that is in view, mapped through the exponential
/// curve: exactly 1 when comfortably in view, exactly 0 when out of view.
/// Pure function of position, so it is reversible and survives fast jumps.
/// All numbers are on one axis, y growing downward.
pub fn shrink_scale(text_top: f32, text_bottom: f32, view_top: f32, view_bottom: f32) -> f32 {
    let h = (text_bottom - text_top).max(1.0);
    let view_h = (view_bottom - view_top).max(1.0);
    let overlap = (text_top + h).min(view_bottom) - text_top.max(view_top);
    if overlap <= 0.0 {
        return 0.0;
    }
    // A tall paragraph that fills the window counts as in view.
    let need = h.min(SHRINK_DEPTH).min(view_h);
    let p = (overlap / need).clamp(0.0, 1.0);
    if p >= 1.0 {
        return 1.0;
    }
    let q = 1.0 - p;
    let f = ((SHRINK_STEEPNESS * q * q).exp() - 1.0) / (SHRINK_STEEPNESS.exp() - 1.0);
    (1.0 - f).clamp(0.0, 1.0)
}

/// Extra size (fraction of full) `t` seconds after a pop starts: swells by
/// `POP_OVERSHOOT`, dips slightly, settles. Zero from `POP_DURATION` on.
pub fn pop_extra(t: f32) -> f32 {
    if !(0.0..POP_DURATION).contains(&t) {
        return 0.0;
    }
    let a = POP_DAMPING * POP_OMEGA;
    let wd = POP_OMEGA * (1.0 - POP_DAMPING * POP_DAMPING).sqrt();
    let tp = (wd / a).atan() / wd;
    let peak = (-a * tp).exp() * (wd * tp).sin();
    POP_OVERSHOOT * (-a * t).exp() * (wd * t).sin() / peak
}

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
    /// Scale from the scroll position alone, 0 to 1.
    scroll_scale: f32,
    /// Seconds since the pop started, while it runs.
    pop_t: Option<f32>,
    /// True after the bubble was small, so the next arrival may pop.
    armed: bool,
}

/// The motion of all bubbles on one side or in one window.
#[derive(Clone, Debug)]
pub struct Motion {
    bodies: Vec<Body>,
    typing: bool,
    reduce_motion: bool,
    pointer: Option<Vec2>,
    bounds: Option<Rect>,
    avoid: Vec<Rect>,
    view: Option<(f32, f32)>,
    spans: Vec<Option<(f32, f32)>>,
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
                scroll_scale: 1.0,
                pop_t: None,
                armed: false,
            })
            .collect();
        Self { bodies, typing: false, reduce_motion: false, pointer: None, bounds: None, avoid: Vec::new(), view: None, spans: vec![None; count] }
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
        self.constrain();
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

    /// The visible part of the document, as top and bottom on screen (y down).
    /// Call when the window resizes or moves.
    pub fn set_visible_area(&mut self, top: f32, bottom: f32) {
        self.view = Some((top, bottom));
        self.update_scales();
    }

    /// The top and bottom on screen of each bubble's attached text, or None
    /// where unknown (then full size). Call on every scroll, with the same
    /// numbers the layout uses. Fast jumps are fine.
    pub fn set_text_spans(&mut self, spans: &[Option<(f32, f32)>]) {
        for (i, slot) in self.spans.iter_mut().enumerate() {
            *slot = spans.get(i).copied().flatten();
        }
        self.update_scales();
    }

    fn update_scales(&mut self) {
        for i in 0..self.bodies.len() {
            let s = match (self.view, self.spans[i]) {
                (Some((vt, vb)), Some((tt, tb))) => shrink_scale(tt, tb, vt, vb),
                _ => 1.0,
            };
            let b = &mut self.bodies[i];
            b.scroll_scale = s;
            if s < POP_REARM_BELOW {
                b.armed = true;
            }
            if s >= 1.0 && b.armed {
                b.armed = false;
                if !self.reduce_motion {
                    b.pop_t = Some(0.0);
                }
            }
            b.settled = false;
        }
    }

    /// The size to draw bubble `index` at, 0 to about 1.07. An open bubble is
    /// full size. With Reduce Motion it is 1 when shown and 0 when hidden.
    pub fn scale(&self, index: usize) -> f32 {
        let b = &self.bodies[index];
        if b.state == State::Open {
            return 1.0;
        }
        if self.reduce_motion {
            return if b.scroll_scale > 0.0 { 1.0 } else { 0.0 };
        }
        b.scroll_scale * (1.0 + b.pop_t.map_or(0.0, pop_extra))
    }

    /// Opacity, 0 to 1: follows the scroll position, never pops.
    pub fn fade(&self, index: usize) -> f32 {
        self.bodies[index].scroll_scale
    }

    /// True at scale 0: not drawn and ignoring the pointer.
    pub fn is_gone(&self, index: usize) -> bool {
        self.bodies[index].scroll_scale <= 0.0 && self.bodies[index].state != State::Open
    }

    /// Whether the pointer may hover or open bubble `index`.
    pub fn accepts_pointer(&self, index: usize) -> bool {
        let b = &self.bodies[index];
        match b.state {
            State::Hidden => false,
            State::Idle => self.scale(index) >= INTERACTIVE_MIN_SCALE,
            // A closing card is pinned until it settles. Re-entry must still
            // reverse the animation, unless its paragraph has scrolled away.
            State::Open => b.scroll_scale >= CLOSE_BELOW_SCALE,
        }
    }

    /// Open bubbles whose text has scrolled away. Close them before drawing.
    pub fn should_close(&self) -> Vec<usize> {
        (0..self.bodies.len())
            .filter(|&i| self.bodies[i].state == State::Open && self.bodies[i].scroll_scale < CLOSE_BELOW_SCALE)
            .collect()
    }

    pub fn is_popping(&self, index: usize) -> bool {
        self.bodies[index].pop_t.is_some()
    }

    /// Where bubbles may go: a bounds rectangle they stay inside (the screen
    /// area) and rectangles they stay out of (the corner handle). These always
    /// win over the spring and the magnet.
    pub fn set_limits(&mut self, bounds: Option<Rect>, avoid: Vec<Rect>) {
        self.bounds = bounds;
        self.avoid = avoid;
        self.mark_all_unsettled();
        self.constrain();
    }

    fn rect_of(&self, i: usize) -> Rect {
        let p = self.position(i);
        Rect::new(p.x, p.y, BUBBLE_SIZE, BUBBLE_SIZE)
    }

    /// Moves bubble `i` to satisfy the limits. Returns the shift made.
    fn apply_limits(&self, i: usize) -> Vec2 {
        let start = self.position(i);
        let mut r = self.rect_of(i);
        for _ in 0..4 {
            for a in &self.avoid {
                if r.intersects(a) {
                    let options = [
                        (a.x - r.right(), 0.0),
                        (a.right() - r.x, 0.0),
                        (0.0, a.y - r.bottom()),
                        (0.0, a.bottom() - r.y),
                    ];
                    let best = options
                        .iter()
                        .filter(|(dx, dy)| match self.bounds {
                            Some(b) => b.contains_rect(&Rect::new(r.x + dx, r.y + dy, r.w, r.h)),
                            None => true,
                        })
                        .min_by(|a, b| (a.0.abs() + a.1.abs()).total_cmp(&(b.0.abs() + b.1.abs())))
                        .or_else(|| options.iter().min_by(|a, b| (a.0.abs() + a.1.abs()).total_cmp(&(b.0.abs() + b.1.abs()))))
                        .copied()
                        .unwrap_or((0.0, 0.0));
                    r.x += best.0;
                    r.y += best.1;
                }
            }
            if let Some(b) = self.bounds {
                r.x = r.x.min(b.right() - r.w).max(b.x);
                r.y = r.y.min(b.bottom() - r.h).max(b.y);
            }
        }
        Vec2::new(r.x, r.y).minus(start)
    }

    /// Applies the limits, and keeps leaning bubbles from overlapping.
    #[allow(clippy::needless_range_loop)]
    fn constrain(&mut self) {
        let n = self.bodies.len();
        let mut moved = vec![Vec2::ZERO; n];
        for pass in 0..6 {
            let mut changed = false;
            for i in 0..n {
                let d = self.apply_limits(i);
                if d != Vec2::ZERO {
                    self.bodies[i].offset = self.bodies[i].offset.plus(d);
                    moved[i] = moved[i].plus(d);
                    changed = true;
                }
            }
            for i in 0..n {
                for j in (i + 1)..n {
                    let (a, b) = (self.rect_of(i), self.rect_of(j));
                    let g = MIN_GAP / 2.0;
                    let (ia, ib) = (Rect::new(a.x - g, a.y - g, a.w + 2.0 * g, a.h + 2.0 * g), Rect::new(b.x - g, b.y - g, b.w + 2.0 * g, b.h + 2.0 * g));
                    if !ia.intersects(&ib) {
                        continue;
                    }
                    let px = (a.right().min(b.right()) - a.x.max(b.x)) + MIN_GAP;
                    let py = (a.bottom().min(b.bottom()) - a.y.max(b.y)) + MIN_GAP;
                    let push = if py <= px {
                        let s = if a.y + a.h / 2.0 <= b.y + b.h / 2.0 { -1.0 } else { 1.0 };
                        Vec2::new(0.0, s * py)
                    } else {
                        let s = if a.x + a.w / 2.0 <= b.x + b.w / 2.0 { -1.0 } else { 1.0 };
                        Vec2::new(s * px, 0.0)
                    };
                    // An open bubble does not move; the other one gives way.
                    let (wa, wb) = match (self.bodies[i].state, self.bodies[j].state) {
                        (State::Open, State::Open) => (0.0, 0.0),
                        (State::Open, _) => (0.0, 1.0),
                        (_, State::Open) => (1.0, 0.0),
                        _ => (0.5, 0.5),
                    };
                    self.bodies[i].offset = self.bodies[i].offset.plus(push.scaled(wa));
                    self.bodies[j].offset = self.bodies[j].offset.minus(push.scaled(wb));
                    moved[i] = moved[i].plus(push.scaled(wa));
                    moved[j] = moved[j].minus(push.scaled(wb));
                    changed = true;
                }
            }
            if !changed {
                break;
            }
            if pass == 5 {
                // Limits win: one last pass with no overlap push after it.
                for i in 0..n {
                    let d = self.apply_limits(i);
                    self.bodies[i].offset = self.bodies[i].offset.plus(d);
                    moved[i] = moved[i].plus(d);
                }
            }
        }
        for (b, m) in self.bodies.iter_mut().zip(moved) {
            // A wall or a neighbour takes the speed that pointed into it.
            if m.x != 0.0 && b.vel.x * m.x < 0.0 {
                b.vel.x = 0.0;
            }
            if m.y != 0.0 && b.vel.y * m.y < 0.0 {
                b.vel.y = 0.0;
            }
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
            Some(p) if b.state == State::Idle && b.scroll_scale >= INTERACTIVE_MIN_SCALE && !self.typing && !self.reduce_motion => {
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
        self.constrain();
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
        self.bodies.iter().all(|b| b.settled && b.pop_t.is_none())
    }

    /// Advances by `dt`. Any `dt` is fine, including a long pause.
    pub fn step(&mut self, dt: Duration) {
        let t = dt.as_secs_f32().clamp(0.0, MAX_STEP);
        let still = self.typing || self.reduce_motion;
        let lean: Vec<Vec2> = (0..self.bodies.len()).map(|i| self.lean_for(i)).collect();
        for (i, b) in self.bodies.iter_mut().enumerate() {
            if let Some(pt) = b.pop_t {
                let next = pt + t;
                b.pop_t = if next >= POP_DURATION || self.reduce_motion { None } else { Some(next) };
            }
            if b.state == State::Open {
                b.vel = Vec2::ZERO;
                b.settled = true;
                continue;
            }
            if still || b.state == State::Hidden || b.scroll_scale <= 0.0 {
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
        self.constrain();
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

    fn rect(m: &Motion, i: usize) -> Rect {
        let p = m.position(i);
        Rect::new(p.x, p.y, BUBBLE_SIZE, BUBBLE_SIZE)
    }

    #[test]
    fn limits_win_over_the_spring_and_the_magnet() {
        let bounds = Rect::new(0.0, 0.0, 300.0, 300.0);
        let handle = Rect::new(120.0, 100.0, 30.0, 30.0);
        let mut m = Motion::new(1);
        m.set_limits(Some(bounds), vec![handle]);
        m.set_rests(&[at(255.0, 100.0)]);
        // The pointer is to the right and below: leans into the screen edge.
        m.set_pointer(Some(at(330.0, 140.0)));
        for _ in 0..100 {
            m.step(ms(16));
            let r = rect(&m, 0);
            assert!(bounds.contains_rect(&r), "{r:?}");
        }
        // Kicked into the avoided rectangle, it is pushed out at once.
        m.set_rests(&[at(100.0, 100.0)]);
        m.shifted(Shift::Window, at(-60.0, 0.0));
        assert!(!rect(&m, 0).intersects(&handle));
        assert!(bounds.contains_rect(&rect(&m, 0)));
        for _ in 0..100 {
            m.step(ms(16));
            assert!(!rect(&m, 0).intersects(&handle));
        }
    }

    #[test]
    fn leaning_bubbles_do_not_overlap() {
        let mut m = Motion::new(3);
        // Spaced 8 points apart, as the layout does.
        m.set_rests(&[at(0.0, 0.0), at(0.0, 48.0), at(0.0, 96.0)]);
        m.set_pointer(Some(at(30.0, 68.0)));
        for _ in 0..200 {
            m.step(ms(16));
            for (i, j) in [(0, 1), (1, 2), (0, 2)] {
                assert!(!rect(&m, i).intersects(&rect(&m, j)), "{i} {j}");
            }
        }
        // A window drag that pushes them together also keeps them apart.
        m.shifted(Shift::Window, at(40.0, 0.0));
        for (i, j) in [(0, 1), (1, 2)] {
            assert!(!rect(&m, i).intersects(&rect(&m, j)));
        }
    }

    #[test]
    fn an_open_bubble_does_not_give_way() {
        let mut m = Motion::new(2);
        m.set_rests(&[at(0.0, 0.0), at(0.0, 48.0)]);
        m.set_state(0, State::Open);
        m.bodies[1].offset = at(0.0, -20.0);
        m.constrain();
        assert_eq!(m.position(0), at(0.0, 0.0));
        assert!(!rect(&m, 0).intersects(&rect(&m, 1)));
    }

    #[test]
    fn a_wall_takes_the_speed_pointing_into_it() {
        let mut m = Motion::new(1);
        m.set_limits(Some(Rect::new(0.0, 0.0, 200.0, 200.0)), vec![]);
        m.set_rests(&[at(160.0, 50.0)]);
        m.bodies[0].offset = at(5.0, 0.0);
        m.bodies[0].vel = at(100.0, 0.0);
        m.constrain();
        assert_eq!(m.velocity(0).x, 0.0);
        assert_eq!(m.position(0).x, 160.0);
    }

    // View is 100..500 in these tests.
    fn sc(top: f32, bottom: f32) -> f32 {
        shrink_scale(top, bottom, 100.0, 500.0)
    }

    #[test]
    fn shrink_is_exactly_one_and_zero_at_the_ends() {
        assert_eq!(sc(200.0, 260.0), 1.0);
        assert_eq!(sc(0.0, 100.0), 0.0);
        assert_eq!(sc(500.0, 560.0), 0.0);
        assert_eq!(sc(-1000.0, -900.0), 0.0);
        // Both edges behave the same.
        // Bottom edge: 30 points in is the same as 30 points in at the top.
        assert!((sc(470.0, 530.0) - sc(70.0, 130.0)).abs() < 1e-5);
    }

    #[test]
    fn shrink_is_monotonic_smooth_and_starts_flat() {
        // A 60 point paragraph scrolling off the top, one tenth of a point at a time.
        let mut last = 1.0;
        let mut first_drop = None;
        for i in 0..=2000 {
            let top = 200.0 - i as f32 * 0.1;
            let v = sc(top, top + 60.0);
            assert!(v <= last + 1e-6, "not monotonic");
            if v < 1.0 && first_drop.is_none() {
                first_drop = Some(last - v);
            }
            assert!(last - v < 0.05, "jump");
            last = v;
        }
        assert_eq!(last, 0.0);
        assert!(first_drop.unwrap() < 0.002, "starts abruptly");
        // Slow at first, quick later: the first half of the distance loses less.
        assert!(sc(100.0 - 2.0, 160.0 - 2.0) > 0.95);
        assert!(sc(100.0 - 57.0, 160.0 - 57.0) < 0.3);
        assert!(sc(100.0 - 40.0, 160.0 - 40.0) > 0.4);
    }

    #[test]
    fn shrink_follows_the_scroll_both_ways() {
        let down = sc(80.0, 140.0);
        // Same place reached again gives the same size.
        let _ = sc(-30.0, 30.0);
        assert_eq!(sc(80.0, 140.0), down);
        assert!(down > 0.0 && down < 1.0);
    }

    #[test]
    fn tall_and_short_paragraphs_end_in_the_right_state() {
        // Fills the window: in view.
        assert_eq!(sc(-2000.0, 2000.0), 1.0);
        // Taller than the window, only partly scrolled: still in view.
        assert_eq!(sc(-300.0, 300.0), 1.0);
        // A 4 point line scales by its own height.
        assert_eq!(sc(300.0, 304.0), 1.0);
                assert!(sc(98.0, 102.0) < 1.0 && sc(98.0, 102.0) > 0.0);
        assert_eq!(sc(90.0, 94.0), 0.0);
        // Zero height and a tiny window do not divide by zero.
        assert_eq!(sc(300.0, 300.0), 1.0);
        assert_eq!(shrink_scale(0.0, 100.0, 50.0, 50.0), 0.0);
        // Cmd-Down: from far above to inside in one step.
        assert_eq!(sc(-5000.0, -4940.0), 0.0);
        assert_eq!(sc(250.0, 310.0), 1.0);
    }

    #[test]
    fn pop_is_bounded_and_dies_away() {
        let mut peak = 0.0f32;
        let mut low = 0.0f32;
        for i in 0..1000 {
            let e = pop_extra(i as f32 * 0.001);
            peak = peak.max(e);
            low = low.min(e);
        }
        assert!((peak - POP_OVERSHOOT).abs() < 0.002, "{peak}");
        assert!(low > -POP_OVERSHOOT * 0.5);
        assert_eq!(pop_extra(POP_DURATION), 0.0);
        assert!(pop_extra(POP_DURATION - 0.001).abs() < 0.001);
        assert_eq!(pop_extra(-1.0), 0.0);
    }

    fn scrolled_to(m: &mut Motion, top: f32) {
        m.set_text_spans(&[Some((top, top + 60.0))]);
    }

    fn new_with_view() -> Motion {
        let mut m = Motion::new(1);
        m.set_rests(&[at(0.0, 0.0)]);
        m.set_visible_area(100.0, 500.0);
        m
    }

    #[test]
    fn one_pop_per_entry_not_per_wiggle() {
        let mut m = new_with_view();
        scrolled_to(&mut m, 200.0);
        assert!(!m.is_popping(0), "no pop on first show");
        scrolled_to(&mut m, 20.0);
        assert_eq!(m.scale(0), 0.0);
        scrolled_to(&mut m, 200.0);
        assert!(m.is_popping(0));
        m.step(ms(10));
        assert!(m.scale(0) > 1.0 && m.scale(0) < 1.0 + POP_OVERSHOOT + 0.001);
        assert!(!m.is_at_rest());
        for _ in 0..60 {
            m.step(ms(16));
        }
        assert!(!m.is_popping(0) && m.scale(0) == 1.0 && m.is_at_rest());
        // Wiggling at the edge without getting small does not pop again.
        for k in 0..10 {
            scrolled_to(&mut m, if k % 2 == 0 { 70.0 } else { 200.0 });
            assert!(!m.is_popping(0));
        }
        // Gone and back is a new entry.
        scrolled_to(&mut m, 20.0);
        scrolled_to(&mut m, 200.0);
        assert!(m.is_popping(0));
    }

    #[test]
    fn size_holds_when_scrolling_stops_and_only_the_pop_runs_on_time() {
        let mut m = new_with_view();
        scrolled_to(&mut m, 70.0);
        let s = m.scale(0);
        assert!(s > 0.0 && s < 1.0);
        for _ in 0..30 {
            m.step(ms(16));
        }
        assert_eq!(m.scale(0), s);
        assert!(m.is_at_rest());
    }

    #[test]
    fn scale_zero_is_hidden_inert_and_at_rest() {
        let mut m = new_with_view();
        m.set_pointer(Some(at(40.0, 20.0)));
        scrolled_to(&mut m, 20.0);
        m.step(ms(16));
        assert!(m.is_gone(0) && !m.accepts_pointer(0));
        assert_eq!(m.offset(0), Vec2::ZERO);
        assert!(m.is_at_rest());
    }

    #[test]
    fn a_pinned_closing_bubble_accepts_reentry_until_scrolled_away() {
        let mut m = Motion::new(1);
        m.set_state(0, State::Open);
        assert!(m.accepts_pointer(0));
        m.set_visible_area(0.0, 100.0);
        m.set_text_spans(&[Some((110.0, 130.0))]);
        assert!(!m.accepts_pointer(0));
        m.set_state(0, State::Hidden);
        m.set_text_spans(&[Some((10.0, 30.0))]);
        assert!(!m.accepts_pointer(0));
    }

    #[test]
    fn small_bubbles_get_no_magnet_and_no_hover() {
        let mut m = new_with_view();
        m.set_pointer(Some(at(60.0, 20.0)));
        scrolled_to(&mut m, 200.0);
        for _ in 0..100 {
            m.step(ms(16));
        }
        assert!(m.offset(0).x > 1.0 && m.accepts_pointer(0));
        scrolled_to(&mut m, 100.0 - 58.0);
        assert!(m.scale(0) < INTERACTIVE_MIN_SCALE);
        for _ in 0..100 {
            m.step(ms(16));
        }
        assert_eq!(m.offset(0), Vec2::ZERO);
        assert!(!m.accepts_pointer(0));
    }

    #[test]
    fn open_bubble_whose_text_leaves_is_reported() {
        let mut m = new_with_view();
        m.set_state(0, State::Open);
        scrolled_to(&mut m, 200.0);
        assert!(m.should_close().is_empty());
        assert_eq!(m.scale(0), 1.0);
        scrolled_to(&mut m, 10.0);
        assert_eq!(m.should_close(), vec![0]);
        assert_eq!(m.scale(0), 1.0, "stays full until the caller closes it");
        m.set_state(0, State::Idle);
        assert!(m.is_gone(0));
    }

    #[test]
    fn reduce_motion_shows_or_hides_without_shrink_or_pop() {
        let mut m = new_with_view();
        m.set_reduce_motion(true);
        scrolled_to(&mut m, 70.0);
        assert_eq!(m.scale(0), 1.0);
        assert!(m.fade(0) > 0.0 && m.fade(0) < 1.0);
        scrolled_to(&mut m, 20.0);
        assert_eq!(m.scale(0), 0.0);
        assert_eq!(m.fade(0), 0.0);
        scrolled_to(&mut m, 200.0);
        assert!(!m.is_popping(0));
        assert_eq!(m.scale(0), 1.0);
    }
}
