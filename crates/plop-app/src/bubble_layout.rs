//! Where bubbles go. Coordinates are screen points with y growing downward.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn intersects(&self, other: &Rect) -> bool {
        self.x < other.right() && other.x < self.right() && self.y < other.bottom() && other.y < self.bottom()
    }
    pub fn contains_rect(&self, other: &Rect) -> bool {
        other.x >= self.x && other.y >= self.y && other.right() <= self.right() && other.bottom() <= self.bottom()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Outside means beside the window. Inner means inside the window's margin,
/// used when the screen has no room beside the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Outside,
    Inner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub rect: Rect,
    pub mode: Mode,
}

pub struct Metrics {
    /// Diameter of a collapsed bubble.
    pub size: f32,
    /// Space between the window edge and an outside bubble.
    pub gap: f32,
    /// Space between the window edge and an inner bubble.
    pub inset: f32,
    /// Smallest space between two bubbles on one side.
    pub spacing: f32,
}

pub fn has_room(side: Side, window: &Rect, screen: &Rect, m: &Metrics) -> bool {
    match side {
        Side::Left => window.x - m.gap - m.size >= screen.x,
        Side::Right => window.right() + m.gap + m.size <= screen.right(),
    }
}

/// Places the bubbles of one side. `anchors` holds the top of each bubble's
/// paragraph, in screen points, and the result keeps that order. Bubbles keep
/// their anchor height, are pushed down when they would overlap, and stay inside
/// the window's height. Bubbles also stay clear of the `avoid` rectangles, for
/// example a resize handle in a corner.
pub fn place(side: Side, window: &Rect, screen: &Rect, m: &Metrics, anchors: &[f32], avoid: &[Rect]) -> Vec<Placement> {
    let mode = if has_room(side, window, screen, m) { Mode::Outside } else { Mode::Inner };
    let x = match (side, mode) {
        (Side::Left, Mode::Outside) => window.x - m.gap - m.size,
        (Side::Right, Mode::Outside) => window.right() + m.gap,
        (Side::Left, Mode::Inner) => window.x + m.inset,
        (Side::Right, Mode::Inner) => window.right() - m.inset - m.size,
    };
    let mut order: Vec<usize> = (0..anchors.len()).collect();
    order.sort_by(|a, b| anchors[*a].total_cmp(&anchors[*b]));
    let mut ys = vec![0.0; anchors.len()];
    let mut next_free = window.y;
    for i in order {
        let mut y = anchors[i].max(next_free);
        while let Some(blocker) = avoid.iter().find(|a| Rect::new(x, y, m.size, m.size).intersects(a)) {
            y = blocker.bottom() + m.spacing;
        }
        ys[i] = y;
        next_free = y + m.size + m.spacing;
    }
    // Push back up if the lowest bubbles ran past the window bottom.
    let mut limit = window.bottom() - m.size;
    let mut order: Vec<usize> = (0..anchors.len()).collect();
    order.sort_by(|a, b| ys[*b].total_cmp(&ys[*a]));
    for i in order {
        if ys[i] > limit {
            ys[i] = limit;
        }
        // Moving up may land on a blocker, so go above it.
        while let Some(blocker) = avoid.iter().find(|a| Rect::new(x, ys[i], m.size, m.size).intersects(a)) {
            ys[i] = blocker.y - m.size - m.spacing;
        }
        limit = ys[i] - m.size - m.spacing;
    }
    ys.into_iter()
        .map(|y| Placement { rect: Rect::new(x, y, m.size, m.size), mode })
        .collect()
}

/// The rectangle of an expanded bubble. It grows away from the document when
/// the bubble is outside and into the document when it is inner, and stays on
/// the screen.
pub fn expanded(side: Side, mode: Mode, bubble: &Rect, card_w: f32, card_h: f32, screen: &Rect) -> Rect {
    let grows_left = matches!((side, mode), (Side::Left, Mode::Outside) | (Side::Right, Mode::Inner));
    let mut x = if grows_left { bubble.right() - card_w } else { bubble.x };
    let mut y = bubble.y;
    x = x.min(screen.right() - card_w).max(screen.x);
    y = y.min(screen.bottom() - card_h).max(screen.y);
    Rect::new(x, y, card_w, card_h)
}


/// The width of the open popover, in points.
pub const POPOVER_WIDTH: f32 = 300.0;
/// Space between the popover's edge and its content.
pub const POPOVER_PAD: f32 = 14.0;
/// Space between the title and the passage.
pub const POPOVER_TITLE_GAP: f32 = 6.0;
/// Space between the passage and the buttons.
pub const POPOVER_BUTTON_GAP: f32 = 12.0;
pub const POPOVER_BUTTON_HEIGHT: f32 = 24.0;
/// The height used for a popover before the screen is known.
pub const POPOVER_MAX_HEIGHT: f32 = 320.0;
/// Space kept between an open popover and the top and bottom of the visible screen.
pub const SCREEN_MARGIN: f32 = 12.0;

