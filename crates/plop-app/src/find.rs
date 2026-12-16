//! Find in Document: the pure part. Searching is case-insensitive plain text
//! over the visible text, and every match is a byte range of that text, so
//! the editor can select, scroll to and replace it.

use std::ops::Range;

use crate::strings::{t, tf};
use crate::tags::Doc;

/// Whether `range` is a valid span of `text`: inside it and on character
/// boundaries at both ends.
pub fn range_on_boundaries(text: &str, range: &Range<usize>) -> bool {
    range.start <= range.end && range.end <= text.len() && text.is_char_boundary(range.start) && text.is_char_boundary(range.end)
}

/// Every non-overlapping match of `query` in `text`, left to right. Case is
/// folded per character with Unicode lowercasing, so "STRASSE" does not match
/// "straße" but "ÉCOLE" matches "école". A match always starts and ends on a
/// character boundary of `text`. An empty query matches nothing.
pub fn find_all(text: &str, query: &str) -> Vec<Range<usize>> {
    let wanted: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    // Each folded character with the byte range of the character it came from,
    // and whether it is that character's last folded piece.
    let mut folded: Vec<(char, usize, usize, bool)> = Vec::with_capacity(text.len());
    for (start, c) in text.char_indices() {
        let end = start + c.len_utf8();
        let mut pieces = c.to_lowercase().peekable();
        while let Some(piece) = pieces.next() {
            folded.push((piece, start, end, pieces.peek().is_none()));
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + wanted.len() <= folded.len() {
        let here = &folded[i..i + wanted.len()];
        let starts_clean = i == 0 || folded[i - 1].3;
        if starts_clean && here.last().is_some_and(|l| l.3) && here.iter().zip(&wanted).all(|(f, w)| f.0 == *w) {
            out.push(here[0].1..here[here.len() - 1].2);
            i += wanted.len();
        } else {
            i += 1;
        }
    }
    out
}

/// The matches that can be replaced without touching formatting: every
/// character of a match is next to the one before it in the raw text, and
/// they share one style. A match across a bold or heading edge is left out.
/// While codes are revealed the visible text is the raw text and all count.
pub fn find_in_doc(doc: &Doc, query: &str) -> Vec<Range<usize>> {
    let all = find_all(&doc.vis, query);
    if doc.reveal {
        return all;
    }
    all.into_iter().filter(|m| is_plain(doc, m)).collect()
}

fn is_plain(doc: &Doc, m: &Range<usize>) -> bool {
    let first = doc.atoms.partition_point(|a| a.vis.start < m.start);
    let last = doc.atoms.partition_point(|a| a.vis.start < m.end);
    let atoms = &doc.atoms[first..last];
    atoms.windows(2).all(|w| w[0].raw.end == w[1].raw.start && w[0].style == w[1].style)
}

/// Which way to step through the matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

/// The match after or before `current`, wrapping around at either end. With
/// no current match, Next gives the first and Previous the last. None when
/// there are no matches.
pub fn step(current: Option<usize>, total: usize, way: Step) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (current.filter(|c| *c < total), way) {
        (None, Step::Next) => 0,
        (None, Step::Previous) => total - 1,
        (Some(c), Step::Next) => (c + 1) % total,
        (Some(c), Step::Previous) => (c + total - 1) % total,
    })
}

/// The first match starting at or after `offset`, or the first match when
/// there is none after it. None when there are no matches.
pub fn first_from(matches: &[Range<usize>], offset: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(matches.partition_point(|m| m.start < offset) % matches.len())
}

/// What the panel says about the matches: "3 of 12", "No results", or
/// nothing while the query is empty.
pub fn count_label(current: Option<usize>, total: usize, query_is_empty: bool) -> String {
    if query_is_empty {
        return String::new();
    }
    match current.filter(|c| *c < total) {
        _ if total == 0 => t("find.none"),
        Some(c) => tf("find.position", &[("current", &(c + 1).to_string()), ("total", &total.to_string())]),
        None if total == 1 => t("find.total_one"),
        None => tf("find.total_many", &[("total", &total.to_string())]),
    }
}

