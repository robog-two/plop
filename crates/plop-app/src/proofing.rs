//! Spelling and grammar checking of the visible text, as plain logic: which
//! pieces of a document to check, what to keep between checks, when to
//! check, which results are still current and which problems to show. The
//! engine is in the plop-check crate and the drawing is in the editor.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use plop_check::{Finding, Help};

use crate::dictionary::Dictionary;

/// A problem to underline, as a range of the document's visible text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub range: Range<usize>,
    /// A misspelled word, drawn in the brand color. Anything else is drawn in blue.
    pub spelling: bool,
    /// What to say about it and what could replace it.
    pub help: Arc<Help>,
}

/// How long the text must be left alone before it is checked.
pub const QUIET: Duration = Duration::from_millis(500);
/// How long after the last edit the word at the caret is left alone.
pub const CARET_HOLD: Duration = Duration::from_millis(1500);
/// A paragraph longer than this many bytes is checked in pieces.
pub const MAX_PIECE: usize = 3000;
/// The most paragraphs kept between checks.
pub const MAX_CACHED: usize = 4000;

/// The pieces of the visible text to check: each paragraph, as the byte
/// range it covers, in order. A paragraph longer than `MAX_PIECE` is cut
/// after a space or a line end so no word is split. Empty paragraphs are left out.
pub fn pieces(text: &str, paragraphs: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for p in paragraphs {
        let mut start = p.start;
        while start < p.end {
            let mut end = (start + MAX_PIECE).min(p.end);
            if end < p.end {
                // The limit can fall inside a character, which must not be sliced.
                while end > start && !text.is_char_boundary(end) {
                    end -= 1;
                }
                // Cut after the last space inside the piece, or anywhere on a character edge.
                end = match text[start..end].rfind(' ') {
                    Some(i) if i > 0 => start + i + 1,
                    _ => (start..=end).rev().find(|e| text.is_char_boundary(*e)).filter(|e| *e > start).unwrap_or(p.end),
                };
            }
            if !text[start..end].trim().is_empty() {
                out.push(start..end);
            }
            start = end;
        }
    }
    out
}

/// What the checker found for paragraphs it has seen, by their text, so a
/// paragraph that did not change is not checked again, wherever it moved to.
#[derive(Default)]
pub struct Cache {
    found: HashMap<String, Arc<Vec<Finding>>>,
}

impl Cache {
    pub fn get(&self, piece: &str) -> Option<Arc<Vec<Finding>>> {
        self.found.get(piece).cloned()
    }

    pub fn insert(&mut self, piece: &str, found: Vec<Finding>) -> Arc<Vec<Finding>> {
        let found = Arc::new(found);
        self.found.insert(piece.to_string(), found.clone());
        found
    }

    /// Forgets every paragraph that is not one of `keep`, so edited and deleted
    /// paragraphs do not pile up. When the document itself has more
    /// paragraphs than the limit nothing is dropped from it.
    pub fn retain_only(&mut self, keep: &HashSet<&str>) {
        self.found.retain(|k, _| keep.contains(k.as_str()));
        debug_assert!(self.found.len() <= keep.len().max(MAX_CACHED));
    }

    pub fn len(&self) -> usize {
        self.found.len()
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty()
    }
}

/// Checks the pieces of `text`, taking what is cached and asking `check` for
/// the rest, which gets the piece's text. Stops early with None when
/// `current` says the text has changed meanwhile. The marks are in the
/// whole text's offsets.
pub fn run(
    text: &str,
    pieces: &[Range<usize>],
    cache: &mut Cache,
    mut check: impl FnMut(&str) -> Vec<Finding>,
    current: impl Fn() -> bool,
) -> Option<Vec<Mark>> {
    let mut marks = Vec::new();
    for piece in pieces {
        if !current() {
            return None;
        }
        let part = &text[piece.clone()];
        let found = match cache.get(part) {
            Some(found) => found,
            None => {
                let found = check(part);
                cache.insert(part, found)
            }
        };
        marks.extend(found.iter().map(|f| Mark { range: piece.start + f.range.start..piece.start + f.range.end, spelling: f.spelling, help: f.help.clone() }));
    }
    let keep: HashSet<&str> = pieces.iter().map(|p| &text[p.clone()]).collect();
    cache.retain_only(&keep);
    Some(marks)
}

/// Whether a check that began for document `revision` still describes the
/// document: checking is on and the text has not changed since.
pub fn is_current(on: bool, revision: u64, now: u64) -> bool {
    on && revision == now
}

