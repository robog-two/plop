//! Bulleted and numbered lists. Pure logic, no window and no other module.
//!
//! A paragraph is a list item when its line in the raw text is wrapped in
//! `<Bullet>` or `<Number>`. The marker is never part of the text: the editor
//! and the exports draw it, hanging in the margin so that wrapped lines line
//! up with the first line of text. Numbers are not stored either. An item is
//! numbered by counting the numbered paragraphs just above it.

/// What kind of list item a paragraph is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ListKind {
    #[default]
    None,
    Bullet,
    Number,
}

impl ListKind {
    /// The raw tag name, None for a paragraph that is not in a list.
    pub fn tag(self) -> Option<&'static str> {
        match self {
            ListKind::None => None,
            ListKind::Bullet => Some("Bullet"),
            ListKind::Number => Some("Number"),
        }
    }

    pub fn from_tag(name: &str) -> ListKind {
        match name {
            "Bullet" => ListKind::Bullet,
            "Number" => ListKind::Number,
            _ => ListKind::None,
        }
    }
}

/// The position of every paragraph in its list: 1, 2, 3 for consecutive
/// numbered paragraphs, restarting at 1 after any paragraph that is not
/// numbered. Paragraphs that are not numbered get 0.
pub fn numbers(kinds: &[ListKind]) -> Vec<usize> {
    let mut run = 0;
    kinds
        .iter()
        .map(|k| {
            if *k == ListKind::Number {
                run += 1;
                run
            } else {
                run = 0;
                0
            }
        })
        .collect()
}

pub const BULLET: &str = "\u{2022}";

/// The marker text for an item. `number` is only used for numbered items.
pub fn marker(kind: ListKind, number: usize) -> Option<String> {
    match kind {
        ListKind::None => None,
        ListKind::Bullet => Some(BULLET.to_string()),
        ListKind::Number => Some(format!("{}.", number.max(1))),
    }
}

/// How far the text of an item is pushed in, in units of the text size.
pub const INDENT_EM: f32 = 2.2;
/// The least space between the end of a marker and the text, in text sizes.
pub const GAP_EM: f32 = 0.4;

/// The space between two items of the same kind of list, in pixels.
pub const ITEM_GAP: f32 = 4.0;

/// The space below a paragraph, given the full gap between paragraphs. Two
/// items next to each other in the same kind of list sit closer together.
pub fn gap_after(kind: ListKind, next: Option<ListKind>, full: f32) -> f32 {
    if kind != ListKind::None && next == Some(kind) {
        ITEM_GAP.min(full)
    } else {
        full
    }
}

/// The indent of the text of a list item at this text size. Paragraphs that
/// are not list items are not indented.
pub fn indent(kind: ListKind, font_size: f32) -> f32 {
    if kind == ListKind::None {
        0.0
    } else {
        font_size * INDENT_EM
    }
}

/// Where a marker of this width starts, measured from the left edge of the
/// text area. It ends a gap before the text, so numbers line up on their
/// dots. A marker too wide for the indent starts at the edge and the gap
/// shrinks.
pub fn marker_x(indent: f32, marker_width: f32, font_size: f32) -> f32 {
    (indent - font_size * GAP_EM - marker_width).max(0.0)
}

/// The width left for wrapping the text of a paragraph.
pub fn text_width(total: f32, indent: f32) -> f32 {
    (total - indent).max(indent.max(1.0))
}

/// What Return does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enter {
    /// Insert a line break. Inside a list item the new line is a new item of
    /// the same list, because the tags are closed and opened again.
    Newline,
    /// The item is empty: take it out of the list, leaving an empty line.
    EndList,
}

pub fn on_enter(kind: ListKind, item_is_empty: bool, selection_is_empty: bool) -> Enter {
    if kind != ListKind::None && item_is_empty && selection_is_empty {
        Enter::EndList
    } else {
        Enter::Newline
    }
}

/// What Backspace does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backspace {
    /// The usual deletion.
    Delete,
    /// The caret is at the start of an item: remove the list formatting and
    /// keep the text.
    RemoveList,
}

pub fn on_backspace(kind: ListKind, at_item_start: bool, selection_is_empty: bool) -> Backspace {
    if kind != ListKind::None && at_item_start && selection_is_empty {
        Backspace::RemoveList
    } else {
        Backspace::Delete
    }
}

/// The kind a paragraph gets from a list command. Choosing the kind the
/// paragraphs already have takes them out of the list. Choosing the other
/// kind, or choosing while the paragraphs differ, switches them all.
pub fn after_choice(current: Option<ListKind>, chosen: ListKind) -> ListKind {
    if current == Some(chosen) {
        ListKind::None
    } else {
        chosen
    }
}

