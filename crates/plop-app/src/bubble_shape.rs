//! The shape and size of a comment bubble. Pure numbers with no window code.
//! A comment bubble has the usual bubble radius on three corners and a
//! cinched bottom left corner: a small tight radius, so the bubble tapers to
//! a soft little tail like a chat bubble, without coming to a point.

/// The radius of the cinched corner, in points.
pub const CINCH: f32 = 4.0;

/// The width of an open comment, the space around its text, the height of one
/// line, the size of the text and the space between the comment and each reply.
pub const WIDTH: f32 = 220.0;
pub const PAD: f32 = 12.0;
pub const LINE: f32 = 16.0;
pub const TEXT_PT: f32 = 12.0;
pub const GAP: f32 = 8.0;

/// The width the text may use.
pub fn text_width() -> f32 {
    WIDTH - 2.0 * PAD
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
/// the bottom left one is never larger than the usual one.
pub fn comment_radii(w: f32, h: f32, usual: f32) -> Radii {
    let most = (w.min(h) / 2.0).max(0.0);
    let usual = usual.clamp(0.0, most);
    Radii { top_left: usual, top_right: usual, bottom_right: usual, bottom_left: CINCH.min(usual) }
}

/// An open comment worked out once: its wrapped lines and its size.
#[derive(Clone, Debug, PartialEq)]
pub struct CommentLayout {
    pub width: f32,
    pub height: f32,
    pub body: Vec<String>,
    /// The lines of each reply, in the order they were written.
    pub replies: Vec<Vec<String>>,
}

impl CommentLayout {
    pub fn new(body: Vec<String>, replies: Vec<Vec<String>>) -> Self {
        let lines = body.len() + replies.iter().map(Vec::len).sum::<usize>();
        let gaps = replies.len();
        let height = 2.0 * PAD + lines as f32 * LINE + gaps as f32 * GAP;
        CommentLayout { width: WIDTH, height, body, replies }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_bottom_left_corner_is_cinched() {
        let r = comment_radii(40.0, 40.0, 20.0);
        assert_eq!((r.top_left, r.top_right, r.bottom_right), (20.0, 20.0, 20.0));
        assert_eq!(r.bottom_left, CINCH);
        let r = comment_radii(220.0, 90.0, 10.0);
        assert_eq!((r.top_left, r.top_right, r.bottom_right, r.bottom_left), (10.0, 10.0, 10.0, CINCH));
    }

    #[test]
    fn the_tail_is_soft_and_never_pointy() {
        assert!(CINCH >= 2.0);
        for usual in [4.0, 6.0, 10.0, 20.0] {
            let r = comment_radii(100.0, 100.0, usual);
            assert!(r.bottom_left >= 2.0, "radius {usual} gave a point");
        }
    }

    #[test]
    fn a_cinch_is_never_larger_than_the_usual_radius() {
        let r = comment_radii(100.0, 100.0, 3.0);
        assert_eq!(r.bottom_left, 3.0);
        assert_eq!(comment_radii(100.0, 100.0, 0.0).bottom_left, 0.0);
    }

    #[test]
    fn radii_stay_within_half_of_the_shorter_side() {
        let r = comment_radii(40.0, 10.0, 20.0);
        assert_eq!(r.top_left, 5.0);
        assert!(r.bottom_left <= 5.0);
        let r = comment_radii(-3.0, 10.0, 20.0);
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
}
