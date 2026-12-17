//! The keys and text of the Find in Document panel. Like the comment field it
//! is not drawn itself: the panel draws the two texts and their carets from
//! what this holds, and this element takes the keys and the input method's
//! text. The text stays when the panel closes, so the next search starts with
//! the last one.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    actions, canvas, div, prelude::*, Bounds, Context, ElementInputHandler, EntityInputHandler, EventEmitter,
    ClipboardItem, FocusHandle, KeyBinding, Pixels, Point, UTF16Selection, Window,
};
use plop_app::comment_input::Input;
use plop_app::find::Step;
use plop_app::textinput::{Motion, Unit};

use crate::field_keys::Editable;

actions!(find_field, [FindSubmit, FindPrevious, FindCancel, FindSwitch]);

/// Keys for the panel. Return goes to the next match, Shift+Return to the
/// previous one, Escape closes and Tab moves between the two fields. The keys
/// for moving and deleting are the ones every text field has.
pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some("FindField");
    let mut keys = crate::field_keys::key_bindings("FindField");
    keys.extend([
        KeyBinding::new("enter", FindSubmit, ctx),
        KeyBinding::new("shift-enter", FindPrevious, ctx),
        KeyBinding::new("escape", FindCancel, ctx),
        KeyBinding::new("tab", FindSwitch, ctx),
        KeyBinding::new("shift-tab", FindSwitch, ctx),
    ]);
    keys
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
    /// Where each field's text starts and how big its room is, set when the
    /// panel is drawn, so the mouse can be mapped to a character.
    pub(crate) areas: [Rc<Cell<Bounds<Pixels>>>; 2],
    /// How far each field's text is scrolled to the left, in pixels.
    pub(crate) scroll: [Cell<f32>; 2],
    /// The field a mouse press started a drag in, what the press selected, and its click count.
    dragging: Option<(Which, Range<usize>, usize)>,
}

impl EventEmitter<FindEvent> for FindField {}

impl FindField {
    pub fn new(cx: &mut Context<Self>) -> Self {
        FindField {
            focus: cx.focus_handle(),
            find: Input::new(),
            replace: Input::new(),
            active: Which::Find,
            areas: Default::default(),
            scroll: Default::default(),
            dragging: None,
        }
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

    pub(crate) fn slot(which: Which) -> usize {
        which as usize
    }

    /// Selects everything in a field, as Tab and Cmd+F do.
    pub fn select_all_of(&mut self, which: Which, cx: &mut Context<Self>) {
        match which {
            Which::Find => self.find.select_all(),
            Which::Replace => self.replace.select_all(),
        }
        cx.emit(FindEvent::Redraw);
        cx.notify();
    }

    /// A mouse press in a field: the caret goes to `at`, a double click selects
    /// the word there and a triple click the whole text. Starts a drag.
    pub fn press(&mut self, which: Which, at: usize, clicks: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.activate(which, window, cx);
        let origin = self.input_mut().press(at, clicks, extend);
        self.dragging = Some((which, origin, clicks));
        window.notify_text_input_changed(&self.focus);
        cx.emit(FindEvent::Redraw);
        cx.notify();
    }

    /// The pointer moved with the button down: extends the selection.
    pub fn drag_to(&mut self, at: impl FnOnce(Which, &Input) -> usize, cx: &mut Context<Self>) {
        let Some((which, origin, clicks)) = self.dragging.clone() else { return };
        let to = at(which, self.input(which));
        let input = match which {
            Which::Find => &mut self.find,
            Which::Replace => &mut self.replace,
        };
        input.drag(origin, to, clicks);
        cx.emit(FindEvent::Redraw);
        cx.notify();
    }

    pub fn dragging(&self) -> Option<Which> {
        self.dragging.as_ref().map(|d| d.0)
    }

    pub fn end_drag(&mut self) {
        self.dragging = None;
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

}

impl Editable for FindField {
    fn motion(&mut self, motion: Motion, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        // One line, so Up and Down go to its ends and nothing is measured.
        self.edit(window, cx, |input| input.apply(motion, extend, &[], &|_| 0.0));
    }

    fn delete(&mut self, forward: bool, unit: Unit, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |input| if forward { input.delete_by(unit, &[]) } else { input.backspace_by(unit, &[]) });
    }

    fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, Input::select_all);
    }

    fn copy(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = self.input(self.active).copied() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut cut = None;
        self.edit(window, cx, |input| cut = input.cut());
        if let Some(text) = cut {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        self.edit(window, cx, |input| input.paste(&text));
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |input| {
            input.undo();
        });
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(window, cx, |input| {
            input.redo();
        });
    }
}

impl Render for FindField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focus = self.focus.clone();
        let field = cx.entity();
        let field_div = div().id("find_field").key_context("FindField").track_focus(&self.focus).absolute().size_0();
        crate::field_keys::bind(field_div, cx)
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(Self::switch))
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
        let range = input.selection();
        Some(UTF16Selection {
            range: input.to_utf16(range.start)..input.to_utf16(range.end),
            reversed: input.anchor() > input.cursor(),
        })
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
