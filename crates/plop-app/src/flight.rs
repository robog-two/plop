//! The flight of a newly extracted bubble: it forms at the top left of the
//! text that was selected and floats to its place in the margin, drifting
//! sideways on a gentle, smooth wind. Pure logic: no window, no clock.
//! Positions are screen points with y growing downward.

use crate::bubble_layout::Rect;
use crate::motion::Vec2;
use crate::transition::{ease, lerp};

// ---- Tuning. Everything that changes the feel lives here. ----

/// How long the flight takes, in seconds. Longer is lazier.
pub const DURATION: f32 = 1.0;
/// The widest the wind pushes the bubble off the straight line, as a share of
/// the distance flown, before the cap below. Larger is a bigger curve.
pub const SWAY_SHARE: f32 = 0.16;
/// The most the wind ever pushes the bubble off the line, in points.
pub const SWAY_MAX: f32 = 36.0;
/// How many gusts the wind has along the flight. Higher is more wiggly.
pub const GUSTS: f32 = 2.2;

/// Where the flight starts: the top left of the selection's rectangle, if that
/// corner is inside `view`. None means the text is off screen, and the bubble
/// should just appear where it belongs.
pub fn start_point(selection: &Rect, view: &Rect) -> Option<Vec2> {
    let (x, y) = (selection.x, selection.y);
    (x >= view.x && x <= view.x + view.w && y >= view.y && y <= view.y + view.h).then(|| Vec2::new(x, y))
}

/// A number between -1 and 1 for a seed and a whole step, the same every time.
fn lattice(seed: u32, step: i32) -> f32 {
    let mut h = seed.wrapping_mul(0x9E37_79B1) ^ (step as u32).wrapping_mul(0x85EB_CA6B);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h as f32 / u32::MAX as f32) * 2.0 - 1.0
}

/// Smooth one dimensional noise between -1 and 1: values at whole steps are
/// blended with a soft curve, so there are no corners.
pub fn noise(seed: u32, x: f32) -> f32 {
    let base = x.floor();
    let (a, b) = (lattice(seed, base as i32), lattice(seed, base as i32 + 1));
    lerp(a, b, ease(x - base))
}

/// How far the wind pushes sideways at progress `s` (0 to 1) along a line of
/// length `distance`, in points. Zero at both ends.
pub fn noise_offset(seed: u32, s: f32, distance: f32) -> f32 {
    let s = s.clamp(0.0, 1.0);
    let amplitude = (distance * SWAY_SHARE).min(SWAY_MAX);
    let envelope = (std::f32::consts::PI * s).sin().max(0.0);
    amplitude * envelope * noise(seed, s * GUSTS)
}

/// Where the bubble is `t` seconds into the flight: on the straight line from
/// `from` to `to`, eased in and out, plus the wind's push at right angles to
/// that line. Exactly `from` at the start and exactly `to` at the end.
pub fn position(from: Vec2, to: Vec2, t: f32, seed: u32) -> Vec2 {
    let u = (t / DURATION).clamp(0.0, 1.0);
    if u <= 0.0 {
        return from;
    }
    if u >= 1.0 {
        return to;
    }
    let s = ease(u);
    let line = to.minus(from);
    let distance = line.len();
    let along = from.plus(line.scaled(s));
    if distance < 1e-3 {
        return along;
    }
    let side = Vec2::new(-line.y / distance, line.x / distance);
    along.plus(side.scaled(noise_offset(seed, s, distance)))
}

/// Whether the flight is over at `t` seconds.
pub fn finished(t: f32) -> bool {
    t >= DURATION
}

/// How long a flight may wait for its bubble to be on screen, in milliseconds.
/// After that the bubble just appears in place.
pub const PENDING_TIMEOUT_MS: f64 = 2000.0;
/// Slack after the flight's own duration before it is dropped, in milliseconds.
pub const END_MARGIN_MS: f64 = 250.0;

/// Whether a flight queued at `queued` ms, still not started, is given up at `now`.
pub fn pending_expired(queued: f64, now: f64) -> bool {
    now - queued >= PENDING_TIMEOUT_MS
}

