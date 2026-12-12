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

fn actions_seen(text: &str, select: std::ops::Range<usize>, run: impl FnOnce(&mut VisualTestContext)) -> usize {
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
    editor.update(&mut vcx, |e, _| e.select_for_test(select));
    run(&mut vcx);
    let n = *count.borrow();
    n
}

#[test]
fn delete_counts_as_a_key() {
    assert!(actions_seen("hello", 0..0, |v| v.simulate_keystrokes("delete")) > 0);
}

#[test]
fn cut_and_paste_count_as_keys() {
    assert!(actions_seen("hello", 0..2, |v| v.dispatch_action(editor::Cut)) > 0);
    assert!(
        actions_seen("hello", 0..0, |v| {
            v.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("x".into())));
            v.dispatch_action(editor::Paste);
        }) > 0
    );
}

#[test]
fn moving_the_caret_is_not_editing() {
    for keys in ["left", "right", "home", "end", "shift-left", "cmd-left"] {
        assert_eq!(actions_seen("hello", 2..2, |v| v.simulate_keystrokes(keys)), 0, "{keys}");
    }
}

#[test]
fn a_letter_counts_as_a_key() {
    assert!(keys_seen("a", "hello") > 0);
}

#[test]
fn backspace_counts_as_a_key() {
    // The caret starts at the beginning, where Backspace has nothing to delete.
    assert!(actions_seen("hello", 5..5, |v| v.simulate_keystrokes("backspace")) > 0);
    assert_eq!(keys_seen("backspace", "hello"), 0, "Backspace at the start deletes nothing");
}

#[test]
fn enter_counts_as_a_key() {
    assert!(keys_seen("enter", "hello") > 0);
}