/// The matches after replacing `matches[replaced]` with text `new_len` bytes
/// long: that match is gone and later ones move by the difference in length.
pub fn shifted(matches: &[Range<usize>], replaced: usize, new_len: usize) -> Vec<Range<usize>> {
    let Some(gone) = matches.get(replaced) else { return matches.to_vec() };
    let delta = new_len as isize - gone.len() as isize;
    matches
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != replaced)
        .map(|(i, m)| if i < replaced { m.clone() } else { shift(m, delta) })
        .collect()
}

fn shift(m: &Range<usize>, delta: isize) -> Range<usize> {
    (m.start as isize + delta) as usize..(m.end as isize + delta) as usize
}

/// Where the caret goes after replacing `range` with `new_len` bytes, which
/// is where the search for the next match starts.
pub fn resume_at(range: &Range<usize>, new_len: usize) -> usize {
    range.start + new_len
}

/// Width of a text field, and of the buttons and the count, in points.
/// The byte offset at the character boundary closest to `x`, where `x_of(i)`
/// is how far boundary `i` is from the start of the text. Left of the text is
/// 0 and right of it is the end.
pub fn index_at_x(text: &str, x: f32, x_of: impl Fn(usize) -> f32) -> usize {
    let mut best = (0, (x - x_of(0)).abs());
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let gap = (x - x_of(end)).abs();
        if gap < best.1 {
            best = (end, gap);
        }
    }
    best.0
}

/// The scroll of a field's text, in pixels from its start, that keeps the
/// caret in view: unchanged when it already is, never past the text's end,
/// and never negative.
pub fn scroll_to_show(scroll: f32, caret_x: f32, text_width: f32, view_width: f32) -> f32 {
    let max = (text_width - view_width + CARET_ROOM).max(0.0);
    let mut scroll = scroll;
    if caret_x - scroll > view_width - CARET_ROOM {
        scroll = caret_x - view_width + CARET_ROOM;
    }
    if caret_x - scroll < 0.0 {
        scroll = caret_x;
    }
    scroll.clamp(0.0, max)
}

/// Room kept right of the caret so that it is not cut at the field's edge.
pub const CARET_ROOM: f32 = 2.0;

pub const FIELD_WIDTH: f32 = 150.0;
pub const BUTTON_WIDTH: f32 = 28.0;
pub const COUNT_WIDTH: f32 = 72.0;
pub const PANEL_PAD: f32 = 8.0;
pub const PANEL_GAP: f32 = 4.0;
pub const PANEL_HEIGHT: f32 = 40.0;
/// The room the update notice takes at the bottom right, with a gap above
/// it. The notice wraps its message, so this is a little more than its height.
pub const UPDATE_NOTICE_STACK: f32 = 124.0;
/// How far the status message reaches up from the bottom.
pub const STATUS_STACK: f32 = 44.0;
const EDGE: f32 = 16.0;

/// The panel's width. Opening Replace adds a second field, the replace
/// button and their gaps. The count only takes room while it has text (see
/// `count_label`). In a narrow window the panel shrinks to fit.
pub fn panel_width(replace_open: bool, show_count: bool, window_width: f32) -> f32 {
    // Find field and two arrows, then the button that opens or closes Replace.
    let mut parts = 4.0;
    let mut width = FIELD_WIDTH + BUTTON_WIDTH * 3.0;
    if show_count {
        width += COUNT_WIDTH;
        parts += 1.0;
    }
    if replace_open {
        // The replace field and the replace button.
        width += FIELD_WIDTH + BUTTON_WIDTH;
        parts += 2.0;
    }
    (width + PANEL_GAP * (parts - 1.0) + PANEL_PAD * 2.0).min((window_width - EDGE * 2.0).max(0.0))
}

