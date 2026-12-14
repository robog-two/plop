//! The Format commands in a real editor: what they write, which events they
//! send, and how typing and composing follow them.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Entity, Focusable, TestAppContext, VisualTestContext};
use plop_app::tags::{normalize, parse};
use plop_store::Store;

use crate::editor::{self, Editor, EditorEvent};
use crate::theme::Theme;

struct Setup {
    vcx: VisualTestContext,
    editor: Entity<Editor>,
    events: Rc<RefCell<Vec<EditorEvent>>>,
}

fn setup(text: &str, select: std::ops::Range<usize>) -> Setup {
    let mut cx = TestAppContext::single();
    cx.update(|cx| cx.bind_keys(editor::key_bindings()));
    let window = cx.add_window(|window, cx| {
        let theme = Theme::for_appearance(window.appearance());
        Editor::new(text, theme, cx)
    });
    let editor = window.root(&mut cx).unwrap();
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    cx.update(|cx| {
        cx.subscribe(&editor, move |_, event: &EditorEvent, _| seen.borrow_mut().push(event.clone())).detach();
    });
    let mut vcx = VisualTestContext::from_window(window.into(), &cx);
    vcx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    editor.update(&mut vcx, |e, _| e.select_for_test(select));
    Setup { vcx, editor, events }
}

impl Setup {
    fn raw(&mut self) -> String {
        self.editor.update(&mut self.vcx, |e, _| e.raw().to_string())
    }

    fn keys(&self) -> usize {
        self.events.borrow().iter().filter(|e| **e == EditorEvent::Key).count()
    }

    fn type_text(&mut self, text: &str) {
        self.vcx.simulate_input(text);
    }

    /// Calls the input method the way the system does while composing.
    fn compose(&mut self, text: &str, done: bool) {
        self.editor.update_in(&mut self.vcx, |e, window, cx| {
            use gpui::EntityInputHandler;
            if done {
                e.replace_text_in_range(None, text, window, cx);
            } else {
                e.replace_and_mark_text_in_range(None, text, None, window, cx);
            }
        });
    }
}

#[test]
fn bold_on_a_selection_styles_it_and_keeps_the_selection() {
    let mut s = setup("hello world", 6..11);
    s.vcx.dispatch_action(editor::Bold);
    assert_eq!(s.raw(), "hello <Bold>world</Bold>");
    assert_eq!(s.keys(), 1);
    assert_eq!(s.editor.update(&mut s.vcx, |e, _| e.selection()), 6..11);
    assert_eq!(s.editor.update(&mut s.vcx, |e, _| e.visible_text().to_string()), "hello world");
    assert!(s.events.borrow().iter().any(|e| matches!(e, EditorEvent::Format(f) if f.bold)));
    // Again takes it off.
    s.vcx.dispatch_action(editor::Bold);
    assert_eq!(s.raw(), "hello world");
    assert_eq!(s.keys(), 2);
}

#[test]
fn a_command_that_changes_nothing_sends_no_edit() {
    let mut s = setup("hello", 0..5);
    s.vcx.dispatch_action(editor::BodyText);
    assert_eq!(s.keys(), 0);
    // An empty selection on an empty line only waits.
    let mut s = setup("", 0..0);
    s.vcx.dispatch_action(editor::Bold);
    assert_eq!(s.keys(), 0);
}

#[test]
fn commands_do_nothing_while_codes_are_revealed() {
    let mut s = setup("hello", 0..5);
    s.editor.update_in(&mut s.vcx, |e, window, cx| e.toggle_reveal(window, cx));
    s.vcx.dispatch_action(editor::Bold);
    s.vcx.dispatch_action(editor::Heading1);
    assert_eq!(s.raw(), "hello");
    assert_eq!(s.keys(), 0);
    assert!(!s.editor.update(&mut s.vcx, |e, _| e.format().enabled));
}

#[test]
fn headings_change_the_line_at_the_caret_at_once() {
    let mut s = setup("one\ntwo", 5..5);
    s.vcx.dispatch_action(editor::Heading2);
    assert_eq!(s.raw(), "one\n<H2>two</H2>");
    assert_eq!(s.editor.update(&mut s.vcx, |e, _| e.format().heading), Some(2));
    s.vcx.dispatch_action(editor::BodyText);
    assert_eq!(s.raw(), "one\ntwo");
}

#[test]
fn cmd_b_then_typing_is_bold_and_keeps_going() {
    let mut s = setup("ab", 1..1);
    s.vcx.dispatch_action(editor::Bold);
    assert_eq!(s.raw(), "ab");
    assert_eq!(s.keys(), 0);
    assert!(s.editor.update(&mut s.vcx, |e, _| e.format().bold));
    s.type_text("xy");
    assert_eq!(s.raw(), "a<Bold>xy</Bold>b");
}

