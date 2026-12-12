//! Deleting a whole line, newline included, must not change how the next line looks.

use plop_app::tags::parse;

#[test]
fn deleting_a_heading_line_leaves_the_next_line_a_body_line() {
    let doc = parse("<H1>A</H1>\nB");
    // Select "A" and the line break after it, then delete.
    let raw = doc.replace(0..2, "");
    let after = parse(&raw);
    assert_eq!(after.vis, "B");
    assert_eq!(after.atoms[0].style.heading, 0, "raw after edit: {raw:?}");
}

#[test]
fn deleting_a_bold_line_leaves_the_next_line_plain() {
    let doc = parse("<Bold>a</Bold>\nb");
    let raw = doc.replace(0..2, "");
    let after = parse(&raw);
    assert_eq!(after.vis, "b");
    assert!(!after.atoms[0].style.bold, "raw after edit: {raw:?}");
}
