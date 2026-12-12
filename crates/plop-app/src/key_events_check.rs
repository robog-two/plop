//! Which keys make the editor tell the app that typing happened.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Focusable, TestAppContext, VisualTestContext};

use crate::editor::{self, Editor, EditorEvent};
use crate::theme::Theme;

fn keys_seen(keystrokes: &str, text: &str) -> usize {
    let mut cx = TestAppContext::single();
    let count = Rc::new(RefCell::new(0usize));
    cx.update(|cx| cx.bind_keys(editor::key_bindings()));
    let window = cx.add_window(|window, cx| {
        let theme = Theme::for_appearance(window.appearance());
        Editor::new(text, theme, cx)
    });
    let editor = window.root(&mut cx).unwrap();
    let seen = count.clone();
    cx.update(|cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| {
            if *event == EditorEvent::Key {
                *seen.borrow_mut() += 1;
            }
        })
        .detach();
    });
    let mut vcx = VisualTestContext::from_window(window.into(), &cx);
    vcx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    vcx.simulate_keystrokes(keystrokes);
    let n = *count.borrow();
    n
}

#[test]
fn a_letter_counts_as_a_key() {
    assert!(keys_seen("a", "hello") > 0);
}

#[test]
fn backspace_counts_as_a_key() {
    assert!(keys_seen("backspace", "hello") > 0);
}

#[test]
fn enter_counts_as_a_key() {
    assert!(keys_seen("enter", "hello") > 0);
}
