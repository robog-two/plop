//! The text field for a new comment or a reply.
//!
//! Comment bubbles are windows that never take keyboard focus, so typing goes
//! to the document window, which holds this field. The field is not drawn
//! here. The bubble draws its text and caret from what the document hands it,
//! and this element only takes the keys and the input method's text.

use std::ops::Range;

use gpui::{
    actions, canvas, div, prelude::*, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    FocusHandle, KeyBinding, Pixels, Point, UTF16Selection, Window,
};
use plop_app::comment_input::Input;

actions!(
    comment_field,
    [FieldBackspace, FieldDelete, FieldLeft, FieldRight, FieldHome, FieldEnd, FieldSubmit, FieldCancel]
);

/// Keys for the field. Return posts and Escape cancels.
pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some("CommentField");
    vec![
        KeyBinding::new("backspace", FieldBackspace, ctx),
        KeyBinding::new("delete", FieldDelete, ctx),
        KeyBinding::new("left", FieldLeft, ctx),
        KeyBinding::new("right", FieldRight, ctx),
        KeyBinding::new("cmd-left", FieldHome, ctx),
        KeyBinding::new("cmd-right", FieldEnd, ctx),
        KeyBinding::new("home", FieldHome, ctx),
        KeyBinding::new("end", FieldEnd, ctx),
        KeyBinding::new("enter", FieldSubmit, ctx),
        KeyBinding::new("escape", FieldCancel, ctx),
    ]
}

/// What is being written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The text of a comment that was just added.
    New,
    /// A reply below the replies a comment already has.
    Reply,
}

pub struct Draft {
    /// The comment the text belongs to.
    pub id: u64,
    pub kind: Kind,
    pub input: Input,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldEvent {
    /// The text or the caret changed, or a draft began or ended.
    Changed,
    /// Return was pressed.
    Submit,
    /// Escape was pressed.
    Cancel,
}

pub struct CommentField {
    focus: FocusHandle,
    draft: Option<Draft>,
    /// What the press that began a drag selected, and its click count.
    dragging: Option<(Range<usize>, usize)>,
}

impl EventEmitter<FieldEvent> for CommentField {}

impl CommentField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        CommentField { focus: cx.focus_handle(), draft: None, dragging: None }
    }

    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub fn draft(&self) -> Option<&Draft> {
        self.draft.as_ref()
    }

    /// Starts a draft for a comment and takes the keyboard.
    pub fn begin(&mut self, id: u64, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = Some(Draft { id, kind, input: Input::new() });
        window.focus(&self.focus, cx);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    /// Ends the draft and hands it over. The keyboard is left where it is.
    pub fn finish(&mut self, cx: &mut Context<Self>) -> Option<Draft> {
        let draft = self.draft.take();
        if draft.is_some() {
            cx.emit(FieldEvent::Changed);
            cx.notify();
        }
        draft
    }

    /// A mouse press at byte offset `at` of the text: the caret goes there, or a
    /// double click selects the word and a triple click everything, and a drag begins.
    pub fn press(&mut self, at: usize, clicks: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = &mut self.draft else { return };
        let origin = draft.input.press(at, clicks, extend);
        self.dragging = Some((origin, clicks));
        window.focus(&self.focus, cx);
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    /// The pointer moved to byte offset `at` with the button down.
    pub fn drag_to(&mut self, at: usize, cx: &mut Context<Self>) {
        let (Some(draft), Some((origin, clicks))) = (&mut self.draft, self.dragging.clone()) else { return };
        draft.input.drag(origin, at, clicks);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    pub fn dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn end_drag(&mut self) {
        self.dragging = None;
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut Input)) {
        let Some(draft) = &mut self.draft else { return };
        change(&mut draft.input);
        window.notify_text_input_changed(&self.focus);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn backspace(&mut self, _: &FieldBackspace, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::backspace);
    }

    fn delete(&mut self, _: &FieldDelete, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::delete);
    }

    fn left(&mut self, _: &FieldLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::left);
    }

    fn right(&mut self, _: &FieldRight, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::right);
    }

    fn home(&mut self, _: &FieldHome, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::home);
    }

    fn end(&mut self, _: &FieldEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::end);
    }

    fn submit(&mut self, _: &FieldSubmit, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FieldEvent::Submit);
    }

    fn cancel(&mut self, _: &FieldCancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(FieldEvent::Cancel);
    }

    /// The Paste menu item and Cmd+V.
    fn paste(&mut self, _: &crate::editor::Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        self.replace_text_in_range(None, &text, window, cx);
    }

    /// Undo and Redo belong to the document, which the field must not change.
    fn ignore_undo(&mut self, _: &crate::Undo, _: &mut Window, _: &mut Context<Self>) {}

    fn ignore_redo(&mut self, _: &crate::Redo, _: &mut Window, _: &mut Context<Self>) {}
}

impl Render for CommentField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let field = cx.entity();
        div()
            .id("comment_field")
            .key_context("CommentField")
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
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::ignore_undo))
            .on_action(cx.listener(Self::ignore_redo))
            // Text from the keyboard and input methods comes through here.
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

impl EntityInputHandler for CommentField {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let input = &self.draft.as_ref()?.input;
        let (text, used) = input.slice_utf16(&range_utf16);
        actual_range.replace(used);
        Some(text)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        let input = &self.draft.as_ref()?.input;
        let at = input.to_utf16(input.cursor());
        Some(UTF16Selection { range: at..at, reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let input = &self.draft.as_ref()?.input;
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
