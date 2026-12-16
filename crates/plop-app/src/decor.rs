//! The window decor: a small piece of artwork over the top right corner of a
//! document window that doubles as a handle for resizing it. This file holds
//! the pure parts, the sizes, where the handle sits and the resize math.
//! Coordinates are screen points with y growing downward.

use crate::bubble_layout::Rect;

/// The artwork's natural size in points, from assets/windowdecor.svg.
pub const ART_WIDTH: f32 = 74.83687;
pub const ART_HEIGHT: f32 = 44.2203;

/// How big the artwork is drawn, as a multiple of its natural size.
pub const ART_SCALE: f32 = 1.0;

/// How far the artwork reaches past the window's right edge and top edge.
pub const OVERHANG_RIGHT: f32 = 4.0;
pub const OVERHANG_TOP: f32 = 4.0;

/// The smallest window the handle will shrink a window to, in points. A
/// larger minimum set on the window itself wins.
pub const MIN_WINDOW_WIDTH: f32 = 360.0;
pub const MIN_WINDOW_HEIGHT: f32 = 280.0;

/// The size of the handle's own small window, whole points so edges stay sharp.
/// The artwork is at its top right, with room on the left and bottom for the
/// soft outline around it to fit.
pub fn handle_size() -> (f32, f32) {
    let room = crate::decor_raster::OUTLINE_ROOM;
    ((ART_WIDTH * ART_SCALE).ceil() + room, (ART_HEIGHT * ART_SCALE).ceil() + room)
}

/// The size the artwork is drawn at inside the handle's window.
pub fn art_size() -> (f32, f32) {
    (ART_WIDTH * ART_SCALE, ART_HEIGHT * ART_SCALE)
}

/// Where the handle sits for a window with this frame. Its pointed top right
/// corner reaches `OVERHANG_RIGHT` past the right edge and `OVERHANG_TOP` above
/// the top edge. Bubble placement can treat this rectangle as taken.
pub fn handle_rect(window: &Rect) -> Rect {
    let (w, h) = handle_size();
    Rect::new((window.right() + OVERHANG_RIGHT - w).round(), (window.y - OVERHANG_TOP).round(), w, h)
}

/// How far the artwork reaches into the window from the top right corner. The
/// document needs to keep its text clear of this much space.
pub fn inner_reach() -> (f32, f32) {
    let (w, h) = art_size();
    (w - OVERHANG_RIGHT, h - OVERHANG_TOP)
}

