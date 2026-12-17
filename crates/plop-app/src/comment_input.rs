//! The text of a one line field, such as the one for a new comment or a reply.
//! Pure editing with a caret and, for input methods, a marked range. Offsets
//! are bytes unless the name says UTF-16, which is what the system's text
//! input speaks.

use std::ops::Range;

pub use crate::textinput::{word_after, word_before, word_range, Motion, Unit};
use crate::textinput::{self, Measure, Selection};

/// What undo goes back to: the text and where the caret and anchor were.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Snapshot {
    text: String,
    cursor: usize,
    anchor: usize,
}

/// Undo goes back at most this many edits.
const UNDO_LIMIT: usize = 100;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    text: String,
    cursor: usize,
    /// The other end of the selection. Equal to the cursor when nothing is selected.
    anchor: usize,
    marked: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The last change was typing at the caret, so typing on goes in the same undo step.
    typing: bool,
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
        let at_caret = range.is_none() && self.marked.is_none() && !self.has_selection();
        let range = self.fit(range.or_else(|| self.marked.clone()).unwrap_or_else(|| self.selection()));
        let new_text = textinput::single_line(new_text);
        self.change(range, &new_text, at_caret && !new_text.is_empty());
    }

    /// Makes one edit, with the caret after the new text. `typing` edits that
    /// follow each other are one step for undo.
    fn change(&mut self, range: Range<usize>, new_text: &str, typing: bool) {
        self.record(typing);
        let caret = textinput::replace(&mut self.text, range, new_text);
        self.cursor = caret.head;
        self.anchor = caret.head;
        self.marked = None;
    }

    /// Remembers the text for undo before it changes.
    fn record(&mut self, typing: bool) {
        if !(typing && self.typing) {
            self.undo.push(Snapshot { text: self.text.clone(), cursor: self.cursor, anchor: self.anchor });
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.typing = typing;
    }

    fn restore(&mut self, snap: Snapshot) {
        self.text = snap.text;
        self.cursor = snap.cursor;
        self.anchor = snap.anchor;
        self.marked = None;
        self.typing = false;
    }

    fn now(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), cursor: self.cursor, anchor: self.anchor }
    }

    /// Goes back one edit. False when there is nothing to undo.
    pub fn undo(&mut self) -> bool {
        let Some(snap) = self.undo.pop() else { return false };
        let now = self.now();
        self.redo.push(now);
        self.restore(snap);
        true
    }

    /// Goes forward again after an undo. False when there is nothing to redo.
    pub fn redo(&mut self) -> bool {
        let Some(snap) = self.redo.pop() else { return false };
        let now = self.now();
        self.undo.push(now);
        self.restore(snap);
        true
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
        textinput::prev_boundary(&self.text, self.cursor)
    }

    fn next(&self) -> usize {
        textinput::next_boundary(&self.text, self.cursor)
    }

    /// The selection as the shared logic sees it.
    pub fn selection_state(&self) -> Selection {
        Selection { anchor: self.anchor, head: self.cursor }
    }

    /// Sets the selection, fitted to the text.
    pub fn set_selection(&mut self, sel: Selection) {
        let sel = sel.fit(&self.text);
        self.anchor = sel.anchor;
        self.cursor = sel.head;
        self.typing = false;
    }

    pub fn backspace(&mut self) {
        self.backspace_by(Unit::Char, &[]);
    }

    pub fn delete(&mut self) {
        self.delete_by(Unit::Char, &[]);
    }

    /// Backspace, or Option+Backspace for a word and Cmd+Backspace for a line.
    /// `lines` are the wrapped lines, empty for a field of one line.
    pub fn backspace_by(&mut self, unit: Unit, lines: &[Range<usize>]) {
        let range = textinput::delete_back_range(&self.text, lines, self.selection_state(), unit);
        if !range.is_empty() {
            self.change(range, "", false);
        }
    }

    pub fn delete_by(&mut self, unit: Unit, lines: &[Range<usize>]) {
        let range = textinput::delete_forward_range(&self.text, lines, self.selection_state(), unit);
        if !range.is_empty() {
            self.change(range, "", false);
        }
    }

    /// Moves or, with `extend`, extends the selection.
    pub fn apply(&mut self, motion: Motion, extend: bool, lines: &[Range<usize>], measure: Measure) {
        let to = textinput::move_selection(&self.text, lines, self.selection_state(), motion, extend, measure);
        self.set_selection(to);
    }

    /// A mouse press at byte offset `at`. Returns the range the press selected,
    /// which a drag grows from.
    pub fn press(&mut self, at: usize, clicks: usize, extend: bool) -> Range<usize> {
        let sel = textinput::click(&self.text, self.selection_state(), at, clicks, extend);
        self.set_selection(sel);
        self.selection()
    }

    /// The pointer moved to `at` with the button held.
    pub fn drag(&mut self, origin: Range<usize>, at: usize, clicks: usize) {
        let sel = textinput::drag(&self.text, origin, at, clicks);
        self.set_selection(sel);
    }

    /// The selected text for Copy, or None when nothing is selected.
    pub fn copied(&self) -> Option<String> {
        textinput::copied(&self.text, self.selection_state())
    }

    /// Pastes plain text over the selection.
    pub fn paste(&mut self, clip: &str) {
        let clip = textinput::single_line(clip);
        if clip.is_empty() {
            return;
        }
        let range = self.selection();
        self.change(range, &clip, false);
    }

    /// Moves the caret to `at`. With `extend` the other end stays, so the
    /// text between them is selected; otherwise the selection goes.
    pub fn move_to(&mut self, at: usize, extend: bool) {
        self.typing = false;
        self.cursor = self.floor(at);
        if !extend {
            self.anchor = self.cursor;
        }
    }

    /// Selects `range`, with the caret at its end.
    pub fn select(&mut self, range: Range<usize>) {
        let range = self.fit(range);
        self.typing = false;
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
        let text = self.copied()?;
        let range = self.selection();
        self.change(range, "", false);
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

    #[test]
    fn undo_goes_back_by_typing_runs_and_redo_returns() {
        let mut i = Input::new();
        i.replace(None, "a");
        i.replace(None, "b");
        i.replace(None, "c");
        i.backspace();
        assert_eq!(i.text(), "ab");
        assert!(i.undo());
        assert_eq!(i.text(), "abc");
        assert!(i.undo());
        assert_eq!((i.text(), i.cursor()), ("", 0));
        assert!(!i.undo());
        assert!(i.redo());
        assert_eq!(i.text(), "abc");
        assert!(i.redo());
        assert_eq!(i.text(), "ab");
        assert!(!i.redo());
        // A new edit drops what could be redone.
        i.undo();
        i.replace(None, "z");
        assert!(!i.redo());
    }

    #[test]
    fn moving_the_caret_starts_a_new_undo_step() {
        let mut i = typed("ab");
        i.home();
        i.replace(None, "x");
        i.replace(None, "y");
        assert_eq!(i.text(), "xyab");
        i.undo();
        assert_eq!(i.text(), "ab");
    }

    #[test]
    fn deleting_by_word_and_line_and_pasting() {
        let mut i = typed("one two three");
        i.backspace_by(Unit::Word, &[]);
        assert_eq!(i.text(), "one two ");
        i.backspace_by(Unit::Line, &[]);
        assert_eq!((i.text(), i.cursor()), ("", 0));
        let mut i = typed("one two");
        i.home();
        i.delete_by(Unit::Word, &[]);
        assert_eq!(i.text(), " two");
        i.paste("a\nb");
        assert_eq!((i.text(), i.cursor()), ("a b two", 3));
        i.select_all();
        i.paste("");
        assert_eq!(i.text(), "a b two");
        assert_eq!(i.copied(), Some("a b two".to_string()));
    }

    #[test]
    fn combining_marks_and_emoji_are_single_steps() {
        let mut i = typed("e\u{301}\u{1f468}\u{200d}\u{1f469}");
        i.left();
        assert_eq!(i.cursor(), 3);
        i.right();
        i.backspace();
        assert_eq!(i.text(), "e\u{301}");
        i.backspace();
        assert_eq!(i.text(), "");
    }
}
