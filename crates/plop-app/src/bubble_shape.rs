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

/// The height of the row with the Reply and Resolve buttons.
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
}

impl CommentLayout {
    /// A comment with its replies and nothing else. An empty body is left out.
    pub fn new(body: Vec<String>, replies: Vec<Vec<String>>) -> Self {
        CommentLayout { width: WIDTH, height: 0.0, body, replies, draft: None, controls: false }.sized()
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
        self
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
    fn the_buttons_add_a_row_and_a_gap() {
        let l = CommentLayout::new(vec!["a".into()], vec![vec!["b".into()]]).with_controls();
        assert_eq!(l.height, 2.0 * PAD + 2.0 * LINE + 2.0 * GAP + CONTROL_H);
        assert!(l.controls && l.draft.is_none());
    }
}
