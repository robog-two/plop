//! The text of a one line field, such as the one for a new comment or a reply.
//! Pure editing with a caret and, for input methods, a marked range. Offsets
//! are bytes unless the name says UTF-16, which is what the system's text
//! input speaks.

use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    text: String,
    cursor: usize,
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
        let range = self.fit(range.or_else(|| self.marked.clone()).unwrap_or(self.cursor..self.cursor));
        let new_text = clean(new_text);
        self.text.replace_range(range.clone(), &new_text);
        self.cursor = range.start + new_text.len();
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
        let at = self.fit(range.clone().or_else(|| self.marked.clone()).unwrap_or(self.cursor..self.cursor)).start;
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

    pub fn backspace(&mut self) {
        let from = self.previous();
        self.text.replace_range(from..self.cursor, "");
        self.cursor = from;
        self.marked = None;
    }

    pub fn delete(&mut self) {
        let to = self.next();
        self.text.replace_range(self.cursor..to, "");
        self.marked = None;
    }

    pub fn left(&mut self) {
        self.cursor = self.previous();
    }

    pub fn right(&mut self) {
        self.cursor = self.next();
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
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
}
