//! The text of a one line field, such as the one for a new comment or a reply.
//! Pure editing with a caret and, for input methods, a marked range. Offsets
//! are bytes unless the name says UTF-16, which is what the system's text
//! input speaks.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    text: String,
    cursor: usize,
    /// The other end of the selection. Equal to the cursor when nothing is selected.
    anchor: usize,
    marked: Option<Range<usize>>,
}

/// One line only: line breaks and tabs become spaces and other control
/// characters are dropped.
fn clean(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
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

impl Input {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The caret, as a byte offset.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selected bytes, empty for a plain caret.
    pub fn selection(&self) -> Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }

    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    /// The other end of the selection from the caret.
    pub fn anchor(&self) -> usize {
        self.anchor
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Nothing but spaces, or nothing at all.
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn floor(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    fn fit(&self, range: Range<usize>) -> Range<usize> {
        let start = self.floor(range.start);
        let end = self.floor(range.end).max(start);
        start..end
    }

    pub fn to_utf16(&self, at: usize) -> usize {
        self.text[..self.floor(at)].encode_utf16().count()
    }

    pub fn from_utf16(&self, at: usize) -> usize {
        let mut units = 0;
        for (i, c) in self.text.char_indices() {
            if units >= at {
                return i;
            }
            units += c.len_utf16();
        }
        self.text.len()
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.fit(self.from_utf16(range.start)..self.from_utf16(range.end))
    }

    /// The text in a UTF-16 range, and the range that was really used.
    pub fn slice_utf16(&self, range: &Range<usize>) -> (String, Range<usize>) {
        let bytes = self.range_from_utf16(range);
        (self.text[bytes.clone()].to_string(), self.to_utf16(bytes.start)..self.to_utf16(bytes.end))
    }

    /// Replaces a byte range, or the marked text, or what is at the caret.
    /// The caret ends after the new text and nothing stays marked.
    pub fn replace(&mut self, range: Option<Range<usize>>, new_text: &str) {
        let range = self.fit(range.or_else(|| self.marked.clone()).unwrap_or_else(|| self.selection()));
        let new_text = clean(new_text);
        self.text.replace_range(range.clone(), &new_text);
        self.cursor = range.start + new_text.len();
        self.anchor = self.cursor;
        self.marked = None;
    }

    pub fn replace_utf16(&mut self, range: Option<Range<usize>>, new_text: &str) {
        let range = range.map(|r| self.range_from_utf16(&r));
        self.replace(range, new_text);
    }

    /// Replaces text and marks the new text as being composed. `selected` is
    /// the caret or selection inside the new text, in UTF-16 units.
    pub fn replace_and_mark_utf16(&mut self, range: Option<Range<usize>>, new_text: &str, selected: Option<Range<usize>>) {
        let range = range.map(|r| self.range_from_utf16(&r));
        let at = self.fit(range.clone().or_else(|| self.marked.clone()).unwrap_or_else(|| self.selection())).start;
        self.replace(range, new_text);
        let end = self.cursor;
        self.marked = (end > at).then_some(at..end);
        if let Some(selected) = selected {
            let mut units = 0;
            let mut caret = end;
            for (i, c) in self.text[at..end].char_indices() {
                if units >= selected.end {
                    caret = at + i;
                    break;
                }
                units += c.len_utf16();
            }
            self.cursor = caret;
            self.anchor = caret;
        }
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    fn previous(&self) -> usize {
        self.text[..self.cursor].char_indices().next_back().map_or(0, |(i, _)| i)
    }

    fn next(&self) -> usize {
        self.text[self.cursor..].chars().next().map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }

    /// Removes the selection and puts the caret there. False when nothing was selected.
    fn remove_selection(&mut self) -> bool {
        if !self.has_selection() {
            return false;
        }
        let range = self.selection();
        self.text.replace_range(range.clone(), "");
        self.cursor = range.start;
        self.anchor = range.start;
        self.marked = None;
        true
    }

    pub fn backspace(&mut self) {
        if self.remove_selection() {
            return;
        }
        let from = self.previous();
        self.text.replace_range(from..self.cursor, "");
        self.cursor = from;
        self.anchor = from;
        self.marked = None;
    }

    pub fn delete(&mut self) {
        if self.remove_selection() {
            return;
        }
        let to = self.next();
        self.text.replace_range(self.cursor..to, "");
        self.marked = None;
    }

    /// Moves the caret to `at`. With `extend` the other end stays, so the
    /// text between them is selected; otherwise the selection goes.
    pub fn move_to(&mut self, at: usize, extend: bool) {
        self.cursor = self.floor(at);
        if !extend {
            self.anchor = self.cursor;
        }
    }

    /// Selects `range`, with the caret at its end.
    pub fn select(&mut self, range: Range<usize>) {
        let range = self.fit(range);
        self.anchor = range.start;
        self.cursor = range.end;
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// Left collapses a selection to its start, otherwise moves one character.
    pub fn left(&mut self) {
        let to = if self.has_selection() { self.selection().start } else { self.previous() };
        self.move_to(to, false);
    }

    /// Right collapses a selection to its end, otherwise moves one character.
    pub fn right(&mut self) {
        let to = if self.has_selection() { self.selection().end } else { self.next() };
        self.move_to(to, false);
    }

    pub fn select_left(&mut self) {
        self.move_to(self.previous(), true);
    }

    pub fn select_right(&mut self) {
        self.move_to(self.next(), true);
    }

    pub fn home(&mut self) {
        self.move_to(0, false);
    }

    pub fn end(&mut self) {
        self.move_to(self.text.len(), false);
    }

    pub fn select_home(&mut self) {
        self.move_to(0, true);
    }

    pub fn select_end(&mut self) {
        self.move_to(self.text.len(), true);
    }

    pub fn word_left(&mut self) {
        self.move_to(word_before(&self.text, self.cursor), false);
    }

    pub fn word_right(&mut self) {
        self.move_to(word_after(&self.text, self.cursor), false);
    }

    pub fn select_word_left(&mut self) {
        self.move_to(word_before(&self.text, self.cursor), true);
    }

    pub fn select_word_right(&mut self) {
        self.move_to(word_after(&self.text, self.cursor), true);
    }

    /// Cuts the selection out and returns it, or None when nothing is selected.
    pub fn cut(&mut self) -> Option<String> {
        let text = self.has_selection().then(|| self.selected_text().to_string())?;
        self.remove_selection();
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> Input {
        let mut i = Input::new();
        i.replace(None, text);
        i
    }

    #[test]
    fn typing_puts_the_caret_after_the_text() {
        let mut i = typed("ab");
        assert_eq!((i.text(), i.cursor()), ("ab", 2));
        i.left();
        i.replace(None, "X");
        assert_eq!((i.text(), i.cursor()), ("aXb", 2));
    }

    #[test]
    fn line_breaks_become_spaces_and_control_characters_go() {
        assert_eq!(typed("a\nb\tc\u{7}d").text(), "a b cd");
    }

    #[test]
    fn backspace_and_delete_remove_whole_characters() {
        let mut i = typed("a\u{e9}\u{1f600}");
        i.backspace();
        assert_eq!(i.text(), "a\u{e9}");
        i.home();
        i.delete();
        assert_eq!((i.text(), i.cursor()), ("\u{e9}", 0));
        i.delete();
        i.delete();
        i.backspace();
        assert_eq!((i.text(), i.cursor()), ("", 0));
    }

    #[test]
    fn the_caret_moves_by_characters_and_stops_at_the_ends() {
        let mut i = typed("\u{e9}b");
        i.left();
        i.left();
        i.left();
        assert_eq!(i.cursor(), 0);
        i.right();
        assert_eq!(i.cursor(), 2);
        i.end();
        i.right();
        assert_eq!(i.cursor(), 3);
        i.home();
        assert_eq!(i.cursor(), 0);
    }

    #[test]
    fn a_blank_input_is_only_spaces() {
        assert!(Input::new().is_blank());
        assert!(typed("  ").is_blank());
        assert!(!typed(" a ").is_blank());
    }

    #[test]
    fn utf16_offsets_count_units() {
        let i = typed("a\u{1f600}b");
        assert_eq!(i.to_utf16(1), 1);
        assert_eq!(i.to_utf16(5), 3);
        assert_eq!(i.from_utf16(3), 5);
        assert_eq!(i.from_utf16(99), 6);
        let (text, used) = i.slice_utf16(&(1..3));
        assert_eq!((text.as_str(), used), ("\u{1f600}", 1..3));
    }

    #[test]
    fn replacing_a_range_works_in_utf16() {
        let mut i = typed("abc");
        i.replace_utf16(Some(1..2), "XY");
        assert_eq!((i.text(), i.cursor()), ("aXYc", 3));
    }

    #[test]
    fn composing_marks_the_new_text_and_the_next_edit_replaces_it() {
        let mut i = typed("a");
        i.replace_and_mark_utf16(None, "ni", Some(2..2));
        assert_eq!((i.text(), i.marked(), i.cursor()), ("ani", Some(1..3), 3));
        i.replace_and_mark_utf16(None, "\u{306b}", Some(1..1));
        assert_eq!((i.text(), i.marked()), ("a\u{306b}", Some(1..4)));
        i.replace(None, "\u{306b}\u{307b}");
        assert_eq!((i.text(), i.marked(), i.cursor()), ("a\u{306b}\u{307b}", None, 7));
    }

    #[test]
    fn marking_nothing_clears_the_mark() {
        let mut i = typed("a");
        i.replace_and_mark_utf16(None, "x", None);
        assert!(i.marked().is_some());
        i.replace_and_mark_utf16(None, "", None);
        assert_eq!((i.text(), i.marked()), ("a", None));
    }

    #[test]
    fn a_range_inside_a_character_is_moved_to_its_start() {
        let mut i = typed("\u{e9}b");
        i.replace(Some(1..2), "X");
        assert_eq!(i.text(), "Xb");
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut i = typed("hello world");
        i.select(0..5);
        i.replace(None, "bye");
        assert_eq!((i.text(), i.cursor(), i.has_selection()), ("bye world", 3, false));
    }

    #[test]
    fn backspace_and_delete_remove_only_the_selection() {
        let mut i = typed("abcd");
        i.select(1..3);
        i.backspace();
        assert_eq!((i.text(), i.cursor(), i.has_selection()), ("ad", 1, false));
        i.select(0..1);
        i.delete();
        assert_eq!((i.text(), i.cursor()), ("d", 0));
    }

    #[test]
    fn left_and_right_collapse_to_the_edges() {
        let mut i = typed("abcd");
        i.select(1..3);
        i.left();
        assert_eq!((i.cursor(), i.has_selection()), (1, false));
        i.select(1..3);
        i.right();
        assert_eq!((i.cursor(), i.has_selection()), (3, false));
        // Backwards selections collapse the same way.
        i.move_to(3, false);
        i.move_to(1, true);
        i.right();
        assert_eq!(i.cursor(), 3);
        i.move_to(3, false);
        i.move_to(1, true);
        i.left();
        assert_eq!(i.cursor(), 1);
    }

    #[test]
    fn shift_moves_extend_from_the_anchor() {
        let mut i = typed("abcd");
        i.move_to(2, false);
        i.select_right();
        i.select_right();
        assert_eq!((i.selection(), i.cursor(), i.anchor()), (2..4, 4, 2));
        i.select_left();
        i.select_left();
        i.select_left();
        assert_eq!((i.selection(), i.cursor()), (1..2, 1));
        i.select_home();
        assert_eq!(i.selection(), 0..2);
        i.select_end();
        assert_eq!(i.selection(), 2..4);
        assert_eq!(i.selected_text(), "cd");
    }

    #[test]
    fn select_all_and_cut() {
        let mut i = typed("a b");
        assert_eq!(i.cut(), None);
        i.select_all();
        assert_eq!(i.selected_text(), "a b");
        assert_eq!(i.cut().as_deref(), Some("a b"));
        assert_eq!((i.text(), i.cursor()), ("", 0));
    }

    #[test]
    fn pasting_over_a_selection_makes_newlines_spaces() {
        let mut i = typed("abc");
        i.select(1..2);
        i.replace(None, "x\ny");
        assert_eq!(i.text(), "ax yc");
    }

    #[test]
    fn word_moves_skip_spaces_and_punctuation() {
        let text = "foo, bar  baz";
        assert_eq!(word_before(text, 13), 10);
        assert_eq!(word_before(text, 10), 5);
        assert_eq!(word_before(text, 6), 5);
        assert_eq!(word_before(text, 2), 0);
        assert_eq!(word_after(text, 0), 3);
        assert_eq!(word_after(text, 3), 8);
        assert_eq!(word_after(text, 13), 13);
        let mut i = typed(text);
        i.select_word_left();
        assert_eq!(i.selection(), 10..13);
        i.word_left();
        assert_eq!((i.cursor(), i.has_selection()), (5, false));
        i.word_right();
        assert_eq!(i.cursor(), 8);
    }

    #[test]
    fn a_double_click_range_is_the_word_or_the_gap() {
        assert_eq!(word_range("foo bar", 5), 4..7);
        assert_eq!(word_range("foo bar", 7), 4..7);
        assert_eq!(word_range("foo  bar", 3), 3..5);
        assert_eq!(word_range("", 0), 0..0);
    }

    #[test]
    fn composing_over_a_selection_replaces_it() {
        let mut i = typed("abc");
        i.select(0..3);
        i.replace_and_mark_utf16(None, "ni", Some(2..2));
        assert_eq!((i.text(), i.marked(), i.has_selection()), ("ni", Some(0..2), false));
    }
}