/// Whether the text has been quiet long enough to check, given when it last changed.
pub fn quiet_enough(last_edit: Option<Instant>, now: Instant) -> bool {
    last_edit.is_none_or(|t| now.saturating_duration_since(t) >= QUIET)
}

/// Keeps the marks that an edit did not touch. The edit replaced `removed`
/// bytes at `start` with `inserted` bytes. A mark that overlaps the edit
/// is dropped until the next check, and marks after it move along.
pub fn shift_marks(marks: &[Mark], start: usize, removed: usize, inserted: usize) -> Vec<Mark> {
    let end = start + removed;
    marks
        .iter()
        .filter_map(|m| {
            if m.range.end <= start {
                Some(m.clone())
            } else if m.range.start >= end {
                let shift = |p: usize| p + inserted - removed;
                Some(Mark { range: shift(m.range.start)..shift(m.range.end), spelling: m.spelling, help: m.help.clone() })
            } else {
                None
            }
        })
        .collect()
}

/// The marks to draw. While `holding` (the text was edited a moment ago),
/// a mark that touches the caret is left out, so a word being typed does
/// not flash as an error. Marks past the end of the text, or not on
/// character boundaries, are left out too.
pub fn visible<'a>(marks: &'a [Mark], text: &'a str, caret: Option<usize>, holding: bool) -> impl Iterator<Item = &'a Mark> {
    marks.iter().filter(move |m| {
        let ok = m.range.start < m.range.end && m.range.end <= text.len() && text.is_char_boundary(m.range.start) && text.is_char_boundary(m.range.end);
        let touched = holding && caret.is_some_and(|c| c >= m.range.start && c <= m.range.end);
        ok && !touched
    })
}

/// Whether the word at the caret is still held back, given when the text last changed.
pub fn holding(last_edit: Option<Instant>, now: Instant) -> bool {
    last_edit.is_some_and(|t| now.saturating_duration_since(t) < CARET_HOLD)
}

/// What the right-click menu says about a marked range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProofMenu {
    pub range: Range<usize>,
    /// The marked text when the menu opened, to notice a change before replacing it.
    pub original: String,
    pub spelling: bool,
    pub message: String,
    pub fixes: Vec<String>,
    /// A word of the document's dictionary, offered for removal. Nothing is wrong with it.
    pub known: bool,
}

/// One line at the top of the right-click menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// A note that cannot be chosen, from a string key.
    Key(&'static str),
    /// A note that cannot be chosen, in Harper's words.
    Text(String),
    /// A replacement that can be chosen, by its place in `fixes`.
    Fix(usize),
    /// Adds the marked word to the document's dictionary.
    Add,
    /// Takes the word out of the document's dictionary.
    Remove,
}

impl ProofMenu {
    /// The lines to show: what is wrong, then how to fix it.
    pub fn lines(&self) -> Vec<Line> {
        let mut out = Vec::new();
        if self.known {
            return vec![Line::Remove];
        }
        if self.spelling {
            out.push(Line::Key("proof.spelling"));
        } else if self.message.is_empty() {
            out.push(Line::Key("proof.grammar"));
        } else {
            out.push(Line::Text(self.message.clone()));
        }
        if self.fixes.is_empty() {
            out.push(Line::Key(if self.spelling { "proof.no_spelling_fix" } else { "proof.no_fix" }));
        } else {
            out.push(Line::Key("proof.replace_with"));
            out.extend((0..self.fixes.len()).map(Line::Fix));
        }
        if self.spelling {
            out.push(Line::Add);
        }
        out
    }

    /// The edit that applies fix `index` to `text`: the range to replace and
    /// its new text. None when the text there is no longer what was marked.
    pub fn edit(&self, text: &str, index: usize) -> Option<(Range<usize>, String)> {
        let fix = self.fixes.get(index)?;
        (text.get(self.range.clone())? == self.original).then(|| (self.range.clone(), fix.clone()))
    }
}

/// The menu for a click or selection `target` (an empty range is a caret)
/// that lies inside one of the marks.
/// A selected word of the dictionary has no mark, and gets a menu to remove it.
pub fn menu_for(marks: &[Mark], text: &str, target: Range<usize>, dictionary: &Dictionary) -> Option<ProofMenu> {
    let Some(mark) = visible(marks, text, None, false).find(|m| m.range.start <= target.start && target.end <= m.range.end) else {
        let word = text.get(target.clone()).filter(|w| !w.is_empty() && dictionary.contains(w))?;
        return Some(ProofMenu { range: target, original: word.to_string(), spelling: false, message: String::new(), fixes: Vec::new(), known: true });
    };
    Some(ProofMenu {
        range: mark.range.clone(),
        original: text[mark.range.clone()].to_string(),
        spelling: mark.spelling,
        message: mark.help.message.clone(),
        fixes: mark.help.fixes.clone(),
        known: false,
    })
}