#[test]
fn bold_twice_cancels_the_choice() {
    let mut s = setup("ab", 1..1);
    s.vcx.dispatch_action(editor::Bold);
    s.vcx.dispatch_action(editor::Bold);
    s.type_text("x");
    assert_eq!(s.raw(), "axb");
}

#[test]
fn moving_the_caret_drops_the_choice() {
    let mut s = setup("ab", 1..1);
    s.vcx.dispatch_action(editor::Bold);
    s.vcx.simulate_keystrokes("right");
    s.type_text("x");
    assert_eq!(s.raw(), "abx");
    assert!(!s.editor.update(&mut s.vcx, |e, _| e.format().bold));
}

#[test]
fn enter_keeps_a_pending_bold_for_the_new_line() {
    let mut s = setup("ab", 2..2);
    s.vcx.dispatch_action(editor::Bold);
    s.vcx.simulate_keystrokes("enter");
    s.type_text("c");
    assert_eq!(s.raw(), "ab\n<Bold>c</Bold>");
}

#[test]
fn pasting_ignores_and_clears_pending_bold() {
    let mut s = setup("ab", 2..2);
    s.vcx.dispatch_action(editor::Bold);
    s.vcx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("zz".into())));
    s.vcx.dispatch_action(editor::Paste);
    assert_eq!(s.raw(), "abzz");
    s.type_text("c");
    assert_eq!(s.raw(), "abzzc");
}

#[test]
fn a_heading_on_an_empty_line_waits_for_the_first_text() {
    let mut s = setup("one\n\ntwo", 4..4);
    s.vcx.dispatch_action(editor::Heading1);
    assert_eq!(s.raw(), "one\n\ntwo");
    assert_eq!(s.keys(), 0);
    assert_eq!(s.editor.update(&mut s.vcx, |e, _| e.format().heading), Some(1));
    s.type_text("Title");
    assert_eq!(s.raw(), "one\n<H1>Title</H1>\ntwo");
    // Typing on carries on in the heading.
    s.type_text("s");
    assert_eq!(s.raw(), "one\n<H1>Titles</H1>\ntwo");
}

#[test]
fn a_waiting_heading_is_dropped_when_the_caret_moves() {
    let mut s = setup("one\n\ntwo", 4..4);
    s.vcx.dispatch_action(editor::Heading1);
    s.vcx.simulate_keystrokes("right");
    s.vcx.simulate_keystrokes("left");
    s.type_text("x");
    assert_eq!(s.raw(), "one\nx\ntwo");
}

#[test]
fn a_composition_with_pending_bold_is_bold_all_the_way() {
    let mut s = setup("ab", 1..1);
    s.vcx.dispatch_action(editor::Bold);
    s.compose("e", false);
    assert_eq!(s.raw(), "a<Bold>e</Bold>b");
    s.compose("\u{e9}", false);
    assert_eq!(s.raw(), "a<Bold>\u{e9}</Bold>b");
    s.compose("\u{e9}", true);
    assert_eq!(s.raw(), "a<Bold>\u{e9}</Bold>b");
    s.type_text("x");
    assert_eq!(s.raw(), "a<Bold>\u{e9}x</Bold>b");
}

#[test]
fn a_composition_after_a_waiting_heading_ends_up_in_the_heading() {
    let mut s = setup("", 0..0);
    s.vcx.dispatch_action(editor::Heading3);
    s.compose("n", false);
    s.compose("\u{f1}", false);
    s.compose("\u{f1}", true);
    assert_eq!(s.raw(), "<H3>\u{f1}</H3>");
}

#[test]
fn a_shortcut_during_composition_does_nothing() {
    let mut s = setup("ab", 1..1);
    s.compose("e", false);
    let before = s.raw();
    s.vcx.dispatch_action(editor::Bold);
    s.vcx.dispatch_action(editor::Heading1);
    assert_eq!(s.raw(), before);
    s.compose("\u{e9}", true);
    s.type_text("x");
    assert_eq!(s.raw(), "a\u{e9}xb");
}

#[test]
fn losing_focus_drops_the_choice() {
    let mut s = setup("ab", 1..1);
    s.vcx.dispatch_action(editor::Bold);
    s.editor.update(&mut s.vcx, |e, cx| e.lost_focus(cx));
    s.type_text("x");
    assert_eq!(s.raw(), "axb");
}

