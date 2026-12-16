//! The shape and size of a comment bubble. Pure numbers with no window code.
//! A comment bubble has the usual bubble radius on three corners and a
//! cinched bottom left corner: a small tight radius, so the bubble tapers to
//! a soft little tail like a chat bubble, without coming to a point. The
//! cinched corner is the bottom one facing away from the page: bottom left
//! for a bubble on the left of the page, bottom right for one on the right.

use crate::bubble_layout::Side;

/// The radius of the cinched corner, in points.
pub const CINCH: f32 = 4.0;

/// The width of an open comment, the space around its text, the height of one
/// line, the size of the text and the space between the comment and each reply.
pub const WIDTH: f32 = 220.0;
pub const PAD: f32 = 12.0;
pub const LINE: f32 = 16.0;
pub const TEXT_PT: f32 = 12.0;
pub const GAP: f32 = 8.0;
/// The tallest an open comment may be. Longer text does not make it taller:
/// the text area scrolls and the buttons stay in the bubble.
pub const MAX_HEIGHT: f32 = 260.0;
/// The white gloss band along the top of the bubble: its alpha at the top and
/// at the bottom of the band, and how much of that it keeps in dark mode.
pub const GLOSS_TOP_ALPHA: f32 = 0.7;
pub const GLOSS_BOTTOM_ALPHA: f32 = 0.08;
pub const DARK_SHEEN: f32 = 0.25;
/// How much of the height the gloss band covers, from the top.
pub const GLOSS_REACH: f32 = 0.45;

/// The alpha of white sheen `alpha` in light or dark mode.
pub fn sheen_alpha(alpha: f32, dark: bool) -> f32 {
    if dark { alpha * DARK_SHEEN } else { alpha }
}

/// The most white the gloss band lays over the bubble face.
pub fn max_gloss_alpha(dark: bool) -> f32 {
    sheen_alpha(GLOSS_TOP_ALPHA.max(GLOSS_BOTTOM_ALPHA), dark)
}
/// How see-through the face is, as the glass of the other bubbles is: its
/// opacity at the top and at the bottom. The dark face is more opaque, as the
/// dark droplet is, so light text stays clear of a bright page behind it.
pub fn face_alphas(dark: bool) -> (f32, f32) {
    if dark { (0.96, 0.98) } else { (0.72, 0.82) }
}

/// The light gathered along the bottom of the face, and how much of the
/// height it reaches up. It is the tint's pale shade.
pub const GLOW_REACH: f32 = 0.45;
pub fn glow_alpha(dark: bool) -> f32 {
    if dark { 0.30 } else { 0.55 }
}

/// The deep rim that bends the edge like the rim of a droplet: its opacity and
/// how far in it fades.
pub fn rim_alpha(dark: bool) -> f32 {
    if dark { 0.75 } else { 0.60 }
}
pub const RIM_BLUR: f32 = 9.0;

/// Space kept free at the right of each line, so text a little wider than
/// measured still stays inside the bubble.
pub const SLACK: f32 = 4.0;

/// The width the text may use.
pub fn text_width() -> f32 {
    WIDTH - 2.0 * PAD
}

/// The width lines are wrapped to, a little narrower than the space for them.
pub fn wrap_width() -> f32 {
    text_width() - SLACK
}

/// The size of a bubble once it is limited to a tallest height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fit {
    /// The height of the whole bubble.
    pub height: f32,
    /// The height of the area for the text, above the buttons.
    pub body_h: f32,
    /// How far the text is moved up inside that area.
    pub offset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

/// The corner radii of a comment bubble of `w` by `h` points whose usual
/// radius is `usual`. No radius is more than half of the shorter side, and
/// the cinched bottom corner, the one away from the page on `side`, is never
/// larger than the usual one.
pub fn comment_radii(w: f32, h: f32, usual: f32, side: Side) -> Radii {
    let most = (w.min(h) / 2.0).max(0.0);
    let usual = usual.clamp(0.0, most);
    let cinched = CINCH.min(usual);
    match side {
        Side::Left => Radii { top_left: usual, top_right: usual, bottom_right: usual, bottom_left: cinched },
        Side::Right => Radii { top_left: usual, top_right: usual, bottom_right: cinched, bottom_left: usual },
    }
}