/// Whether a flight started at `started` ms is dropped at `now`: its duration
/// plus a small margin has passed.
pub fn started_expired(started: f64, now: f64) -> bool {
    now - started >= f64::from(DURATION) * 1000.0 + END_MARGIN_MS
}

/// Whether a waiting flight can take off: its bubble is active (its row is in
/// the anchors) and shown.
pub fn can_attach(active: bool, shown: bool) -> bool {
    active && shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_flight_is_dropped_after_two_seconds() {
        assert!(!pending_expired(1000.0, 2999.0));
        assert!(pending_expired(1000.0, 3000.0));
    }

    #[test]
    fn a_started_flight_ends_after_its_duration_and_a_margin() {
        let ms = f64::from(DURATION) * 1000.0;
        assert!(!started_expired(500.0, 500.0 + ms));
        assert!(started_expired(500.0, 500.0 + ms + END_MARGIN_MS));
    }

    #[test]
    fn a_pending_flight_attaches_once_active_and_shown() {
        assert!(!can_attach(false, true));
        assert!(!can_attach(true, false));
        assert!(can_attach(true, true));
    }

    fn close(a: Vec2, b: Vec2) -> bool {
        (a.x - b.x).abs() < 1e-3 && (a.y - b.y).abs() < 1e-3
    }

    #[test]
    fn starts_at_the_selection_corner_and_ends_exactly_on_the_slot() {
        let (from, to) = (Vec2::new(300.0, 200.0), Vec2::new(40.0, 520.0));
        assert_eq!(position(from, to, 0.0, 7), from);
        assert_eq!(position(from, to, DURATION, 7), to);
        assert_eq!(position(from, to, DURATION * 3.0, 7), to);
        assert!(close(position(from, to, 1e-4, 7), from));
    }

    #[test]
    fn the_same_seed_gives_the_same_path_and_another_seed_a_different_one() {
        let (from, to) = (Vec2::new(300.0, 200.0), Vec2::new(40.0, 520.0));
        for i in 0..=20 {
            let t = i as f32 * 0.05;
            assert_eq!(position(from, to, t, 3), position(from, to, t, 3));
        }
        assert_ne!(position(from, to, 0.5, 3), position(from, to, 0.5, 4));
    }

    #[test]
    fn the_wind_is_zero_at_both_ends_and_small_enough_to_stay_gentle() {
        assert_eq!(noise_offset(5, 0.0, 400.0), 0.0);
        assert!(noise_offset(5, 1.0, 400.0).abs() < 1e-3);
        for seed in 0..50 {
            for i in 0..=100 {
                assert!(noise_offset(seed, i as f32 / 100.0, 1000.0).abs() <= SWAY_MAX + 1e-3);
            }
        }
    }

    #[test]
    fn the_noise_is_smooth_and_bounded() {
        let mut last = noise(9, 0.0);
        for i in 1..=400 {
            let v = noise(9, i as f32 * 0.01);
            assert!(v.abs() <= 1.0);
            assert!((v - last).abs() < 0.1, "jump at {i}");
            last = v;
        }
    }

    #[test]
    fn the_flight_is_eased_so_it_starts_and_ends_slowly() {
        let (from, to) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 400.0));
        let early = position(from, to, 0.05, 1).minus(from).len();
        let middle = position(from, to, 0.55, 1).minus(position(from, to, 0.5, 1)).len();
        assert!(early < middle);
    }

    #[test]
    fn a_zero_length_flight_stays_put() {
        let p = Vec2::new(10.0, 10.0);
        assert!(close(position(p, p, 0.4, 2), p));
    }

    #[test]
    fn the_start_is_the_top_left_when_on_screen_and_none_when_off_screen() {
        let view = Rect::new(0.0, 0.0, 800.0, 600.0);
        assert_eq!(start_point(&Rect::new(120.0, 80.0, 200.0, 20.0), &view), Some(Vec2::new(120.0, 80.0)));
        assert_eq!(start_point(&Rect::new(120.0, -40.0, 200.0, 20.0), &view), None);
        assert_eq!(start_point(&Rect::new(120.0, 900.0, 200.0, 20.0), &view), None);
    }

    #[test]
    fn it_lasts_about_a_second() {
        assert!((0.8..=1.2).contains(&DURATION));
        assert!(!finished(DURATION - 0.01) && finished(DURATION));
    }
}
