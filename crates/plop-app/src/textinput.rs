//! The shared logic of the app's small text fields: the comment bubble's
//! field and the Find and Replace boxes. It is pure: text, a selection and,
//! for wrapped text, the byte ranges of the lines. Nothing here knows about
//! the screen. Where pixels matter, the caller passes `measure`, the width of
//! a piece of text as it is painted, so the caret, the mouse and the paint
//! always agree.
//!
//! Offsets are bytes on character boundaries. Moving and deleting by
//! "character" works on whole grapheme clusters, so an emoji or a letter with
//! its accents is one step.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

/// The width of a piece of text as it is painted.
pub type Measure<'a> = &'a dyn Fn(&str) -> f32;

/// A selection: where it started (`anchor`) and where the caret is (`head`).
/// The head can be before the anchor. Equal ends are a plain caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: usize,
    pub head: usize,
}

impl Selection {
    pub fn caret(at: usize) -> Self {
        Selection { anchor: at, head: at }
    }

    pub fn of(range: Range<usize>) -> Self {
        Selection { anchor: range.start, head: range.end }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_caret(&self) -> bool {
        self.anchor == self.head
    }

    /// Both ends moved onto character boundaries inside `text`.
    pub fn fit(self, text: &str) -> Self {
        Selection { anchor: floor_boundary(text, self.anchor), head: floor_boundary(text, self.head) }
    }
}

/// The closest character boundary at or before `at`, inside the text.
pub fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The start of the grapheme before `at`, or 0.
pub fn prev_boundary(text: &str, at: usize) -> usize {
    let at = floor_boundary(text, at);
    text.grapheme_indices(true).take_while(|(i, _)| *i < at).last().map_or(0, |(i, _)| i)
}

/// The end of the grapheme at `at`, or the end of the text.
pub fn next_boundary(text: &str, at: usize) -> usize {
    let at = floor_boundary(text, at);
    text.grapheme_indices(true).find(|(i, g)| i + g.len() > at).map_or(text.len(), |(i, g)| i + g.len())
}

/// The start of the word before `at`: skips spaces and punctuation going
/// left, then the word itself. 0 when there is none.
pub fn word_before(text: &str, at: usize) -> usize {
    text.split_word_bound_indices()
        .filter(|(i, seg)| *i < at && seg.chars().any(char::is_alphanumeric))
        .last()
        .map_or(0, |(i, _)| i)
}

/// The end of the word after `at`, or the end of the text when there is none.
pub fn word_after(text: &str, at: usize) -> usize {
    text.split_word_bound_indices()
        .find(|(i, seg)| i + seg.len() > at && seg.chars().any(char::is_alphanumeric))
        .map_or(text.len(), |(i, seg)| i + seg.len())
}

/// The word containing byte offset `at` (or ending there), otherwise the run
/// of spaces or punctuation around it, otherwise a caret.
pub fn word_range(text: &str, at: usize) -> Range<usize> {
    let at = at.min(text.len());
    text.split_word_bound_indices()
        .find(|(i, seg)| *i <= at && at < i + seg.len())
        .or_else(|| text.split_word_bound_indices().last())
        .map_or(at..at, |(i, seg)| i..i + seg.len())
}

/// The paragraph around `at`: between the line breaks, which is the whole
/// text for a field that takes one line.
pub fn paragraph_range(text: &str, at: usize) -> Range<usize> {
    let at = floor_boundary(text, at);
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    start..end
}

/// The lines to use: `lines`, or the whole text as one line when there are none.
fn lines_or_whole(text: &str, lines: &[Range<usize>]) -> Vec<Range<usize>> {
    if lines.is_empty() {
        vec![0..text.len()]
    } else {
        lines.to_vec()
    }
}

/// The line `at` is on. A position where a line wraps belongs to the line
/// that follows, and the end of the text to the last line.
pub fn line_index(lines: &[Range<usize>], at: usize) -> usize {
    lines.iter().position(|r| at < r.end).unwrap_or(lines.len().saturating_sub(1))
}

/// The start of the line `at` is on.
pub fn line_start(text: &str, lines: &[Range<usize>], at: usize) -> usize {
    let lines = lines_or_whole(text, lines);
    lines[line_index(&lines, at)].start
}

/// Where the caret goes for "end of line": the end of the line without the
/// spaces it wrapped after, so the caret stays on that line.
pub fn line_end(text: &str, lines: &[Range<usize>], at: usize) -> usize {
    let lines = lines_or_whole(text, lines);
    let i = line_index(&lines, at);
    let r = &lines[i];
    if i + 1 == lines.len() {
        r.end
    } else {
        r.start + text[r.clone()].trim_end_matches(' ').len()
    }
}

/// The boundary in a line closest to `x`, measured from the start of the
/// line. A line that wraps stops before its trailing spaces, since a caret
/// after them would be drawn on the next line.
pub fn offset_in_line(text: &str, line: Range<usize>, last: bool, x: f32, measure: Measure) -> usize {
    let end = if last { line.end } else { line.start + text[line.clone()].trim_end_matches(' ').len() };
    let mut best = (line.start, (x - 0.0).abs());
    if x <= 0.0 {
        return line.start;
    }
    for (i, g) in text[line.start..end].grapheme_indices(true) {
        let at = line.start + i + g.len();
        let w = measure(&text[line.start..at]);
        let gap = (x - w).abs();
        if gap < best.1 {
            best = (at, gap);
        }
        if w > x {
            break;
        }
    }
    best.0
}

/// The offset nearest a point, with the text's top left corner as the origin.
/// Above the first line is its start, and below the last is the end.
pub fn offset_at_point(text: &str, lines: &[Range<usize>], x: f32, y: f32, line_h: f32, measure: Measure) -> usize {
    let lines = lines_or_whole(text, lines);
    let i = if y <= 0.0 { 0 } else { ((y / line_h) as usize).min(lines.len() - 1) };
    offset_in_line(text, lines[i].clone(), i + 1 == lines.len(), x, measure)
}

/// Where an offset is drawn: how far from the left, and the top of its line.
pub fn point_of_offset(text: &str, lines: &[Range<usize>], at: usize, line_h: f32, measure: Measure) -> (f32, f32) {
    let lines = lines_or_whole(text, lines);
    let at = floor_boundary(text, at);
    let i = line_index(&lines, at);
    let from = lines[i].start.min(at);
    (measure(&text[from..at]), i as f32 * line_h)
}

/// The pieces of a selection to paint, one per line it touches: the line, and
/// how far from the left of the line the piece starts and ends.
pub fn selection_rects(text: &str, lines: &[Range<usize>], sel: Range<usize>, measure: Measure) -> Vec<(usize, f32, f32)> {
    let lines = lines_or_whole(text, lines);
    let (a, b) = (floor_boundary(text, sel.start), floor_boundary(text, sel.end));
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let (from, to) = (a.max(line.start), b.min(line.end));
        if from < to {
            out.push((i, measure(&text[line.start..from]), measure(&text[line.start..to])));
        }
    }
    out
}