/// Where the window's frame may reach while resizing. `area` is the part of the
/// screen free of the menu bar and Dock. The whole handle has to stay inside it.
pub fn resize_limits(area: &Rect) -> Rect {
    Rect::new(area.x, area.y + OVERHANG_TOP, area.w - OVERHANG_RIGHT, area.h - OVERHANG_TOP)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// How far the pointer was from the window's top right corner when the drag
/// began, so the window does not jump.
pub fn grab_offset(start: &Rect, pointer: Point) -> Point {
    Point::new(pointer.x - start.right(), pointer.y - start.y)
}

/// The window frame for a drag from the top right. The bottom left corner stays
/// where it was, the right edge follows the pointer across and the top edge
/// follows it up and down, both keeping the grab offset. The window never gets
/// smaller than `min` and never reaches past `limits`.
pub fn resized_frame(start: &Rect, grab: Point, pointer: Point, min: (f32, f32), limits: &Rect) -> Rect {
    let left = start.x;
    let bottom = start.bottom();
    let wanted_right = pointer.x - grab.x;
    let wanted_top = pointer.y - grab.y;
    let width = (wanted_right - left).min(limits.right() - left).max(min.0);
    let height = (bottom - wanted_top).min(bottom - limits.y).max(min.1);
    Rect::new(left, bottom - height, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: Rect = Rect { x: 0.0, y: 40.0, w: 1400.0, h: 860.0 };
    const MIN: (f32, f32) = (360.0, 280.0);

    fn start() -> Rect {
        Rect::new(200.0, 300.0, 700.0, 500.0)
    }

    #[test]
    fn handle_covers_the_corner_and_overhangs() {
        let w = Rect::new(100.0, 200.0, 700.0, 500.0);
        let h = handle_rect(&w);
        assert_eq!(h.right(), 800.0 + OVERHANG_RIGHT);
        assert_eq!(h.y, 200.0 - OVERHANG_TOP);
        assert!(h.w >= ART_WIDTH && h.h >= ART_HEIGHT);
        let room = crate::decor_raster::OUTLINE_ROOM;
        assert!(h.w - ART_WIDTH - room < 1.0 && h.h - ART_HEIGHT - room < 1.0);
        // The window's corner is under the handle.
        assert!(h.x < 800.0 && h.bottom() > 200.0);
    }

    #[test]
    fn handle_follows_the_window() {
        let a = handle_rect(&Rect::new(0.0, 100.0, 600.0, 400.0));
        let b = handle_rect(&Rect::new(50.0, 130.0, 600.0, 400.0));
        assert_eq!((b.x - a.x, b.y - a.y), (50.0, 30.0));
    }

    #[test]
    fn inner_reach_is_art_minus_overhang() {
        let (w, h) = inner_reach();
        assert!((w - (ART_WIDTH - OVERHANG_RIGHT)).abs() < 1e-4);
        assert!((h - (ART_HEIGHT - OVERHANG_TOP)).abs() < 1e-4);
    }

    #[test]
    fn limits_keep_the_handle_on_screen() {
        let l = resize_limits(&Rect::new(0.0, 25.0, 1440.0, 800.0));
        assert_eq!(l.y, 25.0 + OVERHANG_TOP);
        assert_eq!(l.right(), 1440.0 - OVERHANG_RIGHT);
    }

    #[test]
    fn no_movement_keeps_the_frame() {
        let s = start();
        let p = Point::new(s.right() + 3.0, s.y + 5.0);
        let g = grab_offset(&s, p);
        assert_eq!(resized_frame(&s, g, p, MIN, &LIMITS), s);
    }

    #[test]
    fn right_edge_follows_horizontally_and_top_vertically() {
        let s = start();
        let p0 = Point::new(s.right() - 10.0, s.y + 8.0);
        let g = grab_offset(&s, p0);
        let f = resized_frame(&s, g, Point::new(p0.x + 100.0, p0.y - 60.0), MIN, &LIMITS);
        assert_eq!(f, Rect::new(200.0, 240.0, 800.0, 560.0));
        // The bottom left corner did not move.
        assert_eq!((f.x, f.bottom()), (s.x, s.bottom()));
    }

    #[test]
    fn dragging_down_left_shrinks() {
        let s = start();
        let p0 = Point::new(s.right(), s.y);
        let g = grab_offset(&s, p0);
        let f = resized_frame(&s, g, Point::new(p0.x - 100.0, p0.y + 50.0), MIN, &LIMITS);
        assert_eq!(f, Rect::new(200.0, 350.0, 600.0, 450.0));
    }

    #[test]
    fn minimum_size_is_respected() {
        let s = start();
        let p0 = Point::new(s.right(), s.y);
        let g = grab_offset(&s, p0);
        let f = resized_frame(&s, g, Point::new(-5000.0, 5000.0), MIN, &LIMITS);
        assert_eq!((f.w, f.h), MIN);
        assert_eq!((f.x, f.bottom()), (s.x, s.bottom()));
    }

    #[test]
    fn top_stays_below_the_menu_bar() {
        let s = start();
        let p0 = Point::new(s.right(), s.y);
        let g = grab_offset(&s, p0);
        let f = resized_frame(&s, g, Point::new(p0.x, -500.0), MIN, &LIMITS);
        assert_eq!(f.y, LIMITS.y);
        assert_eq!(f.bottom(), s.bottom());
    }

    #[test]
    fn right_edge_stays_on_screen() {
        let s = start();
        let p0 = Point::new(s.right(), s.y);
        let g = grab_offset(&s, p0);
        let f = resized_frame(&s, g, Point::new(9000.0, p0.y), MIN, &LIMITS);
        assert_eq!(f.right(), LIMITS.right());
    }

    #[test]
    fn minimum_wins_over_a_tiny_screen() {
        let tiny = Rect::new(0.0, 40.0, 300.0, 200.0);
        let s = Rect::new(10.0, 50.0, 300.0, 200.0);
        let g = Point::new(0.0, 0.0);
        let f = resized_frame(&s, g, Point::new(5000.0, -5000.0), MIN, &tiny);
        assert_eq!((f.w, f.h), MIN);
    }
}
