//! Style choices made with only a caret, and what happens to them. Pure
//! logic, no window.
//!
//! Cmd-B with nothing selected does not change the text. It is remembered as a
//! `Pending` choice and used for the text typed next, through
//! `styling::insert_styled`. These functions decide how the choice is made,
//! what the menu shows for it, and which events end it.

use crate::menu::Format;
use crate::styling::{Inline, Pending, StyleState};

/// Choosing a style with a caret. Choosing what is already in effect, for
/// example Bold twice, cancels the choice and goes back to following the text
/// around the caret.
pub fn choose_inline(pending: Pending, style: Inline, around: StyleState) -> Pending {
    let (current, base) = match style {
        Inline::Bold => (pending.bold.unwrap_or(around.bold), around.bold),
        Inline::Italic => (pending.italic.unwrap_or(around.italic), around.italic),
    };
    let wanted = !current;
    let choice = (wanted != base).then_some(wanted);
    match style {
        Inline::Bold => Pending { bold: choice, ..pending },
        Inline::Italic => Pending { italic: choice, ..pending },
    }
}

/// Choosing a heading level with a caret on an empty line. The raw format
/// cannot hold an empty heading, so the level waits for the first text. Body
/// text on an empty line is what it already is, so it is no choice at all.
pub fn choose_heading_on_empty_line(pending: Pending, level: u8) -> Pending {
    Pending { heading: (level > 0).then_some(level.min(3)), ..pending }
}

/// What happened to the editor, as far as pending choices care.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The caret moved, was clicked, or a selection was made or changed.
    Moved,
    /// Text was deleted, cut, or replaced by nothing outside a composition.
    Deleted,
    /// Text was typed. `composing` while an input method is still working.
    Typed { composing: bool },
    Enter,
    Pasted,
    /// Another text was loaded, undo ran, codes were toggled, or focus left.
    Reset,
}

pub fn after(pending: Pending, event: Event) -> Pending {
    match event {
        Event::Moved | Event::Deleted | Event::Pasted | Event::Reset => Pending::default(),
        // While composing, every update replaces the same text and must get
        // the same style, so nothing is used up.
        Event::Typed { composing: true } => pending,
        // The line has text now, and typing goes on in the same bold and italic.
        Event::Typed { composing: false } => Pending { heading: None, ..pending },
        // The new line is a body line. Bold and italic carry over.
        Event::Enter => Pending { heading: None, ..pending },
    }
}

pub fn is_empty(pending: &Pending) -> bool {
    *pending == Pending::default()
}

/// What the menu shows. `caret` is true when nothing is selected, the only
/// time a pending choice counts.
pub fn format_for(state: StyleState, pending: Pending, caret: bool, reveal: bool) -> Format {
    let pending = if caret { pending } else { Pending::default() };
    Format {
        enabled: !reveal,
        bold: pending.bold.unwrap_or(state.bold),
        italic: pending.italic.unwrap_or(state.italic),
        heading: match pending.heading {
            Some(level) => Some(level),
            None => state.heading,
        },
        list: state.list,
        selection: false,
        in_comment: false,
        proofing: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lists::ListKind;

    const PLAIN: StyleState = StyleState { bold: false, italic: false, heading: Some(0), list: Some(ListKind::None) };
    const BOLD: StyleState = StyleState { bold: true, italic: false, heading: Some(0), list: Some(ListKind::None) };

    #[test]
    fn bold_sets_a_choice_and_bold_again_cancels_it() {
        let once = choose_inline(Pending::default(), Inline::Bold, PLAIN);
        assert_eq!(once.bold, Some(true));
        assert_eq!(choose_inline(once, Inline::Bold, PLAIN), Pending::default());
    }

    #[test]
    fn inside_bold_text_the_first_choice_turns_bold_off() {
        let once = choose_inline(Pending::default(), Inline::Bold, BOLD);
        assert_eq!(once.bold, Some(false));
        assert_eq!(choose_inline(once, Inline::Bold, BOLD), Pending::default());
    }

    #[test]
    fn bold_and_italic_choices_are_kept_apart() {
        let p = choose_inline(Pending::default(), Inline::Bold, PLAIN);
        let p = choose_inline(p, Inline::Italic, PLAIN);
        assert_eq!((p.bold, p.italic), (Some(true), Some(true)));
        let p = choose_inline(p, Inline::Bold, PLAIN);
        assert_eq!((p.bold, p.italic), (None, Some(true)));
    }

    #[test]
    fn a_heading_on_an_empty_line_waits_and_body_text_is_no_choice() {
        assert_eq!(choose_heading_on_empty_line(Pending::default(), 2).heading, Some(2));
        let p = Pending { heading: Some(2), ..Pending::default() };
        assert_eq!(choose_heading_on_empty_line(p, 0).heading, None);
        assert_eq!(choose_heading_on_empty_line(Pending::default(), 9).heading, Some(3));
    }

    #[test]
    fn moving_deleting_pasting_and_resetting_clear_everything() {
        let p = Pending { bold: Some(true), italic: Some(false), heading: Some(1) };
        for event in [Event::Moved, Event::Deleted, Event::Pasted, Event::Reset] {
            assert!(is_empty(&after(p, event)), "{event:?}");
        }
    }

    #[test]
    fn typing_keeps_bold_and_italic_and_uses_up_the_heading() {
        let p = Pending { bold: Some(true), italic: None, heading: Some(1) };
        assert_eq!(after(p, Event::Typed { composing: false }), Pending { heading: None, ..p });
        assert_eq!(after(p, Event::Typed { composing: true }), p);
    }

    #[test]
    fn enter_keeps_bold_and_italic_for_the_new_line() {
        let p = Pending { bold: Some(true), italic: Some(true), heading: Some(2) };
        assert_eq!(after(p, Event::Enter), Pending { heading: None, ..p });
    }

    #[test]
    fn the_menu_shows_the_choice_over_the_text_and_ignores_it_with_a_selection() {
        let p = Pending { bold: Some(true), italic: None, heading: Some(3) };
        let f = format_for(PLAIN, p, true, false);
        assert_eq!((f.enabled, f.bold, f.italic, f.heading), (true, true, false, Some(3)));
        let f = format_for(PLAIN, p, false, false);
        assert_eq!((f.bold, f.heading), (false, Some(0)));
    }

    #[test]
    fn revealed_codes_switch_the_menu_off() {
        assert!(!format_for(PLAIN, Pending::default(), true, true).enabled);
    }

    #[test]
    fn mixed_lines_show_no_heading() {
        let mixed = StyleState { heading: None, ..PLAIN };
        assert_eq!(format_for(mixed, Pending::default(), false, false).heading, None);
    }
}