/// The tallest a popover may be on a screen whose visible part is `screen_h`
/// high.
pub fn max_popover_height(screen_h: f32) -> f32 {
    (screen_h - 2.0 * SCREEN_MARGIN).max(0.0)
}

/// The height of the popover and of the part of it that shows the passage,
/// given the heights the title and the whole passage need, the tallest the
/// popover may be and the height of one line of the passage. The whole passage
/// is shown when it fits. Otherwise the passage area is as many whole lines as
/// fit, so no line is cut in half, and the passage scrolls.
pub fn popover_height(title_h: f32, text_h: f32, max_h: f32, line_h: f32) -> (f32, f32) {
    let fixed = POPOVER_PAD * 2.0 + title_h + POPOVER_TITLE_GAP + POPOVER_BUTTON_GAP + POPOVER_BUTTON_HEIGHT;
    if fixed + text_h <= max_h {
        return (fixed + text_h, text_h);
    }
    let lines = ((max_h - fixed) / line_h).floor().max(1.0);
    let area = (lines * line_h).min(text_h);
    (fixed + area, area)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: f32 = 20.0;
    const FIXED: f32 = POPOVER_PAD * 2.0 + 16.0 + POPOVER_TITLE_GAP + POPOVER_BUTTON_GAP + POPOVER_BUTTON_HEIGHT;

    #[test]
    fn a_passage_that_fits_is_shown_whole() {
        let (h, text) = popover_height(16.0, 100.0, 800.0, LINE);
        assert_eq!(text, 100.0);
        assert_eq!(h, FIXED + 100.0);
    }

    #[test]
    fn a_passage_taller_than_the_old_cap_is_shown_whole_when_the_screen_has_room() {
        let (h, text) = popover_height(16.0, 600.0, 876.0, LINE);
        assert_eq!(text, 600.0);
        assert!(h > POPOVER_MAX_HEIGHT && h <= 876.0);
    }

    #[test]
    fn a_passage_too_tall_for_the_screen_scrolls_in_whole_lines() {
        for max in [300.0, 333.0, 876.0] {
            let (h, text) = popover_height(16.0, 5000.0, max, LINE);
            assert!(h <= max, "{h} over {max}");
            assert!(text < 5000.0);
            assert_eq!(text % LINE, 0.0, "the visible area is whole lines");
            assert!(max - h < LINE, "no whole line was left unused");
        }
    }

    #[test]
    fn a_tiny_screen_still_shows_one_line() {
        let (_, text) = popover_height(16.0, 5000.0, 10.0, LINE);
        assert_eq!(text, LINE);
    }

    #[test]
    fn the_popover_may_use_the_visible_screen_less_a_margin() {
        assert_eq!(max_popover_height(900.0), 900.0 - 2.0 * SCREEN_MARGIN);
        assert_eq!(max_popover_height(10.0), 0.0);
    }

    const M: Metrics = Metrics { size: 40.0, gap: 8.0, inset: 8.0, spacing: 6.0 };

    fn screen() -> Rect {
        Rect::new(0.0, 0.0, 1440.0, 900.0)
    }

    #[test]
    fn bubbles_sit_beside_the_window_when_there_is_room() {
        let window = Rect::new(300.0, 100.0, 800.0, 600.0);
        let left = place(Side::Left, &window, &screen(), &M, &[200.0], &[]);
        let right = place(Side::Right, &window, &screen(), &M, &[200.0], &[]);
        assert_eq!(left[0].mode, Mode::Outside);
        assert_eq!(left[0].rect.right(), 292.0);
        assert_eq!(right[0].rect.x, 1108.0);
        assert_eq!(left[0].rect.y, 200.0);
    }

    #[test]
    fn a_side_with_no_room_uses_the_inner_margin() {
        let window = Rect::new(10.0, 100.0, 800.0, 600.0);
        let left = place(Side::Left, &window, &screen(), &M, &[200.0], &[]);
        let right = place(Side::Right, &window, &screen(), &M, &[200.0], &[]);
        assert_eq!(left[0].mode, Mode::Inner);
        assert_eq!(left[0].rect.x, 18.0);
        assert_eq!(right[0].mode, Mode::Outside);
    }

    #[test]
    fn a_full_screen_window_puts_both_sides_in_the_margin() {
        let window = screen();
        let left = place(Side::Left, &window, &screen(), &M, &[100.0], &[]);
        let right = place(Side::Right, &window, &screen(), &M, &[100.0], &[]);
        assert_eq!(left[0].mode, Mode::Inner);
        assert_eq!(right[0].mode, Mode::Inner);
        assert_eq!(right[0].rect.right(), 1432.0);
        assert!(window.contains_rect(&left[0].rect));
        assert!(window.contains_rect(&right[0].rect));
    }

    #[test]
    fn exactly_enough_room_counts_as_room() {
        let window = Rect::new(48.0, 0.0, 500.0, 500.0);
        assert!(has_room(Side::Left, &window, &screen(), &M));
        let window = Rect::new(47.0, 0.0, 500.0, 500.0);
        assert!(!has_room(Side::Left, &window, &screen(), &M));
    }

    #[test]
    fn close_anchors_are_pushed_apart_in_order() {
        let window = Rect::new(300.0, 100.0, 800.0, 600.0);
        let out = place(Side::Left, &window, &screen(), &M, &[300.0, 310.0, 305.0], &[]);
        assert_eq!(out[0].rect.y, 300.0);
        assert_eq!(out[2].rect.y, 346.0);
        assert_eq!(out[1].rect.y, 392.0);
    }

    #[test]
    fn bubbles_stay_inside_the_window_height() {
        let window = Rect::new(300.0, 100.0, 800.0, 600.0);
        let out = place(Side::Left, &window, &screen(), &M, &[690.0, 695.0, 80.0], &[]);
        for p in &out {
            assert!(p.rect.y >= 100.0 && p.rect.bottom() <= 700.0, "{:?}", p.rect);
        }
        let mut ys: Vec<f32> = out.iter().map(|p| p.rect.y).collect();
        ys.sort_by(f32::total_cmp);
        assert!(ys[1] - ys[0] >= 46.0 && ys[2] - ys[1] >= 46.0);
    }

    #[test]
    fn bubbles_stay_clear_of_a_corner_handle() {
        let window = Rect::new(300.0, 100.0, 800.0, 600.0);
        // A 30 point handle at the top right corner, partly over the right margin.
        let handle = Rect::new(1090.0, 100.0, 30.0, 30.0);
        let out = place(Side::Right, &window, &screen(), &M, &[105.0], &[handle]);
        assert!(!out[0].rect.intersects(&handle));
        assert_eq!(out[0].rect.y, 136.0);
        // Away from the handle nothing changes.
        let out = place(Side::Right, &window, &screen(), &M, &[300.0], &[handle]);
        assert_eq!(out[0].rect.y, 300.0);
    }

    #[test]
    fn a_bubble_pushed_up_does_not_land_on_a_handle() {
        let window = Rect::new(300.0, 100.0, 800.0, 600.0);
        let handle = Rect::new(1090.0, 650.0, 30.0, 30.0);
        let out = place(Side::Right, &window, &screen(), &M, &[690.0], &[handle]);
        assert!(!out[0].rect.intersects(&handle));
        assert!(out[0].rect.y >= window.y && out[0].rect.bottom() <= window.bottom());
    }

    #[test]
    fn expanded_card_grows_away_from_the_document() {
        let window = Rect::new(500.0, 100.0, 600.0, 600.0);
        let left = place(Side::Left, &window, &screen(), &M, &[200.0], &[])[0];
        let card = expanded(Side::Left, left.mode, &left.rect, 300.0, 160.0, &screen());
        assert_eq!(card.right(), left.rect.right());
        let right = place(Side::Right, &window, &screen(), &M, &[200.0], &[])[0];
        let card = expanded(Side::Right, right.mode, &right.rect, 300.0, 160.0, &screen());
        assert_eq!(card.x, right.rect.x);
    }

    #[test]
    fn inner_cards_grow_into_the_document() {
        let window = screen();
        let left = place(Side::Left, &window, &screen(), &M, &[200.0], &[])[0];
        let card = expanded(Side::Left, left.mode, &left.rect, 300.0, 160.0, &screen());
        assert_eq!(card.x, left.rect.x);
        let right = place(Side::Right, &window, &screen(), &M, &[200.0], &[])[0];
        let card = expanded(Side::Right, right.mode, &right.rect, 300.0, 160.0, &screen());
        assert_eq!(card.right(), right.rect.right());
    }

    #[test]
    fn expanded_cards_stay_on_the_screen() {
        let b = Rect::new(52.0, 850.0, 40.0, 40.0);
        let card = expanded(Side::Left, Mode::Outside, &b, 300.0, 160.0, &screen());
        assert!(screen().contains_rect(&card));
    }

    #[test]
    fn expanded_cards_stay_on_the_screen_at_every_edge() {
        let screen = Rect::new(0.0, 33.0, 1512.0, 949.0);
        for side in [Side::Left, Side::Right] {
            for mode in [Mode::Outside, Mode::Inner] {
                for (x, y) in [(0.0, 33.0), (1472.0, 33.0), (0.0, 940.0), (1472.0, 940.0), (700.0, 970.0), (3.0, 500.0)] {
                    let b = Rect::new(x, y, 40.0, 40.0);
                    let card = expanded(side, mode, &b, 300.0, 400.0, &screen);
                    assert!(screen.contains_rect(&card), "{side:?} {mode:?} {b:?} gave {card:?}");
                }
            }
        }
    }

    #[test]
    fn the_tallest_card_fits_on_the_screen_from_any_bubble() {
        let screen = Rect::new(0.0, 33.0, 1512.0, 949.0);
        let h = max_popover_height(screen.h);
        for y in [33.0, 500.0, 940.0] {
            let card = expanded(Side::Right, Mode::Outside, &Rect::new(1100.0, y, 40.0, 40.0), 300.0, h, &screen);
            assert!(screen.contains_rect(&card), "{card:?}");
        }
    }
}
