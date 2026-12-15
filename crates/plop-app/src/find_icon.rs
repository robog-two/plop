//! Vector shapes for the Find panel's buttons, as plain numbers in points:
//! the letter R, the same letter struck through for Close Replace, and the
//! arrows. They are stroked as paths, so they stay crisp at any scale.

/// One step of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Control point 1, control point 2, end point.
    Cubic((f32, f32), (f32, f32), (f32, f32)),
}

/// Size of the letter R's box.
pub const R_WIDTH: f32 = 8.0;
pub const R_HEIGHT: f32 = 12.0;
/// How far the slash reaches past the letter before and after it, across.
pub const SLASH_OVERSHOOT_X: f32 = 3.0;
/// And above and below.
pub const SLASH_OVERSHOOT_Y: f32 = 1.5;
/// The pen width of every stroke.
pub const STROKE: f32 = 1.4;

/// The letter R in its own box, from the top left.
pub fn letter_r() -> Vec<Seg> {
    let waist = 6.4;
    vec![
        Seg::Move(0.0, R_HEIGHT),
        Seg::Line(0.0, 0.0),
        Seg::Line(3.8, 0.0),
        Seg::Cubic((6.6, 0.0), (6.6, waist), (3.8, waist)),
        Seg::Line(0.0, waist),
        Seg::Move(3.6, waist),
        Seg::Line(R_WIDTH - 0.4, R_HEIGHT),
    ]
}

/// The slash, from the top left to the bottom right, wider than the letter
/// on both sides. Its numbers are in the letter's box.
pub fn slash() -> Vec<Seg> {
    vec![
        Seg::Move(-SLASH_OVERSHOOT_X, -SLASH_OVERSHOOT_Y),
        Seg::Line(R_WIDTH + SLASH_OVERSHOOT_X, R_HEIGHT + SLASH_OVERSHOOT_Y),
    ]
}

/// Size of the struck-through icon: the letter plus room for the slash.
pub fn struck_size() -> (f32, f32) {
    (R_WIDTH + SLASH_OVERSHOOT_X * 2.0, R_HEIGHT + SLASH_OVERSHOOT_Y * 2.0)
}

/// Where the letter's box starts inside the struck-through icon.
pub fn struck_offset() -> (f32, f32) {
    (SLASH_OVERSHOOT_X, SLASH_OVERSHOOT_Y)
}

/// A chevron pointing left or right, in a box 5 wide and 9 high.
pub fn chevron(right: bool) -> Vec<Seg> {
    if right {
        vec![Seg::Move(0.0, 0.0), Seg::Line(4.5, 4.5), Seg::Line(0.0, 9.0)]
    } else {
        vec![Seg::Move(4.5, 0.0), Seg::Line(0.0, 4.5), Seg::Line(4.5, 9.0)]
    }
}

fn points(path: &[Seg]) -> Vec<(f32, f32)> {
    path.iter()
        .flat_map(|s| match *s {
            Seg::Move(x, y) | Seg::Line(x, y) => vec![(x, y)],
            Seg::Cubic(a, b, c) => vec![a, b, c],
        })
        .collect()
}

/// The smallest box around a path's points: (left, top, right, bottom).
pub fn extent(path: &[Seg]) -> (f32, f32, f32, f32) {
    let pts = points(path);
    let min = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::INFINITY, f32::min);
    let max = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::NEG_INFINITY, f32::max);
    (min(|p| p.0), min(|p| p.1), max(|p| p.0), max(|p| p.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_letter_fits_its_box() {
        let (l, t, r, b) = extent(&letter_r());
        assert_eq!((l, t, b), (0.0, 0.0, R_HEIGHT));
        assert!(r <= R_WIDTH);
    }

    #[test]
    fn the_slash_runs_top_left_to_bottom_right_wider_than_the_letter() {
        let s = slash();
        let (Seg::Move(x0, y0), Seg::Line(x1, y1)) = (s[0], s[1]) else { panic!("{s:?}") };
        assert!(x1 > x0 && y1 > y0, "down and to the right");
        let (l, _, r, _) = extent(&letter_r());
        assert!(x0 <= l - 2.0, "extra width before the letter");
        assert!(x1 >= r + 2.0, "extra width after the letter");
        assert!(y0 < 0.0 && y1 > R_HEIGHT);
    }

    #[test]
    fn the_struck_icon_holds_the_slash_inside_its_box() {
        let (w, h) = struck_size();
        let (dx, dy) = struck_offset();
        let (l, t, r, b) = extent(&slash());
        assert_eq!((l + dx, t + dy, r + dx, b + dy), (0.0, 0.0, w, h));
    }

    #[test]
    fn chevrons_mirror_each_other() {
        assert_eq!(extent(&chevron(true)), (0.0, 0.0, 4.5, 9.0));
        assert_eq!(extent(&chevron(false)), (0.0, 0.0, 4.5, 9.0));
        assert_ne!(chevron(true), chevron(false));
    }
}