/// The kind shared by paragraphs, None when they differ or there are none.
pub fn shared(kinds: &[ListKind]) -> Option<ListKind> {
    let first = *kinds.first()?;
    kinds.iter().all(|k| *k == first).then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ListKind::*;

    #[test]
    fn numbers_count_consecutive_numbered_paragraphs_from_one() {
        assert_eq!(numbers(&[Number, Number, Number]), vec![1, 2, 3]);
        assert_eq!(numbers(&[Number, None, Number, Number]), vec![1, 0, 1, 2]);
    }

    #[test]
    fn a_bullet_item_between_numbered_ones_restarts_the_count() {
        assert_eq!(numbers(&[Number, Bullet, Number]), vec![1, 0, 1]);
        assert_eq!(numbers(&[]), Vec::<usize>::new());
    }

    #[test]
    fn markers_are_a_bullet_or_a_number_with_a_dot() {
        assert_eq!(marker(Bullet, 0).as_deref(), Some("\u{2022}"));
        assert_eq!(marker(Number, 7).as_deref(), Some("7."));
        assert_eq!(marker(Number, 0).as_deref(), Some("1."));
        assert_eq!(marker(None, 3), Option::None);
    }

    #[test]
    fn the_indent_grows_with_the_text_size_and_body_text_has_none() {
        assert_eq!(indent(None, 17.0), 0.0);
        assert!(indent(Bullet, 34.0) > indent(Bullet, 17.0));
        assert_eq!(indent(Number, 20.0), 20.0 * INDENT_EM);
    }

    #[test]
    fn markers_end_before_the_text_and_never_start_left_of_the_edge() {
        let at = marker_x(30.6, 10.0, 17.0);
        assert!((at + 10.0 + 17.0 * GAP_EM - 30.6).abs() < 1e-4);
        assert_eq!(marker_x(30.6, 40.0, 17.0), 0.0);
    }

    #[test]
    fn a_three_digit_marker_fits_in_the_indent_at_body_size() {
        let size = 17.0;
        let indent = indent(Number, size);
        // Digits at 0.6 em and the dot at 0.3 em, about as wide as a system font makes them.
        let wide = (3.0 * 0.6 + 0.3) * size;
        assert!(wide <= indent, "{wide} in {indent}");
        // The marker then starts at the edge or after it and ends before the text.
        assert!(marker_x(indent, wide, size) + wide <= indent);
        // At 0.5 em and 0.25 em the whole gap fits as well.
        let narrow = (3.0 * 0.5 + 0.25) * size;
        let at = marker_x(indent, narrow, size);
        assert!(at > 0.0 && (at + narrow + size * GAP_EM - indent).abs() < 1e-3);
    }

    #[test]
    fn items_of_the_same_list_kind_sit_close_and_anything_else_has_the_full_gap() {
        assert_eq!(gap_after(Bullet, Some(Bullet), 12.0), ITEM_GAP);
        assert_eq!(gap_after(Number, Some(Number), 12.0), ITEM_GAP);
        assert_eq!(gap_after(Bullet, Some(Number), 12.0), 12.0);
        assert_eq!(gap_after(Number, Some(None), 12.0), 12.0);
        assert_eq!(gap_after(None, Some(None), 12.0), 12.0);
        assert_eq!(gap_after(Bullet, Option::None, 12.0), 12.0);
        assert_eq!(gap_after(Bullet, Some(Bullet), 2.0), 2.0);
    }

    #[test]
    fn the_text_width_is_what_is_left_and_stays_positive() {
        assert_eq!(text_width(500.0, 30.0), 470.0);
        assert!(text_width(10.0, 30.0) > 0.0);
        assert_eq!(text_width(500.0, 0.0), 500.0);
    }

    #[test]
    fn return_on_an_empty_item_ends_the_list_and_otherwise_makes_a_line() {
        assert_eq!(on_enter(Bullet, true, true), Enter::EndList);
        assert_eq!(on_enter(Number, true, true), Enter::EndList);
        assert_eq!(on_enter(Bullet, false, true), Enter::Newline);
        assert_eq!(on_enter(None, true, true), Enter::Newline);
        assert_eq!(on_enter(Bullet, true, false), Enter::Newline);
    }

    #[test]
    fn backspace_at_the_start_of_an_item_removes_the_list_formatting() {
        assert_eq!(on_backspace(Bullet, true, true), Backspace::RemoveList);
        assert_eq!(on_backspace(Number, true, true), Backspace::RemoveList);
        assert_eq!(on_backspace(Bullet, false, true), Backspace::Delete);
        assert_eq!(on_backspace(None, true, true), Backspace::Delete);
        assert_eq!(on_backspace(Bullet, true, false), Backspace::Delete);
    }

    #[test]
    fn choosing_toggles_and_switches() {
        assert_eq!(after_choice(Some(None), Bullet), Bullet);
        assert_eq!(after_choice(Some(Bullet), Bullet), None);
        assert_eq!(after_choice(Some(Bullet), Number), Number);
        assert_eq!(after_choice(Some(Number), Bullet), Bullet);
        assert_eq!(after_choice(Option::None, Number), Number);
    }

    #[test]
    fn paragraphs_share_a_kind_only_when_they_agree() {
        assert_eq!(shared(&[Bullet, Bullet]), Some(Bullet));
        assert_eq!(shared(&[Bullet, Number]), Option::None);
        assert_eq!(shared(&[]), Option::None);
    }

    #[test]
    fn tags_round_trip() {
        for k in [None, Bullet, Number] {
            assert_eq!(k.tag().map_or(None, ListKind::from_tag), k);
        }
    }
}