/// Which bottom corner of a bubble is pinched into a tail, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pinch {
    None,
    BottomLeft,
    BottomRight,
}

impl Pinch {
    /// The corner of a comment bubble on `side` of the page that faces away from it.
    pub fn away_from_page(side: Side) -> Pinch {
        match side {
            Side::Left => Pinch::BottomLeft,
            Side::Right => Pinch::BottomRight,
        }
    }
}

/// The outline of a bubble in a square from -1 to 1 in both directions, y
/// growing downward: a rounded square with a radius for each corner, in half
/// widths. All four at 1 is the unit circle. Pure maths for the glass.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}

impl Outline {
    pub const CIRCLE: Outline = Outline { top_left: 1.0, top_right: 1.0, bottom_right: 1.0, bottom_left: 1.0 };

    /// A circle of `half` points radius with the `pinch` corner drawn in to
    /// the radius of the cinch.
    pub fn new(pinch: Pinch, half: f32) -> Outline {
        let tail = (CINCH / half.max(1.0)).clamp(0.0, 1.0);
        match pinch {
            Pinch::None => Outline::CIRCLE,
            Pinch::BottomLeft => Outline { bottom_left: tail, ..Outline::CIRCLE },
            Pinch::BottomRight => Outline { bottom_right: tail, ..Outline::CIRCLE },
        }
    }

    pub fn is_circle(&self) -> bool {
        *self == Outline::CIRCLE
    }

    /// The signed distance to the edge: negative inside, zero on it.
    pub fn sd(&self, x: f32, y: f32) -> f32 {
        if self.is_circle() {
            return x.hypot(y) - 1.0;
        }
        let r = match (x < 0.0, y < 0.0) {
            (true, true) => self.top_left,
            (false, true) => self.top_right,
            (false, false) => self.bottom_right,
            (true, false) => self.bottom_left,
        };
        let (qx, qy) = (x.abs() - (1.0 - r), y.abs() - (1.0 - r));
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
    }

    /// How far the edge is from the middle along the unit direction `(dx, dy)`.
    pub fn reach(&self, dx: f32, dy: f32) -> f32 {
        if self.is_circle() {
            return 1.0;
        }
        let (mut near, mut far) = (0.0f32, 2.0f32);
        for _ in 0..24 {
            let mid = (near + far) / 2.0;
            if self.sd(dx * mid, dy * mid) < 0.0 {
                near = mid;
            } else {
                far = mid;
            }
        }
        (near + far) / 2.0
    }

    /// The distance from the middle in units of the way to the edge: zero in
    /// the middle and one on the edge, in every direction. For the circle it
    /// is the radius.
    pub fn rho(&self, x: f32, y: f32) -> f32 {
        let d = x.hypot(y);
        if self.is_circle() {
            return d;
        }
        if d < 1e-6 {
            return 0.0;
        }
        d / self.reach(x / d, y / d)
    }
}

/// The corner radii of a bubble of `w` by `h` points with the usual look: the
/// same radius on all four corners, never more than half of the shorter side.
pub fn plain_radii(w: f32, h: f32, usual: f32) -> Radii {
    let usual = usual.clamp(0.0, (w.min(h) / 2.0).max(0.0));
    Radii { top_left: usual, top_right: usual, bottom_right: usual, bottom_left: usual }
}

/// The height of the row with the buttons (Reply and Resolve, or Copy and Dismiss).
pub const CONTROL_H: f32 = 22.0;

/// The text field at the bottom of a comment while it is being written.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftLayout {
    /// The wrapped lines. One empty line when nothing is typed yet.
    pub lines: Vec<String>,
    /// The field is empty and shows its hint.
    pub placeholder: bool,
    /// Which line the caret is on and how far from the left of the text.
    pub caret_line: usize,
    pub caret_x: f32,
}