#[test]
fn the_menu_event_only_fires_when_the_state_changes() {
    let mut s = setup("hello", 0..0);
    s.vcx.simulate_keystrokes("right");
    s.vcx.simulate_keystrokes("right");
    s.vcx.simulate_keystrokes("left");
    let formats = s.events.borrow().iter().filter(|e| matches!(e, EditorEvent::Format(_))).count();
    assert_eq!(formats, 1, "caret moves in plain text change nothing for the menu");
}

#[test]
fn styled_text_survives_a_save_and_reopen() {
    let mut s = setup("one two three\nfour", 4..7);
    s.vcx.dispatch_action(editor::Bold);
    s.editor.update(&mut s.vcx, |e, _| e.select_for_test(8..13));
    s.vcx.dispatch_action(editor::Italic);
    s.editor.update(&mut s.vcx, |e, _| e.select_for_test(14..14));
    s.vcx.dispatch_action(editor::Heading1);
    let raw = s.raw();
    let before = parse(&normalize(&raw));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("styled.plop");
    {
        let mut store = Store::create(&path).unwrap();
        store.save_text(&raw).unwrap();
    }
    let reopened = Store::open(&path).unwrap().load_text().unwrap();
    assert_eq!(reopened, raw);
    let after = parse(&normalize(&reopened));
    assert_eq!(after.vis, before.vis);
    assert_eq!(after.atoms.iter().map(|a| a.style.clone()).collect::<Vec<_>>(), before.atoms.iter().map(|a| a.style.clone()).collect::<Vec<_>>());
    assert!(raw.contains("<Bold>two</Bold>") && raw.contains("<Italic>three</Italic>") && raw.contains("<H1>four</H1>"), "{raw}");
}

#[test]
fn copy_then_paste_keeps_styles_and_other_apps_get_plain_text() {
    let mut s = setup("one <Bold>two</Bold> three\n<H1>Head</H1>", 4..7);
    s.vcx.dispatch_action(editor::Copy);
    let item = s.vcx.read_from_clipboard().unwrap();
    assert_eq!(item.text().as_deref(), Some("two"));
    assert!(!item.text().unwrap().contains('<'), "plain text has no tags");
    s.editor.update(&mut s.vcx, |e, _| e.select_for_test(0..0));
    let keys = s.keys();
    s.vcx.dispatch_action(editor::Paste);
    assert_eq!(s.raw(), "<Bold>two</Bold>one <Bold>two</Bold> three\n<H1>Head</H1>");
    assert_eq!(s.keys(), keys + 1);
    assert_eq!(s.editor.update(&mut s.vcx, |e, _| e.selection()), 3..3);

    // Cut keeps styles too, and a whole heading line pasted on an empty line stays a heading.
    s.editor.update(&mut s.vcx, |e, _| e.select_for_test(17..21));
    s.vcx.dispatch_action(editor::Cut);
    assert_eq!(s.vcx.read_from_clipboard().unwrap().text().as_deref(), Some("Head"));
    assert_eq!(s.raw(), "<Bold>two</Bold>one <Bold>two</Bold> three\n");
    s.vcx.dispatch_action(editor::Paste);
    assert_eq!(s.raw(), "<Bold>two</Bold>one <Bold>two</Bold> three\n<H1>Head</H1>");
}

#[test]
fn metadata_from_another_app_or_for_other_text_is_ignored() {
    let mut s = setup("ab", 1..1);
    let zed = gpui::ClipboardItem::new_string_with_metadata("<Bold>x</Bold>".into(), "{\"selections\":[]}".into());
    s.vcx.write_to_clipboard(zed);
    s.vcx.dispatch_action(editor::Paste);
    // Plain text from elsewhere stays literal text.
    assert_eq!(s.raw(), "a&lt;Bold>x&lt;/Bold>b");

    // Plop's metadata for text other than the clipboard text is ignored too.
    let mut s = setup("ab", 1..1);
    s.vcx.write_to_clipboard(gpui::ClipboardItem::new_string_with_metadata(
        "x".into(),
        plop_app::styling::clip_metadata("<Bold>y</Bold>"),
    ));
    s.vcx.dispatch_action(editor::Paste);
    assert_eq!(s.raw(), "axb");
}

#[test]
fn reveal_codes_copies_and_pastes_plain_text() {
    let mut s = setup("<Bold>ab</Bold>", 0..6);
    s.editor.update_in(&mut s.vcx, |e, window, cx| e.toggle_reveal(window, cx));
    s.editor.update(&mut s.vcx, |e, _| e.select_for_test(0..6));
    s.vcx.dispatch_action(editor::Copy);
    let item = s.vcx.read_from_clipboard().unwrap();
    assert_eq!(item.text().as_deref(), Some("<Bold>"));
    assert!(item.metadata().is_none());
}