/// How far the panel's bottom edge is above the window's. It stacks above the
/// update notice and the status message, which live at the bottom too.
pub fn bottom_offset(update_notice: bool, status_message: bool) -> f32 {
    let mut bottom = EDGE;
    if update_notice {
        bottom += UPDATE_NOTICE_STACK;
    } else if status_message {
        bottom += STATUS_STACK;
    }
    bottom
}

/// Whether a click at `(x, y)` lands on the panel, which sits `right` and
/// `bottom` away from the window's right and bottom edges. Edges count as
/// inside, so a click on the border does not close the panel.
pub fn click_on_panel(point: (f32, f32), window: (f32, f32), right: f32, bottom: f32, width: f32) -> bool {
    let (x, y) = point;
    let left = window.0 - right - width;
    let top = window.1 - bottom - PANEL_HEIGHT;
    x >= left && x <= window.0 - right && y >= top && y <= window.1 - bottom
}

#[cfg(test)]
mod tests {
    /// Every character is 10 wide.
    fn fixed(text: &str) -> impl Fn(usize) -> f32 + '_ {
        move |i| text[..i].chars().count() as f32 * 10.0
    }

    #[test]
    fn x_maps_to_the_closest_character_boundary() {
        let text = "ab\u{e9}d";
        assert_eq!(index_at_x(text, -5.0, fixed(text)), 0);
        assert_eq!(index_at_x(text, 4.0, fixed(text)), 0);
        assert_eq!(index_at_x(text, 6.0, fixed(text)), 1);
        assert_eq!(index_at_x(text, 24.0, fixed(text)), 2);
        assert_eq!(index_at_x(text, 26.0, fixed(text)), 4);
        assert_eq!(index_at_x(text, 1000.0, fixed(text)), 5);
        assert_eq!(index_at_x("", 10.0, |_| 0.0), 0);
    }

    #[test]
    fn the_scroll_keeps_the_caret_in_view() {
        // Fits: no scroll.
        assert_eq!(scroll_to_show(0.0, 30.0, 50.0, 100.0), 0.0);
        // Caret past the right edge scrolls just enough.
        assert_eq!(scroll_to_show(0.0, 150.0, 150.0, 100.0), 52.0);
        // Caret inside the view leaves it alone.
        assert_eq!(scroll_to_show(40.0, 100.0, 300.0, 100.0), 40.0);
        // Caret left of the view scrolls back to it.
        assert_eq!(scroll_to_show(80.0, 20.0, 300.0, 100.0), 20.0);
        // Deleting text never leaves a gap at the end.
        assert_eq!(scroll_to_show(200.0, 60.0, 60.0, 100.0), 0.0);
    }

    use super::*;
    use crate::tags;

    #[test]
    fn range_boundaries_are_checked() {
        let text = "aé b"; // é is two bytes: 1..3
        assert!(range_on_boundaries(text, &(0..4)));
        assert!(range_on_boundaries(text, &(1..3)));
        assert!(!range_on_boundaries(text, &(2..2)));
        assert!(!range_on_boundaries(text, &(1..2)));
        assert!(!range_on_boundaries(text, &(2..4)));
        assert!(!range_on_boundaries(text, &(0..9)));
        assert!(!range_on_boundaries(text, &(3..1)));
    }

    #[test]
    fn empty_query_and_no_match() {
        assert!(find_all("hello", "").is_empty());
        assert!(find_all("", "a").is_empty());
        assert!(find_all("hello", "xyz").is_empty());
        assert_eq!(count_label(None, 0, true), "");
        assert_eq!(count_label(None, 0, false), "No results");
    }

    #[test]
    fn matches_ignore_case_and_do_not_overlap() {
        assert_eq!(find_all("Cat cAt CAT", "cat"), vec![0..3, 4..7, 8..11]);
        // "aa" in "aaaa" is two matches, not three.
        assert_eq!(find_all("aaaa", "aa"), vec![0..2, 2..4]);
        assert_eq!(find_all("aaa", "aa"), vec![0..2]);
    }

    #[test]
    fn unicode_case_folding_keeps_byte_ranges() {
        assert_eq!(find_all("Un ÉCOLE", "école"), vec![3..9]);
        assert_eq!(find_all("naïve ΣΟΦΟΣ", "σοφ"), vec![7..13]);
        // A query cannot end halfway through one character's folded form.
        assert!(find_all("İ", "i").is_empty());
        assert_eq!(find_all("İ", "i\u{307}"), vec![0..2]);
        // Matches land on character boundaries even after multibyte text.
        let text = "日本語 日本";
        let m = find_all(text, "日本");
        assert_eq!(m, vec![0..6, 10..16]);
        assert!(m.iter().all(|r| text.is_char_boundary(r.start) && text.is_char_boundary(r.end)));
    }

    #[test]
    fn stepping_wraps_both_ways() {
        assert_eq!(step(None, 3, Step::Next), Some(0));
        assert_eq!(step(None, 3, Step::Previous), Some(2));
        assert_eq!(step(Some(1), 3, Step::Next), Some(2));
        assert_eq!(step(Some(2), 3, Step::Next), Some(0));
        assert_eq!(step(Some(0), 3, Step::Previous), Some(2));
        assert_eq!(step(Some(1), 3, Step::Previous), Some(0));
        assert_eq!(step(Some(0), 1, Step::Next), Some(0));
        assert_eq!(step(Some(0), 0, Step::Next), None);
        // A stale index counts as no current match.
        assert_eq!(step(Some(9), 3, Step::Next), Some(0));
    }

    #[test]
    fn first_match_from_the_caret_wraps() {
        let m = vec![2..4, 10..12];
        assert_eq!(first_from(&m, 0), Some(0));
        assert_eq!(first_from(&m, 2), Some(0));
        assert_eq!(first_from(&m, 3), Some(1));
        assert_eq!(first_from(&m, 11), Some(0));
        assert_eq!(first_from(&[], 3), None);
    }

    #[test]
    fn count_messages() {
        assert_eq!(count_label(Some(2), 12, false), "3 of 12");
        assert_eq!(count_label(Some(0), 1, false), "1 of 1");
        assert_eq!(count_label(None, 4, false), "4 results");
        assert_eq!(count_label(None, 1, false), "1 result");
        assert_eq!(count_label(Some(5), 0, false), "No results");
    }

    #[test]
    fn replacing_shifts_later_matches() {
        let m = vec![0..3, 10..13, 20..23];
        assert_eq!(shifted(&m, 1, 5), vec![0..3, 22..25]);
        assert_eq!(shifted(&m, 0, 0), vec![7..10, 17..20]);
        assert_eq!(shifted(&m, 2, 1), vec![0..3, 10..13]);
        assert_eq!(shifted(&m, 7, 1), m);
        assert_eq!(resume_at(&(10..13), 5), 15);
    }

    #[test]
    fn matches_across_formatting_are_skipped() {
        let doc = tags::parse("one two <Bold>thr</Bold>ee two");
        assert_eq!(doc.vis, "one two three two");
        // "thr" and "ee" differ in style, so "three" cannot be replaced.
        assert_eq!(find_in_doc(&doc, "three"), Vec::<Range<usize>>::new());
        assert_eq!(find_in_doc(&doc, "two"), vec![4..7, 14..17]);
        assert_eq!(find_in_doc(&doc, "thr"), vec![8..11]);
    }

    #[test]
    fn replacing_a_match_keeps_the_formatting_codes() {
        let doc = tags::parse("one <Bold>two</Bold> two");
        let m = find_in_doc(&doc, "two");
        assert_eq!(m.len(), 2);
        assert_eq!(doc.replace(m[0].clone(), "2"), "one <Bold>2</Bold> two");
    }

    #[test]
    fn a_replace_is_a_normal_history_edit_and_moves_comment_anchors() {
        use crate::comments::{edit_between, CommentSet};
        let dir = tempfile::tempdir().unwrap();
        let mut store = plop_store::Store::create(&dir.path().join("Find.plop")).unwrap();
        let before = "one two <Bold>two</Bold> three";
        let doc = tags::parse(before);
        store.save_text(before).unwrap();
        let first = store.history_head().unwrap().id;
        let m = find_in_doc(&doc, "two");
        // Replace the first match the way the editor does: through Doc::replace,
        // saved as its own undo step, not joined to a typing burst.
        let after = doc.replace(m[0].clone(), "2222");
        store.save_edit(&after, false).unwrap();
        let history = store.history().unwrap();
        assert_eq!(history.len(), 3, "the empty start, the text and the replace");
        let head = store.history_head().unwrap();
        assert_eq!((head.text.as_str(), head.parent_id), (after.as_str(), Some(first)));
        // Comments after the match keep their text, as after typing there.
        let replaced = tags::parse(&after);
        let mut comments = CommentSet::new();
        comments.add(8..11, "on the bold two", 1);
        let (start, removed, inserted) = edit_between(&doc.vis, &replaced.vis);
        assert_eq!((start, removed, inserted), (4, 3, 4));
        comments.apply_edit(start, removed, inserted);
        assert_eq!(comments.marks(), vec![9..12]);
        assert_eq!(&replaced.vis[9..12], "two");
        // Undo brings the old text back, and redo the replaced one.
        assert_eq!(store.undo().unwrap().unwrap().text, before);
        assert_eq!(store.redo().unwrap().unwrap().text, after);
    }

    #[test]
    fn replace_makes_the_panel_wider_and_it_fits_narrow_windows() {
        let small = panel_width(false, true, 1000.0);
        let wide = panel_width(true, true, 1000.0);
        assert_eq!(wide - small, FIELD_WIDTH + BUTTON_WIDTH + PANEL_GAP * 2.0);
        assert_eq!(panel_width(true, true, 300.0), 268.0);
        assert!(small < wide);
    }

    #[test]
    fn an_empty_count_takes_no_width_and_no_gap() {
        for replace in [false, true] {
            let with = panel_width(replace, true, 1000.0);
            let without = panel_width(replace, false, 1000.0);
            assert_eq!(with - without, COUNT_WIDTH + PANEL_GAP);
        }
        // Find only, no count: field, three buttons, three gaps, padding.
        assert_eq!(panel_width(false, false, 1000.0), FIELD_WIDTH + BUTTON_WIDTH * 3.0 + PANEL_GAP * 3.0 + PANEL_PAD * 2.0);
        // The count shows for "No results" too, and is empty only without a query.
        assert!(count_label(None, 0, true).is_empty());
        assert!(!count_label(None, 0, false).is_empty());
    }

    #[test]
    fn the_panel_stacks_above_the_update_notice_and_status() {
        assert_eq!(bottom_offset(false, false), 16.0);
        assert!(bottom_offset(true, false) >= 16.0 + UPDATE_NOTICE_STACK);
        assert!(bottom_offset(false, true) > 16.0);
        assert_eq!(bottom_offset(true, true), bottom_offset(true, false));
    }

    #[test]
    fn clicks_on_the_panel_are_inside() {
        // 800x600 window, panel 300 wide, 20 from the right and 20 from the bottom.
        let on = |p| click_on_panel(p, (800.0, 600.0), 20.0, 20.0, 300.0);
        assert!(on((600.0, 560.0)));
        assert!(on((480.0, 540.0)));
        assert!(on((780.0, 580.0)));
        assert!(!on((479.0, 560.0)));
        assert!(!on((600.0, 539.0)));
        assert!(!on((790.0, 560.0)));
        assert!(!on((600.0, 590.0)));
        assert!(!on((10.0, 10.0)));
    }
}