/// An open comment worked out once: its wrapped lines and its size.
#[derive(Clone, Debug, PartialEq)]
pub struct CommentLayout {
    pub width: f32,
    pub height: f32,
    pub body: Vec<String>,
    /// The lines of each reply, in the order they were written.
    pub replies: Vec<Vec<String>>,
    /// Set while a comment or a reply is being written, below the replies.
    pub draft: Option<DraftLayout>,
    /// The Reply and Resolve buttons, below everything else.
    pub controls: bool,
    /// The height of the text blocks and the gaps between them, without padding.
    pub content_h: f32,
}

impl CommentLayout {
    /// A comment with its replies and nothing else. An empty body is left out.
    pub fn new(body: Vec<String>, replies: Vec<Vec<String>>) -> Self {
        CommentLayout { width: WIDTH, height: 0.0, body, replies, draft: None, controls: false, content_h: 0.0 }.sized()
    }

    pub fn with_draft(mut self, draft: DraftLayout) -> Self {
        self.draft = Some(draft);
        self.sized()
    }

    pub fn with_controls(mut self) -> Self {
        self.controls = true;
        self.sized()
    }

    /// Lines make the height, a gap goes between neighbouring blocks, and the
    /// buttons have a row of their own.
    fn sized(mut self) -> Self {
        let lines = self.body.len() + self.replies.iter().map(Vec::len).sum::<usize>() + self.draft.as_ref().map_or(0, |d| d.lines.len());
        let blocks = usize::from(!self.body.is_empty())
            + self.replies.len()
            + usize::from(self.draft.is_some())
            + usize::from(self.controls);
        let gaps = blocks.saturating_sub(1);
        let controls = if self.controls { CONTROL_H } else { 0.0 };
        self.height = 2.0 * PAD + lines as f32 * LINE + gaps as f32 * GAP + controls;
        let content_blocks = blocks - usize::from(self.controls);
        self.content_h = lines as f32 * LINE + content_blocks.saturating_sub(1) as f32 * GAP;
        self
    }

    /// The bubble's size when it may be no taller than `max_h`. The buttons
    /// always stay inside. Text that does not fit is shown a whole number of
    /// lines tall and moved up so the line being written stays in view.
    pub fn fit(&self, max_h: f32) -> Fit {
        let controls = if self.controls { CONTROL_H + if self.content_h > 0.0 { GAP } else { 0.0 } } else { 0.0 };
        let chrome = 2.0 * PAD + controls;
        let avail = max_h - chrome;
        if self.content_h <= avail {
            return Fit { height: self.height, body_h: self.content_h, offset: 0.0 };
        }
        // Whole lines when at least one fits. Otherwise what is left, never
        // more than max_h; only when there is no room even for the padding and
        // the buttons does the bubble take its minimal height, one line.
        let whole = (avail / LINE).floor() * LINE;
        let body_h = if whole >= LINE { whole } else if avail >= 0.0 { avail } else { LINE };
        let mut offset = 0.0;
        if let Some(d) = &self.draft {
            let top = self.content_h - d.lines.len() as f32 * LINE;
            let caret_bottom = top + (d.caret_line + 1) as f32 * LINE;
            offset = (caret_bottom - body_h).clamp(0.0, self.content_h - body_h);
        }
        Fit { height: chrome + body_h, body_h, offset }
    }
}

/// Where the text of a comment is scrolled to (how far down, never negative)
/// after a redraw. The user's own scrolling is left alone unless the content
/// just changed (a reply or draft was added, or the draft was edited), and
/// then the text moves only as far as needed to show the caret line, so the
/// top line is never pushed out of view when the caret is near the top.
pub fn scroll_for_caret(current: f32, caret_top: f32, caret_bottom: f32, body_h: f32, content_h: f32, changed: bool) -> f32 {
    let furthest = (content_h - body_h).max(0.0);
    let current = current.clamp(0.0, furthest);
    if !changed {
        return current;
    }
    if caret_top < current {
        caret_top.clamp(0.0, furthest)
    } else if caret_bottom > current + body_h {
        (caret_bottom - body_h).clamp(0.0, furthest)
    } else {
        current
    }
}