fn format_of(s: &mut Setup) -> plop_app::menu::Format {
    s.editor.update(&mut s.vcx, |e, _| e.format())
}

#[test]
fn the_list_commands_toggle_and_switch_the_lines_touched() {
    use plop_app::lists::ListKind;
    let mut s = setup("one\ntwo\nthree", 0..7);
    s.vcx.dispatch_action(editor::BulletedList);
    assert_eq!(s.raw(), "<Bullet>one</Bullet>\n<Bullet>two</Bullet>\nthree");
    assert_eq!(format_of(&mut s).list, Some(ListKind::Bullet));
    assert_eq!(s.keys(), 1);
    // The other kind switches the type.
    s.vcx.dispatch_action(editor::NumberedList);
    assert_eq!(s.raw(), "<Number>one</Number>\n<Number>two</Number>\nthree");
    assert_eq!(format_of(&mut s).list, Some(ListKind::Number));
    // The same kind again takes the lines out.
    s.vcx.dispatch_action(editor::NumberedList);
    assert_eq!(s.raw(), "one\ntwo\nthree");
    assert_eq!(format_of(&mut s).list, Some(ListKind::None));
    assert_eq!(s.editor.update(&mut s.vcx, |e, _| e.visible_text().to_string()), "one\ntwo\nthree");
}

#[test]
fn a_list_item_can_be_made_on_an_empty_line_and_typed_into() {
    let mut s = setup("one\n", 4..4);
    s.vcx.dispatch_action(editor::BulletedList);
    assert_eq!(s.raw(), "one\n<Bullet></Bullet>");
    s.type_text("two");
    assert_eq!(s.raw(), "one\n<Bullet>two</Bullet>");
}

#[test]
fn return_continues_the_list_and_return_on_an_empty_item_ends_it() {
    let mut s = setup("<Number>one</Number>", 3..3);
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.raw(), "<Number>one</Number>\n<Number></Number>");
    s.type_text("two");
    assert_eq!(s.raw(), "<Number>one</Number>\n<Number>two</Number>");
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.raw(), "<Number>one</Number>\n<Number>two</Number>\n<Number></Number>");
    // The empty item ends the list and leaves an empty line.
    s.vcx.simulate_keystrokes("enter");
    assert_eq!(s.raw(), "<Number>one</Number>\n<Number>two</Number>\n");
    s.type_text("after");
    assert_eq!(s.raw(), "<Number>one</Number>\n<Number>two</Number>\nafter");
}

#[test]
fn backspace_at_the_start_of_an_item_removes_the_list_and_keeps_the_text() {
    let mut s = setup("a\n<Bullet>one</Bullet>", 2..2);
    s.vcx.simulate_keystrokes("backspace");
    assert_eq!(s.raw(), "a\none");
    // In the middle of an item it deletes a character as usual.
    let mut s = setup("<Bullet>one</Bullet>", 2..2);
    s.vcx.simulate_keystrokes("backspace");
    assert_eq!(s.raw(), "<Bullet>oe</Bullet>");
    // On an empty item it removes the list too.
    let mut s = setup("a\n<Bullet></Bullet>", 2..2);
    s.vcx.simulate_keystrokes("backspace");
    assert_eq!(s.raw(), "a\n");
}

#[test]
fn lists_do_nothing_while_codes_are_revealed_and_survive_save_and_reopen() {
    let mut s = setup("one", 0..3);
    s.editor.update_in(&mut s.vcx, |e, window, cx| e.toggle_reveal(window, cx));
    s.vcx.dispatch_action(editor::BulletedList);
    assert_eq!(s.raw(), "one");
    assert_eq!(s.keys(), 0);

    let mut s = setup("one\ntwo\nthree", 0..13);
    s.vcx.dispatch_action(editor::NumberedList);
    s.vcx.simulate_keystrokes("right");
    s.vcx.simulate_keystrokes("enter");
    let raw = s.raw();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lists.plop");
    {
        let mut store = Store::create(&path).unwrap();
        store.save_text(&raw).unwrap();
    }
    let reopened = Store::open(&path).unwrap().load_text().unwrap();
    assert_eq!(reopened, raw);
    let kinds: Vec<_> = parse(&normalize(&reopened)).paragraphs().iter().map(|p| p.list).collect();
    assert_eq!(kinds.len(), 4);
    assert!(kinds.iter().all(|k| *k == plop_app::lists::ListKind::Number), "{kinds:?}");
}
