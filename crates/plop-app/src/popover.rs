//! The open popover, worked out once at its final size. Line breaks, the
//! shadow, the face and the buttons are all fixed here, so nothing is laid out
//! again while the bubble grows. The growing is a scaled picture of the
//! finished popover.
//!
//! Sizes are points from the top left of the picture, which is the popover
//! plus a transparent margin all round that holds the shadow.

use crate::bubble_layout::{
    popover_height, POPOVER_BUTTON_GAP, POPOVER_BUTTON_HEIGHT, POPOVER_PAD, POPOVER_TITLE_GAP,
    POPOVER_WIDTH,
};
use crate::transition::ramp;

pub const RADIUS: f32 = 10.0;
/// How far from the edge the main shadow reaches, how far it drops, and how
/// dark it is at its darkest in light and in dark appearance.
pub const SHADOW_SPREAD: f32 = 22.0;
pub const SHADOW_DROP: f32 = 6.0;
pub const SHADOW_PEAK_LIGHT: f32 = 0.20;
pub const SHADOW_PEAK_DARK: f32 = 0.55;
/// A small tight shadow close to the edge, and how far it reaches.
pub const CONTACT_SPREAD: f32 = 3.0;
pub const CONTACT_DROP: f32 = 1.0;
pub const CONTACT_PEAK: f32 = 0.12;

pub const TITLE_PT: f32 = 11.5;
pub const TITLE_LINE: f32 = 15.0;
pub const PASSAGE_PT: f32 = 13.5;
pub const PASSAGE_LINE: f32 = 20.0;
pub const BUTTON_PT: f32 = 12.0;
pub const BUTTON_PAD_X: f32 = 10.0;
pub const BUTTON_RADIUS: f32 = 6.0;
pub const BUTTON_GAP: f32 = 8.0;

/// Transparent room needed on every side for the shadows, which reach
/// `SHADOW_SPREAD` past the edge and are moved down by `SHADOW_DROP`, plus
/// two points so the soft end is not cut by the picture's edge.
pub fn margin() -> f32 {
    (SHADOW_SPREAD + SHADOW_DROP.abs().max(CONTACT_DROP.abs())).ceil() + 2.0
}

/// The most the shadows reach past the popover's edge, in the worst
/// direction.
pub fn shadow_extent() -> f32 {
    (SHADOW_SPREAD + SHADOW_DROP.abs()).max(CONTACT_SPREAD + CONTACT_DROP.abs())
}

/// Breaks `text` into lines no wider than `max_w`, at spaces, using `width`
/// to measure. A word wider than a line is broken between characters, so no
/// line is wider than `max_w` unless a single character is.
pub fn wrap_lines(text: &str, max_w: f32, width: &dyn Fn(&str) -> f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
            let candidate = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if width(&candidate) <= max_w {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // The word starts a line. If it is too wide, cut it into pieces.
            let mut piece = String::new();
            for c in word.chars() {
                let mut longer = piece.clone();
                longer.push(c);
                if !piece.is_empty() && width(&longer) > max_w {
                    lines.push(std::mem::take(&mut piece));
                }
                piece.push(c);
            }
            line = piece;
        }
        lines.push(line);
    }
    lines
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Where everything in the popover goes, worked out once from the wrapped lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub title: Vec<String>,
    pub passage: Vec<String>,
    /// The top of the title and of the passage area, and its height. A
    /// passage taller than the area scrolls.
    pub title_y: f32,
    pub passage_y: f32,
    pub passage_h: f32,
    pub buttons: [ButtonBox; 2],
    /// What the popover was laid out from, so it can be laid out again for a
    /// screen of another height without wrapping the text again.
    button_widths: [f32; 2],
    max_height: f32,
}

