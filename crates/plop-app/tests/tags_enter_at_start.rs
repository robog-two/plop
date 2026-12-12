//! Pressing Enter at the start of a styled line adds an empty line above it. The
//! line itself keeps its style.

use plop_app::tags::parse;

#[test]
fn enter_at_the_start_of_a_heading_keeps_the_heading() {
    let doc = parse("<H1>Title</H1>");
    let raw = doc.replace(0..0, "\n");
    let after = parse(&raw);
    assert_eq!(after.vis, "\nTitle");
    assert_eq!(after.atoms[1].style.heading, 1, "raw after edit: {raw:?}");
}

#[test]
fn enter_at_the_start_of_bold_text_keeps_it_bold() {
    let doc = parse("<Bold>abc</Bold>");
    let raw = doc.replace(0..0, "\n");
    let after = parse(&raw);
    assert_eq!(after.vis, "\nabc");
    assert!(after.atoms[1].style.bold, "raw after edit: {raw:?}");
}