/// Splits what is typed into lines no wider than `max_w`, as byte ranges that
/// follow each other with nothing left out, so the caret can be found in them.
/// A line breaks after the spaces that end a word, and a word that is wider
/// than a line is cut between characters. `width` measures a piece of text,
/// and spaces at the end of a line are not counted.
pub fn wrap_draft(text: &str, max_w: f32, width: &dyn Fn(&str) -> f32) -> Vec<std::ops::Range<usize>> {
    let bytes = text.as_bytes();
    let mut words = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i] != b' ' {
            i += 1;
        }
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        words.push((start, i));
    }
    let mut lines = Vec::new();
    let (mut start, mut end) = (0, 0);
    for (word_start, word_end) in words {
        let shown_end = word_start + text[word_start..word_end].trim_end_matches(' ').len();
        if width(&text[start..shown_end]) <= max_w {
            end = word_end;
            continue;
        }
        if end > start {
            lines.push(start..end);
            start = word_start;
            if width(&text[start..shown_end]) <= max_w {
                end = word_end;
                continue;
            }
        }
        // The word is wider than a line on its own.
        let mut piece = start;
        for (offset, c) in text[word_start..shown_end].char_indices() {
            let at = word_start + offset;
            if at > piece && width(&text[piece..at + c.len_utf8()]) > max_w {
                lines.push(piece..at);
                piece = at;
            }
        }
        start = piece;
        end = word_end;
    }
    lines.push(start..text.len());
    lines
}