impl Layout {
    /// `button_widths` are the widths of the two labels as text, and
    /// `max_height` is the tallest the popover may be.
    pub fn new(title: Vec<String>, passage: Vec<String>, button_widths: [f32; 2], max_height: f32) -> Layout {
        let title_h = title.len() as f32 * TITLE_LINE;
        let text_h = passage.len() as f32 * PASSAGE_LINE;
        let (height, passage_h) = popover_height(title_h, text_h, max_height, PASSAGE_LINE);
        let passage_y = POPOVER_PAD + title_h + POPOVER_TITLE_GAP;
        let y = passage_y + passage_h + POPOVER_BUTTON_GAP;
        let first = button_widths[0] + 2.0 * BUTTON_PAD_X;
        let second = button_widths[1] + 2.0 * BUTTON_PAD_X;
        Layout {
            width: POPOVER_WIDTH,
            height,
            title,
            passage,
            title_y: POPOVER_PAD,
            passage_y,
            passage_h,
            buttons: [
                ButtonBox { x: POPOVER_PAD, y, w: first, h: POPOVER_BUTTON_HEIGHT },
                ButtonBox { x: POPOVER_PAD + first + BUTTON_GAP, y, w: second, h: POPOVER_BUTTON_HEIGHT },
            ],
            button_widths,
            max_height,
        }
    }

    /// The same text laid out for a popover that may be `max_height` tall.
    pub fn refit(&self, max_height: f32) -> Layout {
        if max_height == self.max_height {
            return self.clone();
        }
        Layout::new(self.title.clone(), self.passage.clone(), self.button_widths, max_height)
    }

    /// The width wrapped lines may take.
    pub fn text_width() -> f32 {
        POPOVER_WIDTH - 2.0 * POPOVER_PAD
    }

    /// The size of the whole picture, shadow room included.
    pub fn picture(&self) -> (f32, f32) {
        (self.width + 2.0 * margin(), self.height + 2.0 * margin())
    }

    /// Whether scrolling at (x, y), from the top left of the open popover's
    /// picture, belongs to the passage: it is over the passage area and there
    /// is more passage than the area shows. Anywhere else it is meant for the
    /// document.
    pub fn passage_takes_scroll(&self, x: f32, y: f32) -> bool {
        let overflows = self.passage.len() as f32 * PASSAGE_LINE > self.passage_h + 0.5;
        let left = margin() + POPOVER_PAD;
        let top = margin() + self.passage_y;
        overflows && x >= left && x < left + Self::text_width() && y >= top && y < top + self.passage_h
    }

    /// Whether the popover is within the height it was laid out for.
    pub fn fits_max(&self) -> bool {
        self.height <= self.max_height
    }
}

/// Signed distance from a point to a rounded box centred on the origin,
/// negative inside.
pub fn rounded_box_distance(x: f32, y: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let (qx, qy) = (x.abs() - (half_w - radius), y.abs() - (half_h - radius));
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius
}

/// The shadow's opacity at signed distance `d` from the edge of the box it is
/// cast by.
pub fn shadow_alpha(d: f32, spread: f32, peak: f32) -> f32 {
    peak * (1.0 - ramp(d, -spread * 0.35, spread))
}

/// How much of a pixel at signed distance `d` is inside the shape; `aa` is
/// one pixel in points.
pub fn edge_coverage(d: f32, aa: f32) -> f32 {
    (0.5 - d / aa).clamp(0.0, 1.0)
}

