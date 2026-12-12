//! A stray angle bracket in loaded text is shown as a plain character. Editing
//! nearby must not turn it into a hidden tag.

use plop_app::tags::parse;

#[test]
fn deleting_a_space_does_not_turn_literal_brackets_into_a_hidden_tag() {
    let doc = parse("a < b> c");
    assert_eq!(doc.vis, "a < b> c");
    // Delete the space after the "<".
    let raw = doc.replace(3..4, "");
    assert_eq!(parse(&raw).vis, "a <b> c", "raw after edit: {raw:?}");
}

#[test]
fn an_edit_elsewhere_keeps_literal_brackets_visible() {
    let doc = parse("<Bold<Italic></Italic>>x");
    let before = doc.vis.clone();
    let end = doc.vis.len();
    let raw = doc.replace(end..end, "y");
    assert_eq!(parse(&raw).vis, format!("{before}y"), "raw after edit: {raw:?}");
}
