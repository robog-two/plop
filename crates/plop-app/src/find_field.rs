//! The keys and text of the Find in Document panel. Like the comment field it
//! is not drawn itself: the panel draws the two texts and their carets from
//! what this holds, and this element takes the keys and the input method's
//! text. The text stays when the panel closes, so the next search starts with
//! the last one.

use std::ops::Range;

use gpui::{
    actions, canvas, div, prelude::*, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, KeyBinding, Pixels, Point, UTF16Selection, Window,
};
use plop_app::comment_input::Input;
use plop_app::find::Step;

actions!(
    find_field,
    [
        FindBackspace, FindDelete, FindLeft, FindRight, FindHome, FindEnd, FindSubmit, FindPrevious, FindCancel,
        FindSwitch
    ]
);

/// Keys for the panel. Return goes to the next match, Shift+Return to the
/// previous one, Escape closes and Tab moves between the two fields.
pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some("FindField");
    vec![
        KeyBinding::new("backspace", FindBackspace, ctx),
        KeyBinding::new("delete", FindDelete, ctx),
        KeyBinding::new("left", FindLeft, ctx),
        KeyBinding::new("right", FindRight, ctx),
        KeyBinding::new("cmd-left", FindHome, ctx),
        KeyBinding::new("cmd-right", FindEnd, ctx),
        KeyBinding::new("home", FindHome, ctx),
        KeyBinding::new("end", FindEnd, ctx),
        KeyBinding::new("enter", FindSubmit, ctx),
        KeyBinding::new("shift-enter", FindPrevious, ctx),
        KeyBinding::new("escape", FindCancel, ctx),
        KeyBinding::new("tab", FindSwitch, ctx),
        KeyBinding::new("shift-tab", FindSwitch, ctx),
    ]
}

/// The two text fields of the panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Find,
    Replace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FindEvent {
    /// The text to search for changed.
    Query,
    /// The panel needs drawing again, for another text or caret.
    Redraw,
    /// Return or Shift+Return in the find field.
    Step(Step),
    /// Return in the replace field.
    Replace,
    /// Tab was pressed.
    Switch,
    /// Escape was pressed.
    Close,
}

pub struct FindField {
    focus: FocusHandle,
    find: Input,
    replace: Input,
    active: Which,
}

impl EventEmitter<FindEvent> for FindField {}

impl FindField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        FindField { focus: cx.focus_handle(), find: Input::new(), replace: Input::new(), active: Which::Find }
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn query(&self) -> &str {
        self.find.text()
    }

    pub fn replacement(&self) -> &str {
        self.replace.text()
    }

    pub fn input(&self, which: Which) -> &Input {
        match which {
            Which::Find => &self.find,
            Which::Replace => &self.replace,
        }
    }

    pub fn active(&self) -> Which {
        self.active
    }

    /// Sets both texts, for development snapshots.
    #[cfg(feature = "snapshot")]
    pub fn set_texts(&mut self, find: &str, replace: &str) {
        self.find.replace(None, find);
        self.replace.replace(None, replace);
    }

    /// Takes the keyboard for one of the fields.
    pub fn activate(&mut self, which: Which, window: &mut Window, cx: &mut Context<Self>) {
        self.active = which;
        window.focus(&self.focus, cx);
        window.notify_text_input_changed(&self.focus);
        cx.emit(FindEvent::Redraw);
        cx.notify();
    }

    fn input_mut(&mut self) -> &mut Input {
        match self.active {
            Which::Find => &mut self.find,
            Which::Replace => &mut self.replace,
        }
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Input)) {
        let before = self.find.text().to_string();
        change(self.input_mut());
        window.notify_text_input_changed(&self.focus);
        cx.emit(if self.find.text() != before { FindEvent::Query } else { FindEvent::Redraw });
        cx.notify();
    }

    fn backspace(&mut self, _: &FindBackspace, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::backspace);
    }

    fn delete(&mut self, _: &FindDelete, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::delete);
    }

    fn left(&mut self, _: &FindLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::left);
    }

    fn right(&mut self, _: &FindRight, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::right);
    }

    fn home(&mut self, _: &FindHome, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::home);
    }

    fn end(&mut self, _: &FindEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::end);
    }

    fn submit(&mut self, _: &FindSubmit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(match self.active {
            Which::Find => FindEvent::Step(Step::Next),
            Which::Replace => FindEvent::Replace,
        });
    }

    fn previous(&mut self, _: &FindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FindEvent::Step(Step::Previous));
    }

    fn cancel(&mut self, _: &FindCancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FindEvent::Close);
    }

    /// Tab moves to the other field. The panel decides whether it is open.
    fn switch(&mut self, _: &FindSwitch, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FindEvent::Switch);
    }

    fn paste(&mut self, _: &crate::editor::Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        self.replace_text_in_range(None, &text, window, cx);
    }

    /// Undo and Redo belong to the document, which the field must not change.
    fn ignore_undo(&mut self, _: &crate::Undo, _: &mut Window, _: &mut Context<Self>) {}

    fn ignore_redo(&mut self, _: &crate::Redo, _: &mut Window, _: &mut Context<Self>) {}
}

impl Render for FindField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let field = cx.entity();
        div()
            .id("find_field")
            .key_context("FindField")
            .track_focus(&self.focus)
            .absolute()
            .size_0()
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::switch))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::ignore_undo))
            .on_action(cx.listener(Self::ignore_redo))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        window.handle_input(&focus, ElementInputHandler::new(bounds, field.clone()), cx);
                    },
                )
                .absolute()
                .size_0(),
            )
    }
}

impl EntityInputHandler for FindField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let (text, used) = self.input(self.active).slice_utf16(&range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let input = self.input(self.active);
        let at = input.to_utf16(input.cursor());
        Some(UTF16Selection { range: at..at, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let input = self.input(self.active);
        input.marked().map(|r| input.to_utf16(r.start)..input.to_utf16(r.end))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::unmark);
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |input| input.replace_utf16(range_utf16, new_text));
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |input| input.replace_and_mark_utf16(range_utf16, new_text, new_selected_utf16));
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}