/// Premultiplied RGBA of the shadows and the face of a box of `w` by `h`
/// points, at a point (x, y) from the picture's top left. `face` is the face
/// color.
pub fn face_pixel(x: f32, y: f32, w: f32, h: f32, aa: f32, face: [f32; 3], dark: bool) -> [f32; 4] {
    let m = margin();
    let (cx, cy) = (x - m - w / 2.0, y - m - h / 2.0);
    let peak = if dark { SHADOW_PEAK_DARK } else { SHADOW_PEAK_LIGHT };
    let d_main = rounded_box_distance(cx, cy - SHADOW_DROP, w / 2.0, h / 2.0, RADIUS);
    let d_tight = rounded_box_distance(cx, cy - CONTACT_DROP, w / 2.0, h / 2.0, RADIUS);
    let a1 = shadow_alpha(d_main, SHADOW_SPREAD, peak);
    let a2 = shadow_alpha(d_tight, CONTACT_SPREAD, CONTACT_PEAK);
    let a = 1.0 - (1.0 - a1) * (1.0 - a2);
    let d = rounded_box_distance(cx, cy, w / 2.0, h / 2.0, RADIUS);
    let c = edge_coverage(d, aa);
    // The face over the shadow, which is black.
    let k = 1.0 - c;
    [face[0] * c, face[1] * c, face[2] * c, c + a * k]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_passage_with_more_to_show_takes_the_scroll_over_it() {
        let popover = |lines: usize| Layout::new(vec!["Title".into()], vec!["line".into(); lines], [30.0, 50.0], 320.0);
        let long = popover(100);
        let (x, y) = (margin() + POPOVER_PAD + 5.0, margin() + long.passage_y + 5.0);
        assert!(long.passage_takes_scroll(x, y));
        // The title, the buttons and the margin around the popover do not.
        assert!(!long.passage_takes_scroll(x, margin() + long.title_y + 2.0));
        assert!(!long.passage_takes_scroll(x, margin() + long.buttons[0].y + 2.0));
        assert!(!long.passage_takes_scroll(2.0, y));
        // A gesture that carries on after the window has moved away from the
        // pointer is outside the window altogether.
        assert!(!long.passage_takes_scroll(x, -200.0));
        assert!(!long.passage_takes_scroll(x, long.picture().1 + 200.0));
        assert!(!popover(2).passage_takes_scroll(x, y));
    }

    fn fake_width(s: &str) -> f32 {
        s.chars().count() as f32 * 7.0
    }

    #[test]
    fn lines_wrap_at_spaces_and_never_exceed_the_width() {
        let lines = wrap_lines("one two three four five six seven", 90.0, &fake_width);
        assert!(lines.len() > 1);
        for l in &lines {
            assert!(fake_width(l) <= 90.0, "{l:?}");
        }
        assert_eq!(lines.join(" "), "one two three four five six seven");
    }

    #[test]
    fn a_word_wider_than_the_line_is_broken() {
        let lines = wrap_lines("a incomprehensibilities b", 50.0, &fake_width);
        for l in &lines {
            assert!(fake_width(l) <= 50.0, "{l:?}");
        }
        assert_eq!(lines.concat().replace(' ', ""), "aincomprehensibilitiesb");
        assert_eq!(lines.first().map(String::as_str), Some("a"));
    }

    #[test]
    fn a_long_link_stays_inside_the_width() {
        let url = "https://example.com/a/very/long/path/that/goes/on/and/on?with=query&and=more";
        let lines = wrap_lines(&format!("see {url} now"), 272.0, &fake_width);
        assert!(lines.len() > 2);
        for l in &lines {
            assert!(fake_width(l) <= 272.0, "{l:?}");
        }
        assert_eq!(lines.join(" ").replace("see ", "").replace(" now", "").replace(' ', ""), url);
    }

    #[test]
    fn blank_lines_and_empty_text_keep_their_place() {
        assert_eq!(wrap_lines("one\n\ntwo", 100.0, &fake_width), vec!["one", "", "two"]);
        assert_eq!(wrap_lines("", 100.0, &fake_width), vec![""]);
    }

    #[test]
    fn wrapping_is_the_same_every_time() {
        let text = "Heavy coffee drinkers in the survey were more likely to smoke and less likely to exercise.";
        assert_eq!(wrap_lines(text, 272.0, &fake_width), wrap_lines(text, 272.0, &fake_width));
    }

    #[test]
    fn the_margin_covers_the_whole_shadow() {
        assert!(margin() >= shadow_extent());
        // The shadow has faded to nothing by the picture's edge, even directly
        // below where it is dropped furthest.
        let (w, h) = (300.0, 200.0);
        let below = margin() + h + margin() - 0.5;
        let p = face_pixel(margin() + w / 2.0, below, w, h, 1.0, [1.0; 3], true);
        assert!(p[3] < 0.004, "shadow cut off at the edge: {}", p[3]);
        let side = face_pixel(0.5, margin() + h / 2.0, w, h, 1.0, [1.0; 3], true);
        assert!(side[3] < 0.004);
        let corner = face_pixel(0.5, 0.5, w, h, 1.0, [1.0; 3], true);
        assert!(corner[3] < 0.004);
    }

    #[test]
    fn the_face_is_opaque_inside_and_the_shadow_is_darker_below() {
        let (w, h) = (300.0, 200.0);
        let inside = face_pixel(margin() + 150.0, margin() + 100.0, w, h, 1.0, [1.0; 3], false);
        assert_eq!(inside, [1.0, 1.0, 1.0, 1.0]);
        let below = face_pixel(margin() + 150.0, margin() + h + 8.0, w, h, 1.0, [1.0; 3], false)[3];
        let above = face_pixel(margin() + 150.0, margin() - 8.0, w, h, 1.0, [1.0; 3], false)[3];
        assert!(below > above);
    }

    #[test]
    fn distance_to_a_rounded_box() {
        assert!((rounded_box_distance(0.0, 0.0, 50.0, 30.0, 10.0) + 30.0).abs() < 1e-4);
        assert!(rounded_box_distance(60.0, 0.0, 50.0, 30.0, 10.0) - 10.0 < 1e-4);
        // The rounded corner is cut away.
        assert!(rounded_box_distance(50.0, 30.0, 50.0, 30.0, 10.0) > 0.0);
    }

    #[test]
    fn the_layout_does_not_depend_on_anything_but_the_text() {
        let a = Layout::new(vec!["Title".into()], vec!["one".into(), "two".into()], [30.0, 40.0], 320.0);
        let b = Layout::new(vec!["Title".into()], vec!["one".into(), "two".into()], [30.0, 40.0], 320.0);
        assert_eq!(a, b);
        assert_eq!(a.picture(), (a.width + 2.0 * margin(), a.height + 2.0 * margin()));
    }

    #[test]
    fn buttons_sit_below_the_passage_side_by_side() {
        let l = Layout::new(vec!["T".into()], vec!["x".into(); 3], [30.0, 40.0], 320.0);
        assert_eq!(l.buttons[0].y, l.passage_y + l.passage_h + POPOVER_BUTTON_GAP);
        assert_eq!(l.buttons[1].x, l.buttons[0].x + l.buttons[0].w + BUTTON_GAP);
        assert_eq!(l.buttons[0].w, 30.0 + 2.0 * BUTTON_PAD_X);
        assert!(l.buttons[1].x + l.buttons[1].w < l.width);
        assert_eq!(l.buttons[0].y + l.buttons[0].h + POPOVER_PAD, l.height);
    }

    #[test]
    fn a_long_passage_is_capped_and_scrolls() {
        let l = Layout::new(vec!["T".into()], vec!["x".into(); 100], [30.0, 40.0], 320.0);
        assert!(l.height <= 320.0);
        assert!(l.passage_h < 100.0 * PASSAGE_LINE);
        assert_eq!(l.passage_h % PASSAGE_LINE, 0.0);
        assert!(l.fits_max());
    }

    #[test]
    fn a_taller_screen_shows_more_of_a_long_passage() {
        let short = Layout::new(vec!["T".into()], vec!["x".into(); 30], [30.0, 40.0], 320.0);
        let tall = short.refit(900.0);
        assert!(tall.height > short.height);
        assert_eq!(tall.passage_h, 30.0 * PASSAGE_LINE);
        assert_eq!(tall.refit(320.0), short);
    }

    #[test]
    fn a_short_passage_looks_the_same_whatever_the_screen() {
        let a = Layout::new(vec!["T".into()], vec!["x".into(); 3], [30.0, 40.0], 320.0);
        let b = Layout::new(vec!["T".into()], vec!["x".into(); 3], [30.0, 40.0], 900.0);
        assert_eq!((a.height, a.passage_h, a.buttons), (b.height, b.passage_h, b.buttons));
    }
}
