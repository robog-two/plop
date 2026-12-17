//! The keys and menu commands that every small text field shares: the comment
//! bubble's field and the Find and Replace boxes. A field says what each one
//! does to its text by implementing `Editable`, and `bind` listens for them
//! all. The logic itself is in `plop_app::textinput`.

use gpui::{actions, prelude::*, Context, Div, KeyBinding, Stateful, Window};
use plop_app::textinput::{Motion, Unit};

actions!(
    field_keys,
    [
        MoveLeft, MoveRight, MoveWordLeft, MoveWordRight, MoveLineStart, MoveLineEnd, MoveUp, MoveDown, MoveStart, MoveEnd,
        ExtendLeft, ExtendRight, ExtendWordLeft, ExtendWordRight, ExtendLineStart, ExtendLineEnd, ExtendUp, ExtendDown,
        ExtendStart, ExtendEnd, DeleteBack, DeleteBackWord, DeleteBackLine, DeleteForward, DeleteForwardWord,
        DeleteForwardLine
    ]
);

/// The keys for one field, which has the key context `ctx`.
pub fn key_bindings(ctx: &'static str) -> Vec<KeyBinding> {
    let c = Some(ctx);
    vec![
        KeyBinding::new("left", MoveLeft, c),
        KeyBinding::new("right", MoveRight, c),
        KeyBinding::new("alt-left", MoveWordLeft, c),
        KeyBinding::new("alt-right", MoveWordRight, c),
        KeyBinding::new("cmd-left", MoveLineStart, c),
        KeyBinding::new("cmd-right", MoveLineEnd, c),
        KeyBinding::new("home", MoveLineStart, c),
        KeyBinding::new("end", MoveLineEnd, c),
        KeyBinding::new("up", MoveUp, c),
        KeyBinding::new("down", MoveDown, c),
        KeyBinding::new("cmd-up", MoveStart, c),
        KeyBinding::new("cmd-down", MoveEnd, c),
        KeyBinding::new("shift-left", ExtendLeft, c),
        KeyBinding::new("shift-right", ExtendRight, c),
        KeyBinding::new("shift-alt-left", ExtendWordLeft, c),
        KeyBinding::new("shift-alt-right", ExtendWordRight, c),
        KeyBinding::new("shift-cmd-left", ExtendLineStart, c),
        KeyBinding::new("shift-cmd-right", ExtendLineEnd, c),
        KeyBinding::new("shift-home", ExtendLineStart, c),
        KeyBinding::new("shift-end", ExtendLineEnd, c),
        KeyBinding::new("shift-up", ExtendUp, c),
        KeyBinding::new("shift-down", ExtendDown, c),
        KeyBinding::new("shift-cmd-up", ExtendStart, c),
        KeyBinding::new("shift-cmd-down", ExtendEnd, c),
        KeyBinding::new("backspace", DeleteBack, c),
        KeyBinding::new("alt-backspace", DeleteBackWord, c),
        KeyBinding::new("cmd-backspace", DeleteBackLine, c),
        KeyBinding::new("delete", DeleteForward, c),
        KeyBinding::new("alt-delete", DeleteForwardWord, c),
        KeyBinding::new("cmd-delete", DeleteForwardLine, c),
    ]
}

/// What a field does for the shared keys and for the Edit menu.
pub trait Editable: Sized + 'static {
    fn motion(&mut self, motion: Motion, extend: bool, window: &mut Window, cx: &mut Context<Self>);
    fn delete(&mut self, forward: bool, unit: Unit, window: &mut Window, cx: &mut Context<Self>);
    fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn copy(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>);
    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>);
}

/// Listens on `el` for the shared keys and the menu's Select All, Copy, Cut,
/// Paste, Undo and Redo, and passes them to the field.
pub fn bind<T: Editable>(el: Stateful<Div>, cx: &mut Context<T>) -> Stateful<Div> {
    let mv = |m: Motion, extend: bool| move |this: &mut T, window: &mut Window, cx: &mut Context<T>| this.motion(m, extend, window, cx);
    let del = |forward: bool, u: Unit| move |this: &mut T, window: &mut Window, cx: &mut Context<T>| this.delete(forward, u, window, cx);
    macro_rules! on {
        ($el:expr, $action:ty, $f:expr) => {{
            let f = $f;
            $el.on_action(cx.listener(move |this: &mut T, _: &$action, window, cx| f(this, window, cx)))
        }};
    }
    let el = on!(el, MoveLeft, mv(Motion::Left, false));
    let el = on!(el, MoveRight, mv(Motion::Right, false));
    let el = on!(el, MoveWordLeft, mv(Motion::WordLeft, false));
    let el = on!(el, MoveWordRight, mv(Motion::WordRight, false));
    let el = on!(el, MoveLineStart, mv(Motion::LineStart, false));
    let el = on!(el, MoveLineEnd, mv(Motion::LineEnd, false));
    let el = on!(el, MoveUp, mv(Motion::Up, false));
    let el = on!(el, MoveDown, mv(Motion::Down, false));
    let el = on!(el, MoveStart, mv(Motion::Start, false));
    let el = on!(el, MoveEnd, mv(Motion::End, false));
    let el = on!(el, ExtendLeft, mv(Motion::Left, true));
    let el = on!(el, ExtendRight, mv(Motion::Right, true));
    let el = on!(el, ExtendWordLeft, mv(Motion::WordLeft, true));
    let el = on!(el, ExtendWordRight, mv(Motion::WordRight, true));
    let el = on!(el, ExtendLineStart, mv(Motion::LineStart, true));
    let el = on!(el, ExtendLineEnd, mv(Motion::LineEnd, true));
    let el = on!(el, ExtendUp, mv(Motion::Up, true));
    let el = on!(el, ExtendDown, mv(Motion::Down, true));
    let el = on!(el, ExtendStart, mv(Motion::Start, true));
    let el = on!(el, ExtendEnd, mv(Motion::End, true));
    let el = on!(el, DeleteBack, del(false, Unit::Char));
    let el = on!(el, DeleteBackWord, del(false, Unit::Word));
    let el = on!(el, DeleteBackLine, del(false, Unit::Line));
    let el = on!(el, DeleteForward, del(true, Unit::Char));
    let el = on!(el, DeleteForwardWord, del(true, Unit::Word));
    let el = on!(el, DeleteForwardLine, del(true, Unit::Line));
    let el = on!(el, crate::editor::SelectAll, T::select_all);
    let el = on!(el, crate::editor::Copy, T::copy);
    let el = on!(el, crate::editor::Cut, T::cut);
    let el = on!(el, crate::editor::Paste, T::paste);
    let el = on!(el, crate::Undo, T::undo);
    on!(el, crate::Redo, T::redo)
}