/// The checking state of one document window. It starts off for every
/// document and forgets everything when switched off or when another
/// document is loaded.
#[derive(Default)]
pub struct State {
    pub on: bool,
    /// Counts the changes of the visible text, so old results are recognised.
    pub revision: u64,
    pub last_edit: Option<Instant>,
}

impl State {
    pub fn toggle(&mut self) -> bool {
        if self.on {
            self.reset();
        } else {
            self.on = true;
            self.revision += 1;
        }
        self.on
    }

    /// Off, with nothing remembered. A result that is still on its way is
    /// stale, because the revision moves on.
    pub fn reset(&mut self) {
        let revision = self.revision + 1;
        *self = State { revision, ..State::default() };
    }

    /// The text changed at `now`.
    pub fn edited(&mut self, now: Instant) {
        self.revision += 1;
        self.last_edit = Some(now);
    }

    pub fn accepts(&self, revision: u64) -> bool {
        is_current(self.on, revision, self.revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(range: Range<usize>, spelling: bool) -> Finding {
        Finding { range, spelling, help: Arc::default() }
    }

    fn mark(range: Range<usize>, spelling: bool) -> Mark {
        Mark { range, spelling, help: Arc::default() }
    }

    #[test]
    fn pieces_are_the_paragraphs_without_the_empty_ones() {
        let text = "one\n\n  \ntwo";
        assert_eq!(pieces(text, &[0..3, 4..4, 5..7, 8..11]), vec![0..3, 8..11]);
    }

    #[test]
    fn a_long_paragraph_is_cut_after_a_space() {
        let text = "word ".repeat(2000);
        let cut = pieces(&text, &[0..text.len()]);
        assert!(cut.len() >= 3);
        assert_eq!(cut[0].start, 0);
        assert_eq!(cut.last().unwrap().end, text.len());
        for pair in cut.windows(2) {
            assert_eq!(pair[0].end, pair[1].start, "no gaps and no overlap");
        }
        for p in &cut {
            assert!(p.len() <= MAX_PIECE);
            assert!(text[p.clone()].ends_with(' ') || p.end == text.len());
        }
    }

    #[test]
    fn a_long_paragraph_with_no_spaces_is_cut_on_character_edges() {
        let text = "é".repeat(5000);
        let cut = pieces(&text, &[0..text.len()]);
        assert!(cut.len() >= 3);
        for p in &cut {
            assert!(text.is_char_boundary(p.start) && text.is_char_boundary(p.end));
        }
        assert_eq!(cut.iter().map(|p| p.len()).sum::<usize>(), text.len());
    }

    #[test]
    fn a_long_paragraph_of_mixed_widths_is_cut_without_slicing_a_character() {
        for unit in ["é", "€", "😀", "ab é"] {
            let text = format!("x{}", unit.repeat(4000));
            let cut = pieces(&text, &[0..text.len()]);
            assert_eq!(cut.iter().map(|p| p.len()).sum::<usize>(), text.len());
            for p in &cut {
                assert!(text.is_char_boundary(p.start) && text.is_char_boundary(p.end));
                assert!(p.len() <= MAX_PIECE);
            }
        }
    }

    #[test]
    fn only_changed_paragraphs_are_checked_again() {
        let mut cache = Cache::default();
        let mut asked: Vec<String> = Vec::new();
        let go = |text: &str, cache: &mut Cache, asked: &mut Vec<String>| {
            let paragraphs: Vec<Range<usize>> = {
                let mut at = 0;
                text.split('\n').map(|p| { let r = at..at + p.len(); at += p.len() + 1; r }).collect()
            };
            let cut = pieces(text, &paragraphs);
            run(text, &cut, cache, |p| { asked.push(p.to_string()); vec![found(0..1, true)] }, || true).unwrap()
        };
        let first = go("aa bb\ncc dd", &mut cache, &mut asked);
        assert_eq!(asked, vec!["aa bb", "cc dd"]);
        assert_eq!(first, vec![mark(0..1, true), mark(6..7, true)]);
        asked.clear();
        // The second paragraph is edited, the first is the same.
        let second = go("aa bb\ncc dx", &mut cache, &mut asked);
        assert_eq!(asked, vec!["cc dx"]);
        assert_eq!(second.len(), 2);
        // Moving a paragraph keeps its result, at its new place.
        asked.clear();
        let moved = go("new\naa bb\ncc dx", &mut cache, &mut asked);
        assert_eq!(asked, vec!["new"]);
        assert_eq!(moved[1], mark(4..5, true));
    }

    #[test]
    fn deleted_paragraphs_leave_the_cache() {
        let mut cache = Cache::default();
        let text = "aa\nbb";
        run(text, &[0..2, 3..5], &mut cache, |_| vec![], || true).unwrap();
        assert_eq!(cache.len(), 2);
        run("aa", &[0..2], &mut cache, |_| vec![], || true).unwrap();
        assert_eq!(cache.len(), 1);
        assert!(cache.get("bb").is_none());
    }

    #[test]
    fn a_run_stops_when_the_text_changed_meanwhile() {
        let mut cache = Cache::default();
        let mut calls = 0;
        let fresh = std::cell::Cell::new(true);
        let out = run(
            "aa\nbb\ncc",
            &[0..2, 3..5, 6..8],
            &mut cache,
            |_| {
                calls += 1;
                fresh.set(false);
                vec![]
            },
            || fresh.get(),
        );
        assert!(out.is_none());
        assert_eq!(calls, 1);
    }

    #[test]
    fn results_from_an_old_revision_are_dropped() {
        assert!(is_current(true, 7, 7));
        assert!(!is_current(true, 6, 7));
        assert!(!is_current(false, 7, 7));
    }

    #[test]
    fn the_text_is_checked_after_half_a_second_of_quiet() {
        let t = Instant::now();
        assert!(!quiet_enough(Some(t), t + Duration::from_millis(499)));
        assert!(quiet_enough(Some(t), t + Duration::from_millis(500)));
        assert!(quiet_enough(None, t));
    }

    #[test]
    fn each_edit_makes_the_earlier_check_stale() {
        let mut s = State::default();
        s.toggle();
        let asked = s.revision;
        assert!(s.accepts(asked));
        s.edited(Instant::now());
        assert!(!s.accepts(asked));
        assert!(s.accepts(s.revision));
    }

    #[test]
    fn marks_after_an_edit_move_and_marks_in_it_go() {
        let marks = [mark(0..3, true), mark(5..8, false), mark(10..14, true)];
        // Two bytes typed at 6, inside the second mark.
        let after = shift_marks(&marks, 6, 0, 2);
        assert_eq!(after, vec![mark(0..3, true), mark(12..16, true)]);
        // Three bytes deleted at 0..3.
        let after = shift_marks(&marks, 0, 3, 0);
        assert_eq!(after, vec![mark(2..5, false), mark(7..11, true)]);
        // Typing right after a mark leaves it alone.
        assert_eq!(shift_marks(&marks, 3, 0, 1)[0], mark(0..3, true));
    }

    #[test]
    fn the_word_at_the_caret_is_held_back_only_for_a_moment() {
        let text = "a teh b";
        let marks = [mark(2..5, true)];
        let shown = |caret, holding| visible(&marks, text, caret, holding).count();
        assert_eq!(shown(Some(5), true), 0, "caret at the end of the word");
        assert_eq!(shown(Some(3), true), 0, "caret inside the word");
        assert_eq!(shown(Some(2), true), 0, "caret at its start");
        assert_eq!(shown(Some(6), true), 1, "caret moved on");
        assert_eq!(shown(Some(5), false), 1, "after a pause");
        assert_eq!(shown(None, true), 1, "no caret");
    }

    #[test]
    fn marks_off_the_text_are_not_shown() {
        let marks = [mark(0..10, true), mark(1..2, true), mark(3..3, true)];
        assert_eq!(visible(&marks, "aé", None, false).count(), 0);
        let marks = [mark(0..1, true)];
        assert_eq!(visible(&marks, "ab", None, false).count(), 1);
    }

    #[test]
    fn the_caret_is_held_for_one_and_a_half_seconds() {
        let t = Instant::now();
        assert!(holding(Some(t), t + Duration::from_millis(1499)));
        assert!(!holding(Some(t), t + Duration::from_millis(1500)));
        assert!(!holding(None, t));
    }

    #[test]
    fn checking_starts_off_and_toggling_off_forgets_everything() {
        let mut s = State::default();
        assert!(!s.on);
        assert!(s.toggle());
        s.edited(Instant::now());
        let pending = s.revision;
        assert!(!s.toggle());
        assert!(!s.on && s.last_edit.is_none());
        assert!(!s.accepts(pending), "a result on its way is dropped");
        assert!(!s.accepts(s.revision), "and nothing is accepted while off");
    }

    fn helped(range: Range<usize>, spelling: bool, message: &str, fixes: &[&str]) -> Mark {
        let help = Help { message: message.into(), fixes: fixes.iter().map(|f| f.to_string()).collect() };
        Mark { range, spelling, help: Arc::new(help) }
    }

    #[test]
    fn a_click_inside_a_mark_gets_its_menu_and_elsewhere_gets_none() {
        let text = "a teh b";
        let marks = [helped(2..5, true, "", &["the", "tea"])];
        let menu = menu_for(&marks, text, 3..3, &Dictionary::default()).unwrap();
        assert_eq!((menu.range.clone(), menu.original.as_str()), (2..5, "teh"));
        assert!(menu_for(&marks, text, 2..5, &Dictionary::default()).is_some(), "the whole word selected");
        assert!(menu_for(&marks, text, 5..5, &Dictionary::default()).is_some(), "caret at the end of the word");
        assert!(menu_for(&marks, text, 0..0, &Dictionary::default()).is_none());
        assert!(menu_for(&marks, text, 1..4, &Dictionary::default()).is_none(), "a selection leaving the mark");
        assert!(menu_for(&[helped(0..99, true, "", &[])], text, 0..0, &Dictionary::default()).is_none(), "marks off the text");
    }

    #[test]
    fn a_misspelling_explains_then_lists_the_words() {
        let menu = menu_for(&[helped(2..5, true, "", &["the", "tea"])], "a teh b", 2..2, &Dictionary::default()).unwrap();
        assert_eq!(menu.lines(), vec![Line::Key("proof.spelling"), Line::Key("proof.replace_with"), Line::Fix(0), Line::Fix(1), Line::Add]);
        let none = menu_for(&[helped(2..5, true, "", &[])], "a teh b", 2..2, &Dictionary::default()).unwrap();
        assert_eq!(none.lines(), vec![Line::Key("proof.spelling"), Line::Key("proof.no_spelling_fix"), Line::Add]);
    }

    #[test]
    fn a_word_of_the_dictionary_offers_its_removal() {
        let mut dictionary = Dictionary::default();
        dictionary.add("teh");
        let menu = menu_for(&[], "a Teh b", 2..5, &dictionary).unwrap();
        assert_eq!(menu.lines(), vec![Line::Remove]);
        assert_eq!(menu.original, "Teh");
        assert!(menu_for(&[], "a Teh b", 0..1, &dictionary).is_none());
        assert!(menu_for(&[], "a Teh b", 3..3, &dictionary).is_none(), "a caret is no word");
    }

    #[test]
    fn a_grammar_problem_shows_its_message_then_its_fixes() {
        let menu = menu_for(&[helped(2..4, false, "Use a here.", &["a"])], "x an y", 2..2, &Dictionary::default()).unwrap();
        assert_eq!(menu.lines(), vec![Line::Text("Use a here.".into()), Line::Key("proof.replace_with"), Line::Fix(0)]);
        let bare = menu_for(&[helped(2..4, false, "", &[])], "x an y", 2..2, &Dictionary::default()).unwrap();
        assert_eq!(bare.lines(), vec![Line::Key("proof.grammar"), Line::Key("proof.no_fix")]);
    }

    #[test]
    fn applying_a_fix_replaces_the_marked_text_only_while_it_is_unchanged() {
        let text = "a teh b";
        let menu = menu_for(&[helped(2..5, true, "", &["the", ""])], text, 2..2, &Dictionary::default()).unwrap();
        assert_eq!(menu.edit(text, 0), Some((2..5, "the".to_string())));
        assert_eq!(menu.edit(text, 1), Some((2..5, String::new())), "a removal");
        assert_eq!(menu.edit(text, 2), None);
        assert_eq!(menu.edit("a xyz b", 0), None, "the text changed since");
        assert_eq!(menu.edit("a", 0), None);
    }

    #[test]
    fn a_new_document_starts_with_checking_off() {
        let mut s = State::default();
        s.toggle();
        s.reset();
        assert!(!s.on);
        assert!(s.toggle(), "it can be switched on again");
    }
}