/// Splits what is typed into lines no wider than `max_w`, as byte ranges that
/// follow each other with nothing left out. A line breaks after the spaces
/// that end a word, and a word that is wider than a line is cut between
/// characters. Spaces at the end of a line are not counted in its width.
pub fn wrap_lines(text: &str, max_w: f32, width: Measure) -> Vec<Range<usize>> {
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
        for (offset, g) in text[word_start..shown_end].grapheme_indices(true) {
            let at = word_start + offset;
            if at > piece && width(&text[piece..at + g.len()]) > max_w {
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

/// A way to move the caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Up,
    Down,
    Start,
    End,
}

/// The selection after a motion. Without `extend` the selection becomes a
/// caret, and Left or Right on a selection only collapse it to that side.
/// With `extend` the anchor stays. Up and Down use `x`, the distance from the
/// left the caret should keep, which the caller passes back for a run of
/// them; it is worked out from the caret when it is `None`. `lines` and
/// `measure` matter only for the line motions.
pub fn move_selection(
    text: &str,
    lines: &[Range<usize>],
    sel: Selection,
    motion: Motion,
    extend: bool,
    measure: Measure,
) -> Selection {
    let sel = sel.fit(text);
    let lines = lines_or_whole(text, &lines);
    let head = sel.head;
    if !extend && !sel.is_caret() {
        match motion {
            Motion::Left => return Selection::caret(sel.range().start),
            Motion::Right => return Selection::caret(sel.range().end),
            _ => {}
        }
    }
    let to = match motion {
        Motion::Left => prev_boundary(text, head),
        Motion::Right => next_boundary(text, head),
        Motion::WordLeft => word_before(text, head),
        Motion::WordRight => word_after(text, head),
        Motion::LineStart => line_start(text, &lines, head),
        Motion::LineEnd => line_end(text, &lines, head),
        Motion::Start => 0,
        Motion::End => text.len(),
        Motion::Up | Motion::Down => {
            let i = line_index(&lines, head);
            let x = measure(&text[lines[i].start.min(head)..head]);
            if motion == Motion::Up {
                match i.checked_sub(1) {
                    Some(t) => offset_in_line(text, lines[t].clone(), false, x, measure),
                    None => 0,
                }
            } else if i + 1 < lines.len() {
                offset_in_line(text, lines[i + 1].clone(), i + 2 == lines.len(), x, measure)
            } else {
                text.len()
            }
        }
    };
    Selection { anchor: if extend { sel.anchor } else { to }, head: to }
}

/// The selection a mouse press makes: a caret at `at` (or, with `extend`, the
/// old anchor to `at`), the word there for a double click, the paragraph for
/// a triple click.
pub fn click(text: &str, sel: Selection, at: usize, clicks: usize, extend: bool) -> Selection {
    let at = floor_boundary(text, at);
    match clicks {
        0 | 1 if extend => Selection { anchor: floor_boundary(text, sel.anchor), head: at },
        0 | 1 => Selection::caret(at),
        2 => Selection::of(word_range(text, at)),
        _ => Selection::of(paragraph_range(text, at)),
    }
}

/// The selection while the button is held and the pointer is at `at`. `origin`
/// is what the press selected. A single click drags a plain selection, and a
/// double or triple click grows it by whole words or paragraphs.
pub fn drag(text: &str, origin: Range<usize>, at: usize, clicks: usize) -> Selection {
    let at = floor_boundary(text, at);
    let unit = match clicks {
        0 | 1 => at..at,
        2 => word_range(text, at),
        _ => paragraph_range(text, at),
    };
    if unit.start < origin.start {
        Selection { anchor: origin.end, head: unit.start }
    } else {
        Selection { anchor: origin.start, head: unit.end.max(origin.end) }
    }
}

/// How far a delete reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Char,
    Word,
    Line,
}

/// What Backspace removes: the selection, or the unit before the caret. For
/// Line, a caret already at the start of a line takes the line before it.
pub fn delete_back_range(text: &str, lines: &[Range<usize>], sel: Selection, unit: Unit) -> Range<usize> {
    let sel = sel.fit(text);
    if !sel.is_caret() {
        return sel.range();
    }
    let head = sel.head;
    let from = match unit {
        Unit::Char => prev_boundary(text, head),
        Unit::Word => word_before(text, head),
        Unit::Line => {
            let lines = lines_or_whole(text, lines);
            let i = line_index(&lines, head);
            let start = lines[i].start;
            if start == head && i > 0 {
                lines[i - 1].start
            } else {
                start
            }
        }
    };
    from..head
}

/// What Delete removes: the selection, or the unit after the caret.
pub fn delete_forward_range(text: &str, lines: &[Range<usize>], sel: Selection, unit: Unit) -> Range<usize> {
    let sel = sel.fit(text);
    if !sel.is_caret() {
        return sel.range();
    }
    let head = sel.head;
    let to = match unit {
        Unit::Char => next_boundary(text, head),
        Unit::Word => word_after(text, head),
        Unit::Line => {
            let end = line_end(text, lines, head);
            if end > head {
                end
            } else {
                next_boundary(text, head)
            }
        }
    };
    head..to
}

/// Replaces `range` and returns the caret after the new text.
pub fn replace(text: &mut String, range: Range<usize>, with: &str) -> Selection {
    let start = floor_boundary(text, range.start);
    let end = floor_boundary(text, range.end).max(start);
    text.replace_range(start..end, with);
    Selection::caret(start + with.len())
}

/// For one line: line breaks and tabs become spaces and other control
/// characters are dropped.
pub fn single_line(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// For several lines: line breaks are kept as "\n", tabs become spaces and
/// other control characters are dropped.
pub fn multi_line(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' => Some('\n'),
            '\t' => Some(' '),
            '\n' => Some('\n'),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// The text Copy puts on the clipboard, or None for a caret.
pub fn copied(text: &str, sel: Selection) -> Option<String> {
    let r = sel.fit(text).range();
    (!r.is_empty()).then(|| text[r].to_string())
}

/// Cuts the selection out. Returns the cut text, or None for a caret, and the
/// caret.
pub fn cut(text: &mut String, sel: Selection) -> (Option<String>, Selection) {
    let Some(taken) = copied(text, sel) else { return (None, sel.fit(text)) };
    let at = replace(text, sel.fit(text).range(), "");
    (Some(taken), at)
}

/// Pastes plain text over the selection, and returns the caret after it.
pub fn paste(text: &mut String, sel: Selection, clip: &str, one_line: bool) -> Selection {
    let clean = if one_line { single_line(clip) } else { multi_line(clip) };
    replace(text, sel.fit(text).range(), &clean)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ten pixels for every character, wide ones included.
    fn mono(s: &str) -> f32 {
        s.chars().count() as f32 * 10.0
    }

    const E_ACUTE: &str = "e\u{301}";
    const FAMILY: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";

    #[test]
    fn boundaries_step_over_whole_characters() {
        let t = format!("a\u{e9}{E_ACUTE}{FAMILY}z");
        let mut at = 0;
        let mut seen = vec![0];
        loop {
            let n = next_boundary(&t, at);
            if n == at {
                break;
            }
            seen.push(n);
            at = n;
        }
        assert_eq!(seen, vec![0, 1, 3, 3 + E_ACUTE.len(), 3 + E_ACUTE.len() + FAMILY.len(), t.len()]);
        for w in seen.windows(2).rev() {
            assert_eq!(prev_boundary(&t, w[1]), w[0]);
        }
        assert_eq!(prev_boundary(&t, 0), 0);
        assert_eq!(next_boundary("", 0), 0);
        // A position inside a cluster moves out of it.
        assert_eq!(next_boundary(E_ACUTE, 1), E_ACUTE.len());
        assert_eq!(prev_boundary(E_ACUTE, 1), 0);
    }

    #[test]
    fn floor_boundary_stays_inside_the_text() {
        assert_eq!(floor_boundary("a\u{e9}", 2), 1);
        assert_eq!(floor_boundary("abc", 99), 3);
        assert_eq!(floor_boundary("", 5), 0);
    }

    #[test]
    fn words_skip_spaces_and_punctuation() {
        let t = "one, two  three";
        assert_eq!(word_before(t, t.len()), 10);
        assert_eq!(word_before(t, 10), 5);
        assert_eq!(word_before(t, 3), 0);
        assert_eq!(word_after(t, 0), 3);
        assert_eq!(word_after(t, 3), 8);
        assert_eq!(word_after(t, 8), t.len());
        assert_eq!(word_before("", 0), 0);
        assert_eq!(word_after("", 0), 0);
    }

    #[test]
    fn words_with_accents_and_emoji() {
        let t = "caf\u{e9} \u{1f600} na\u{ef}ve";
        assert_eq!(word_after(t, 0), 5);
        assert_eq!(word_before(t, t.len()), t.len() - "na\u{ef}ve".len());
        assert_eq!(word_range(t, 1), 0..5);
        let combining = format!("a{E_ACUTE}b c");
        assert_eq!(word_range(&combining, 0), 0..combining.len() - 2);
    }

    #[test]
    fn word_range_of_gaps_and_ends() {
        let t = "ab  cd";
        assert_eq!(word_range(t, 0), 0..2);
        assert_eq!(word_range(t, 3), 2..4);
        assert_eq!(word_range(t, 6), 4..6);
        assert_eq!(word_range("", 0), 0..0);
    }

    #[test]
    fn paragraphs_end_at_line_breaks() {
        let t = "ab\ncd\n";
        assert_eq!(paragraph_range(t, 1), 0..2);
        assert_eq!(paragraph_range(t, 3), 3..5);
        assert_eq!(paragraph_range(t, 6), 6..6);
        assert_eq!(paragraph_range("", 0), 0..0);
    }

    #[test]
    fn wrapping_breaks_after_words_and_keeps_every_byte() {
        let t = "aaa bbb ccc";
        let lines = wrap_lines(t, 70.0, &mono);
        assert_eq!(lines, vec![0..8, 8..11]);
        for text in ["", "a", "a ", "  ", "x yy zzz wwww", "\u{1f600} \u{1f600}\u{1f600}\u{1f600}", "e\u{301}e\u{301}e\u{301}e\u{301}"] {
            let lines = wrap_lines(text, 25.0, &mono);
            assert_eq!(lines.first().map(|r| r.start), Some(0));
            assert_eq!(lines.last().map(|r| r.end), Some(text.len()));
            for w in lines.windows(2) {
                assert_eq!(w[0].end, w[1].start);
            }
            for r in &lines {
                assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end));
            }
        }
    }

    #[test]
    fn a_long_word_is_cut_between_graphemes_never_inside_one() {
        let t = "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}";
        // Measured by character, so a pair is 20 wide. Pieces never split a pair.
        let lines = wrap_lines(t, 45.0, &mono);
        for r in &lines {
            assert_eq!(r.start % 3, 0, "{lines:?}");
        }
        let e = wrap_lines("abcdefgh", 30.0, &mono);
        assert_eq!(e, vec![0..3, 3..6, 6..8]);
    }

    #[test]
    fn trailing_spaces_do_not_count_toward_the_width() {
        let lines = wrap_lines("abc    d", 40.0, &mono);
        assert_eq!(lines, vec![0..7, 7..8]);
        assert_eq!(wrap_lines("", 40.0, &mono), vec![0..0]);
    }

    #[test]
    fn lines_own_their_wrap_position() {
        let t = "aaa bbb ccc";
        let lines = vec![0..4, 4..8, 8..11];
        assert_eq!(line_index(&lines, 0), 0);
        assert_eq!(line_index(&lines, 3), 0);
        assert_eq!(line_index(&lines, 4), 1);
        assert_eq!(line_index(&lines, 11), 2);
        assert_eq!(line_start(t, &lines, 6), 4);
        // The end of a wrapped line is before its trailing space.
        assert_eq!(line_end(t, &lines, 5), 7);
        assert_eq!(line_end(t, &lines, 9), 11);
        assert_eq!(line_start("", &[], 0), 0);
        assert_eq!(line_end("", &[], 0), 0);
    }

    #[test]
    fn x_finds_the_nearest_boundary() {
        let t = "ab\u{e9}d";
        let whole = [0..t.len()];
        assert_eq!(offset_at_point(t, &whole, -5.0, 0.0, 20.0, &mono), 0);
        assert_eq!(offset_at_point(t, &whole, 4.0, 0.0, 20.0, &mono), 0);
        assert_eq!(offset_at_point(t, &whole, 6.0, 0.0, 20.0, &mono), 1);
        assert_eq!(offset_at_point(t, &whole, 24.0, 0.0, 20.0, &mono), 2);
        assert_eq!(offset_at_point(t, &whole, 26.0, 0.0, 20.0, &mono), 4);
        assert_eq!(offset_at_point(t, &whole, 1000.0, 0.0, 20.0, &mono), t.len());
        assert_eq!(offset_at_point("", &[], 10.0, 0.0, 20.0, &mono), 0);
    }

    #[test]
    fn a_point_picks_a_wrapped_line_and_never_a_trailing_space() {
        let t = "aaa bbb ccc";
        let lines = wrap_lines(t, 70.0, &mono);
        assert_eq!(lines, vec![0..8, 8..11]);
        // Right of the first line is before its trailing space.
        assert_eq!(offset_at_point(t, &lines, 500.0, 5.0, 20.0, &mono), 7);
        // The second line, and below the last line, and above the first.
        assert_eq!(offset_at_point(t, &lines, 10.0, 25.0, 20.0, &mono), 9);
        assert_eq!(offset_at_point(t, &lines, 500.0, 900.0, 20.0, &mono), 11);
        assert_eq!(offset_at_point(t, &lines, 20.0, -9.0, 20.0, &mono), 2);
    }

    #[test]
    fn an_offset_has_a_point_and_back() {
        let t = "h\u{e9}llo w\u{f6}rld again";
        let lines = wrap_lines(t, 70.0, &mono);
        let mut at = 0;
        while at <= t.len() {
            let (x, y) = point_of_offset(t, &lines, at, 20.0, &mono);
            let back = offset_at_point(t, &lines, x, y + 1.0, 20.0, &mono);
            // Positions inside the spaces a line wrapped after come back at their line's end.
            if !t[..at].ends_with(' ') || at == t.len() || lines.iter().any(|r| r.start == at) {
                assert_eq!(back, at, "at {at}");
            }
            if at == t.len() {
                break;
            }
            at = next_boundary(t, at);
        }
        assert_eq!(point_of_offset("", &[], 0, 20.0, &mono), (0.0, 0.0));
    }

    #[test]
    fn a_selection_is_painted_in_a_piece_for_each_line() {
        let t = "aaa bbb ccc";
        let lines = vec![0..4, 4..8, 8..11];
        assert_eq!(selection_rects(t, &lines, 1..6, &mono), vec![(0, 10.0, 40.0), (1, 0.0, 20.0)]);
        assert_eq!(selection_rects(t, &lines, 5..5, &mono), vec![]);
        assert_eq!(selection_rects(t, &lines, 0..99, &mono).len(), 3);
        assert_eq!(selection_rects("", &[], 0..0, &mono), vec![]);
    }

    fn no_lines() -> Vec<Range<usize>> {
        Vec::new()
    }

    fn go(t: &str, sel: Selection, m: Motion, extend: bool) -> Selection {
        move_selection(t, &no_lines(), sel, m, extend, &mono)
    }

    #[test]
    fn left_and_right_collapse_a_selection_first() {
        let t = "hello";
        let sel = Selection { anchor: 1, head: 4 };
        assert_eq!(go(t, sel, Motion::Left, false), Selection::caret(1));
        assert_eq!(go(t, sel, Motion::Right, false), Selection::caret(4));
        let back = Selection { anchor: 4, head: 1 };
        assert_eq!(go(t, back, Motion::Left, false), Selection::caret(1));
        assert_eq!(go(t, back, Motion::Right, false), Selection::caret(4));
        assert_eq!(go(t, Selection::caret(0), Motion::Left, false), Selection::caret(0));
        assert_eq!(go(t, Selection::caret(5), Motion::Right, false), Selection::caret(5));
    }

    #[test]
    fn extending_keeps_the_anchor() {
        let t = "one two three";
        let s = go(t, Selection::caret(4), Motion::WordRight, true);
        assert_eq!(s, Selection { anchor: 4, head: 7 });
        let s = go(t, s, Motion::Start, true);
        assert_eq!(s, Selection { anchor: 4, head: 0 });
        let s = go(t, s, Motion::End, true);
        assert_eq!(s, Selection { anchor: 4, head: t.len() });
        assert_eq!(go(t, s, Motion::WordLeft, false), Selection::caret(8));
    }

    #[test]
    fn motion_over_multibyte_text() {
        let t = format!("a{FAMILY}{E_ACUTE}");
        let mut s = Selection::caret(0);
        s = go(&t, s, Motion::Right, false);
        assert_eq!(s.head, 1);
        s = go(&t, s, Motion::Right, false);
        assert_eq!(s.head, 1 + FAMILY.len());
        s = go(&t, s, Motion::Right, false);
        assert_eq!(s.head, t.len());
        s = go(&t, s, Motion::Left, false);
        assert_eq!(s.head, 1 + FAMILY.len());
        assert_eq!(go("", Selection::caret(0), Motion::Left, true), Selection::caret(0));
    }

    #[test]
    fn up_and_down_keep_the_distance_from_the_left() {
        let t = "aaa bbb ccc ddd";
        let lines = wrap_lines(t, 70.0, &mono);
        assert_eq!(lines, vec![0..8, 8..15]);
        let down = move_selection(t, &lines, Selection::caret(2), Motion::Down, false, &mono);
        assert_eq!(down, Selection::caret(10));
        let up = move_selection(t, &lines, down, Motion::Up, false, &mono);
        assert_eq!(up, Selection::caret(2));
        // On the first line Up goes to the start, on the last Down to the end.
        assert_eq!(move_selection(t, &lines, up, Motion::Up, false, &mono), Selection::caret(0));
        assert_eq!(move_selection(t, &lines, down, Motion::Down, true, &mono), Selection { anchor: 10, head: 15 });
        // A short line puts the caret at its end.
        let t2 = "aaaaaa b";
        let l2 = vec![0..7, 7..8];
        assert_eq!(move_selection(t2, &l2, Selection::caret(6), Motion::Down, false, &mono), Selection::caret(8));
    }

    #[test]
    fn line_motions_use_the_wrapped_lines() {
        let t = "aaa bbb ccc ddd";
        let lines = wrap_lines(t, 70.0, &mono);
        let end = move_selection(t, &lines, Selection::caret(2), Motion::LineEnd, false, &mono);
        assert_eq!(end, Selection::caret(7));
        let start = move_selection(t, &lines, Selection::caret(12), Motion::LineStart, true, &mono);
        assert_eq!(start, Selection { anchor: 12, head: 8 });
    }

    #[test]
    fn clicks_place_the_caret_and_select_words_and_paragraphs() {
        let t = "one two";
        let none = Selection::caret(0);
        assert_eq!(click(t, none, 2, 1, false), Selection::caret(2));
        assert_eq!(click(t, Selection::caret(1), 5, 1, true), Selection { anchor: 1, head: 5 });
        assert_eq!(click(t, none, 5, 2, false), Selection { anchor: 4, head: 7 });
        assert_eq!(click(t, none, 5, 3, false), Selection { anchor: 0, head: 7 });
        assert_eq!(click("", none, 5, 3, false), Selection::caret(0));
        // A click inside a multibyte character lands before it.
        assert_eq!(click("\u{e9}", none, 1, 1, false), Selection::caret(0));
    }

    #[test]
    fn dragging_grows_by_the_unit_that_was_clicked() {
        let t = "one two three";
        assert_eq!(drag(t, 5..5, 12, 1), Selection { anchor: 5, head: 12 });
        assert_eq!(drag(t, 5..5, 1, 1), Selection { anchor: 5, head: 1 });
        // After a double click on "two", dragging right takes whole words.
        assert_eq!(drag(t, 4..7, 10, 2), Selection { anchor: 4, head: 13 });
        assert_eq!(drag(t, 4..7, 1, 2), Selection { anchor: 7, head: 0 });
        assert_eq!(drag(t, 4..7, 5, 2), Selection { anchor: 4, head: 7 });
        assert_eq!(drag(t, 0..13, 5, 3), Selection { anchor: 0, head: 13 });
    }

    #[test]
    fn deleting_by_character_word_and_line() {
        let t = "one two";
        let c = Selection::caret(7);
        assert_eq!(delete_back_range(t, &[], c, Unit::Char), 6..7);
        assert_eq!(delete_back_range(t, &[], c, Unit::Word), 4..7);
        assert_eq!(delete_back_range(t, &[], c, Unit::Line), 0..7);
        let c = Selection::caret(0);
        assert_eq!(delete_back_range(t, &[], c, Unit::Char), 0..0);
        assert_eq!(delete_forward_range(t, &[], c, Unit::Char), 0..1);
        assert_eq!(delete_forward_range(t, &[], c, Unit::Word), 0..3);
        assert_eq!(delete_forward_range(t, &[], c, Unit::Line), 0..7);
        // A selection wins over the unit.
        let sel = Selection { anchor: 5, head: 2 };
        assert_eq!(delete_back_range(t, &[], sel, Unit::Word), 2..5);
        assert_eq!(delete_forward_range(t, &[], sel, Unit::Line), 2..5);
        assert_eq!(delete_forward_range(t, &[], Selection::caret(7), Unit::Char), 7..7);
    }

    #[test]
    fn deleting_a_cluster_takes_all_of_it() {
        let t = format!("a{E_ACUTE}");
        assert_eq!(delete_back_range(&t, &[], Selection::caret(t.len()), Unit::Char), 1..t.len());
        let t = format!("{FAMILY}b");
        assert_eq!(delete_forward_range(&t, &[], Selection::caret(0), Unit::Char), 0..FAMILY.len());
    }

    #[test]
    fn line_delete_on_a_wrapped_line() {
        let t = "aaa bbb ccc";
        let lines = vec![0..4, 4..8, 8..11];
        assert_eq!(delete_back_range(t, &lines, Selection::caret(6), Unit::Line), 4..6);
        assert_eq!(delete_back_range(t, &lines, Selection::caret(4), Unit::Line), 0..4);
        assert_eq!(delete_forward_range(t, &lines, Selection::caret(5), Unit::Line), 5..7);
    }

    #[test]
    fn replace_and_cut_and_paste() {
        let mut t = String::from("hello world");
        let at = replace(&mut t, 0..5, "bye");
        assert_eq!((t.as_str(), at), ("bye world", Selection::caret(3)));
        let (taken, at) = cut(&mut t, Selection { anchor: 8, head: 3 });
        assert_eq!((taken.as_deref(), t.as_str(), at), (Some(" worl"), "byed", Selection::caret(3)));
        let (taken, same) = cut(&mut t, Selection::caret(2));
        assert_eq!((taken, same, t.as_str()), (None, Selection::caret(2), "byed"));
        let at = paste(&mut t, Selection::of(0..1), "x\r\ny\tz\u{7}", true);
        assert_eq!((t.as_str(), at), ("x  y zyed", Selection::caret(6)));
        assert_eq!(copied("abc", Selection { anchor: 2, head: 1 }).as_deref(), Some("b"));
        assert_eq!(copied("abc", Selection::caret(1)), None);
        assert_eq!(copied("", Selection::caret(0)), None);
    }

    #[test]
    fn clipboard_text_is_cleaned_for_one_line_or_several() {
        assert_eq!(single_line("a\nb\tc\u{7}d\r"), "a b cd ");
        assert_eq!(multi_line("a\r\nb\rc\td\u{7}"), "a\nb\nc d");
        let mut t = String::new();
        paste(&mut t, Selection::caret(0), "l1\nl2", false);
        assert_eq!(t, "l1\nl2");
    }
}