/// The line the caret is on and its distance from the left of that line. A
/// caret where a line wraps belongs to the line that follows.
pub fn caret_position(text: &str, lines: &[std::ops::Range<usize>], caret: usize, width: &dyn Fn(&str) -> f32) -> (usize, f32) {
    let caret = caret.min(text.len());
    let line = lines.iter().position(|r| caret < r.end).unwrap_or(lines.len().saturating_sub(1));
    let from = lines.get(line).map_or(0, |r| r.start).min(caret);
    (line, width(&text[from..caret]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cinched_corner_is_the_bottom_one_away_from_the_page() {
        let l = comment_radii(220.0, 90.0, 10.0, Side::Left);
        assert_eq!((l.bottom_left, l.bottom_right), (CINCH, 10.0));
        let r = comment_radii(220.0, 90.0, 10.0, Side::Right);
        assert_eq!((r.bottom_right, r.bottom_left), (CINCH, 10.0));
        assert_eq!((r.top_left, r.top_right), (10.0, 10.0));
        assert_eq!(Pinch::away_from_page(Side::Left), Pinch::BottomLeft);
        assert_eq!(Pinch::away_from_page(Side::Right), Pinch::BottomRight);
    }

    #[test]
    fn a_circle_outline_is_the_unit_circle() {
        let o = Outline::new(Pinch::None, 20.0);
        assert!(o.is_circle());
        for (x, y) in [(0.0, 0.0), (0.5, -0.3), (1.2, 0.4), (-0.7, 0.7)] {
            assert_eq!(o.sd(x, y), x.hypot(y) - 1.0);
            assert_eq!(o.rho(x, y), x.hypot(y));
        }
    }

    #[test]
    fn the_tail_is_on_the_correct_side() {
        let left = Outline::new(Pinch::BottomLeft, 20.0);
        let right = Outline::new(Pinch::BottomRight, 20.0);
        // Inside the square corner, outside the circle.
        assert!(left.sd(-0.9, 0.9) < 0.0 && left.sd(0.9, 0.9) > 0.0);
        assert!(right.sd(0.9, 0.9) < 0.0 && right.sd(-0.9, 0.9) > 0.0);
        // The other corners stay round.
        assert!(left.sd(0.9, -0.9) > 0.0 && left.sd(-0.9, -0.9) > 0.0);
        // The tail is mirrored.
        for (x, y) in [(-0.9, 0.9), (0.3, 0.6), (-0.2, -0.8)] {
            assert!((left.sd(x, y) - right.sd(-x, y)).abs() < 1e-6);
        }
    }

    #[test]
    fn the_edge_of_a_pinched_outline_is_continuous_and_stays_in_the_square() {
        let o = Outline::new(Pinch::BottomLeft, 20.0);
        let mut last = o.reach(1.0, 0.0);
        for i in 1..=720 {
            let a = i as f32 * std::f32::consts::TAU / 720.0;
            let r = o.reach(a.cos(), a.sin());
            assert!((1.0 - 1e-3..=1.35).contains(&r), "reach {r} at {i}");
            assert!((r - last).abs() < 0.02, "edge jumps at {i}");
            last = r;
            assert!(o.sd(a.cos() * r, a.sin() * r).abs() < 1e-3);
        }
        // The tail reaches farthest toward the corner.
        let diag = std::f32::consts::FRAC_1_SQRT_2;
        assert!(o.reach(-diag, diag) > 1.25);
    }

    #[test]
    fn rho_is_zero_in_the_middle_and_one_on_the_edge() {
        let o = Outline::new(Pinch::BottomRight, 20.0);
        assert_eq!(o.rho(0.0, 0.0), 0.0);
        let r = o.reach(0.6, 0.8);
        assert!((o.rho(0.6 * r, 0.8 * r) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn only_the_bottom_left_corner_is_cinched() {
        let r = comment_radii(40.0, 40.0, 20.0, Side::Left);
        assert_eq!((r.top_left, r.top_right, r.bottom_right), (20.0, 20.0, 20.0));
        assert_eq!(r.bottom_left, CINCH);
        let r = comment_radii(220.0, 90.0, 10.0, Side::Left);
        assert_eq!((r.top_left, r.top_right, r.bottom_right, r.bottom_left), (10.0, 10.0, 10.0, CINCH));
    }

    #[test]
    fn a_plain_bubble_has_the_same_radius_on_every_corner() {
        let r = plain_radii(220.0, 100.0, 14.0);
        assert_eq!([r.top_left, r.top_right, r.bottom_right, r.bottom_left], [14.0; 4]);
        let small = plain_radii(40.0, 40.0, 20.0);
        assert_eq!(small.bottom_left, 20.0);
        assert_eq!(plain_radii(10.0, 100.0, 14.0).bottom_left, 5.0);
        assert_ne!(plain_radii(220.0, 100.0, 14.0).bottom_left, comment_radii(220.0, 100.0, 14.0, Side::Left).bottom_left);
    }

    #[test]
    fn the_tail_is_soft_and_never_pointy() {
        assert!(CINCH >= 2.0);
        for usual in [4.0, 6.0, 10.0, 20.0] {
            let r = comment_radii(100.0, 100.0, usual, Side::Left);
            assert!(r.bottom_left >= 2.0, "radius {usual} gave a point");
        }
    }

    #[test]
    fn a_cinch_is_never_larger_than_the_usual_radius() {
        let r = comment_radii(100.0, 100.0, 3.0, Side::Left);
        assert_eq!(r.bottom_left, 3.0);
        assert_eq!(comment_radii(100.0, 100.0, 0.0, Side::Left).bottom_left, 0.0);
    }

    #[test]
    fn radii_stay_within_half_of_the_shorter_side() {
        let r = comment_radii(40.0, 10.0, 20.0, Side::Left);
        assert_eq!(r.top_left, 5.0);
        assert!(r.bottom_left <= 5.0);
        let r = comment_radii(-3.0, 10.0, 20.0, Side::Left);
        assert_eq!(r.top_left, 0.0);
    }

    #[test]
    fn the_layout_height_counts_lines_padding_and_gaps() {
        let l = CommentLayout::new(vec!["a".into(), "b".into()], vec![vec!["c".into()], vec!["d".into(), "e".into()]]);
        assert_eq!(l.height, 2.0 * PAD + 5.0 * LINE + 2.0 * GAP);
        assert_eq!(l.width, WIDTH);
        let alone = CommentLayout::new(vec!["a".into()], Vec::new());
        assert_eq!(alone.height, 2.0 * PAD + LINE);
    }

    #[test]
    fn the_text_fits_inside_the_padding() {
        assert_eq!(text_width() + 2.0 * PAD, WIDTH);
    }

    fn mono(s: &str) -> f32 {
        s.chars().count() as f32 * 10.0
    }

    fn pieces(text: &str, max_w: f32) -> Vec<&str> {
        wrap_draft(text, max_w, &mono).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn a_draft_wraps_at_words_and_keeps_every_character() {
        assert_eq!(pieces("", 100.0), vec![""]);
        assert_eq!(pieces("one two", 100.0), vec!["one two"]);
        assert_eq!(pieces("one two three", 80.0), vec!["one two ", "three"]);
        let text = "  one   two  three ";
        let all: String = pieces(text, 70.0).concat();
        assert_eq!(all, text);
    }

    #[test]
    fn a_draft_word_wider_than_a_line_is_cut_between_characters() {
        assert_eq!(pieces("abcdefghij", 40.0), vec!["abcd", "efgh", "ij"]);
        assert_eq!(pieces("a abcdefghij", 40.0), vec!["a ", "abcd", "efgh", "ij"]);
        assert_eq!(pieces("a\u{e9}\u{e9}\u{e9}\u{e9}", 30.0), vec!["a\u{e9}\u{e9}", "\u{e9}\u{e9}"]);
    }

    #[test]
    fn draft_lines_follow_each_other_without_gaps() {
        for text in ["", "a", "hello there world", "supercalifragilistic word", "x  y   z    "] {
            let lines = wrap_draft(text, 50.0, &mono);
            assert_eq!(lines[0].start, 0);
            assert_eq!(lines.last().unwrap().end, text.len());
            for pair in lines.windows(2) {
                assert_eq!(pair[0].end, pair[1].start, "{text:?}");
            }
        }
    }

    #[test]
    fn the_caret_is_found_by_line_and_distance() {
        let text = "one two three";
        let lines = wrap_draft(text, 80.0, &mono);
        assert_eq!(caret_position(text, &lines, 0, &mono), (0, 0.0));
        assert_eq!(caret_position(text, &lines, 3, &mono), (0, 30.0));
        // At the wrap the caret is at the start of the next line.
        assert_eq!(caret_position(text, &lines, 8, &mono), (1, 0.0));
        assert_eq!(caret_position(text, &lines, text.len(), &mono), (1, 50.0));
        assert_eq!(caret_position("", &wrap_draft("", 80.0, &mono), 0, &mono), (0, 0.0));
    }

    #[test]
    fn a_draft_adds_its_lines_and_a_gap_to_the_height() {
        let draft = DraftLayout { lines: vec![String::new(), String::new()], placeholder: false, caret_line: 1, caret_x: 0.0 };
        let reply = CommentLayout::new(vec!["a".into()], Vec::new()).with_draft(draft.clone());
        assert_eq!(reply.height, 2.0 * PAD + 3.0 * LINE + GAP);
        // A new comment has no body yet, so there is no gap above the field.
        let fresh = CommentLayout::new(Vec::new(), Vec::new()).with_draft(draft);
        assert_eq!(fresh.height, 2.0 * PAD + 2.0 * LINE);
    }

    #[test]
    fn a_short_comment_keeps_its_natural_height() {
        let l = CommentLayout::new(vec!["a".into()], vec![vec!["b".into()]]).with_controls();
        let f = l.fit(MAX_HEIGHT);
        assert_eq!(f.height, l.height);
        assert_eq!(f.body_h, l.content_h);
        assert_eq!(f.offset, 0.0);
    }

    #[test]
    fn a_long_comment_stops_at_the_maximum_with_the_buttons_inside() {
        let lines: Vec<String> = (0..40).map(|i| i.to_string()).collect();
        let l = CommentLayout::new(lines, vec![vec!["r".into()]]).with_controls();
        let f = l.fit(MAX_HEIGHT);
        assert!(f.height <= MAX_HEIGHT && f.height > MAX_HEIGHT - LINE);
        assert_eq!(f.height, 2.0 * PAD + f.body_h + GAP + CONTROL_H);
        assert_eq!(f.body_h % LINE, 0.0);
        assert_eq!(f.offset, 0.0);
        // Even a tiny maximum leaves one line and the buttons.
        let tiny = l.fit(10.0);
        assert_eq!(tiny.body_h, LINE);
        assert_eq!(tiny.height, 2.0 * PAD + LINE + GAP + CONTROL_H);
        // A maximum with room for the padding and buttons but less than a line is kept.
        let chrome = 2.0 * PAD + GAP + CONTROL_H;
        for room in [0.0, 5.0, LINE - 1.0] {
            let f = l.fit(chrome + room);
            assert!(f.height <= chrome + room + 0.001, "{room}: {f:?}");
            assert_eq!(f.body_h, room);
        }
    }

    #[test]
    fn scrolling_by_hand_is_kept_unless_the_content_changed() {
        // The user scrolled up to the top while the caret is at the bottom.
        assert_eq!(scroll_for_caret(0.0, 300.0, 320.0, 100.0, 330.0, false), 0.0);
        assert_eq!(scroll_for_caret(75.0, 300.0, 320.0, 100.0, 330.0, false), 75.0);
        // An offset past the end is brought back.
        assert_eq!(scroll_for_caret(500.0, 0.0, 20.0, 100.0, 330.0, false), 230.0);
    }

    #[test]
    fn a_change_scrolls_only_as_far_as_the_caret_needs() {
        // Caret in view: nothing moves.
        assert_eq!(scroll_for_caret(50.0, 100.0, 120.0, 100.0, 330.0, true), 50.0);
        // Caret below the view: its bottom meets the bottom of the area.
        assert_eq!(scroll_for_caret(0.0, 300.0, 320.0, 100.0, 330.0, true), 220.0);
        // Caret above the view: its top meets the top of the area.
        assert_eq!(scroll_for_caret(200.0, 40.0, 60.0, 100.0, 330.0, true), 40.0);
    }

    #[test]
    fn the_top_line_is_never_pushed_out_of_view() {
        assert_eq!(scroll_for_caret(0.0, 0.0, 20.0, 100.0, 330.0, true), 0.0);
        assert_eq!(scroll_for_caret(0.0, 0.0, 20.0, 100.0, 330.0, false), 0.0);
        // Content that fits does not scroll at all.
        assert_eq!(scroll_for_caret(10.0, 0.0, 20.0, 100.0, 80.0, true), 0.0);
    }

    #[test]
    fn a_long_draft_scrolls_to_keep_the_caret_line_in_view() {
        let lines = |n: usize| vec![String::new(); n];
        let draft = |caret_line| DraftLayout { lines: lines(30), placeholder: false, caret_line, caret_x: 0.0 };
        let at_end = CommentLayout::new(Vec::new(), Vec::new()).with_draft(draft(29));
        let f = at_end.fit(MAX_HEIGHT);
        assert_eq!(f.height, 2.0 * PAD + f.body_h);
        assert_eq!(f.offset, at_end.content_h - f.body_h);
        let at_start = CommentLayout::new(Vec::new(), Vec::new()).with_draft(draft(0));
        assert_eq!(at_start.fit(MAX_HEIGHT).offset, 0.0);
        let middle = CommentLayout::new(Vec::new(), Vec::new()).with_draft(draft(20));
        let f = middle.fit(MAX_HEIGHT);
        assert!(f.offset <= 20.0 * LINE && 21.0 * LINE <= f.offset + f.body_h);
    }

    #[test]
    fn wrapped_lines_are_narrower_than_the_text_area() {
        assert!(wrap_width() < text_width());
    }

    #[test]
    fn the_buttons_add_a_row_and_a_gap() {
        let l = CommentLayout::new(vec!["a".into()], vec![vec!["b".into()]]).with_controls();
        assert_eq!(l.height, 2.0 * PAD + 2.0 * LINE + 2.0 * GAP + CONTROL_H);
        assert!(l.controls && l.draft.is_none());
    }
}
