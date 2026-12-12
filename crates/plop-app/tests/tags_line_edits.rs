//! Line breaks and joins keep styles with the characters they belong to.

use plop_app::tags::{parse, Rgb};

fn after(raw: &str, range: std::ops::Range<usize>, text: &str) -> plop_app::tags::Doc {
    parse(&parse(raw).replace(range, text))
}

#[test]
fn enter_in_the_middle_of_bold_keeps_both_halves_bold() {
    let doc = after("<Bold>abcd</Bold>", 2..2, "\n");
    assert_eq!(doc.vis, "ab\ncd");
    assert!(doc.atoms.iter().filter(|a| a.vis.len() == 1 && &doc.vis[a.vis.clone()] != "\n").all(|a| a.style.bold));
}

#[test]
fn enter_in_italic_and_color_text_keeps_both_halves_styled() {
    let doc = after("<Italic><Color value=\"rgb(1,2,3)\">abcd</Color></Italic>", 2..2, "\n");
    for a in doc.atoms.iter().filter(|a| &doc.vis[a.vis.clone()] != "\n") {
        assert!(a.style.italic);
        assert_eq!(a.style.color, Some(Rgb(1, 2, 3)));
    }
}

#[test]
fn enter_in_the_middle_of_a_heading_leaves_two_headings() {
    let doc = after("<H2>abcd</H2>", 2..2, "\n");
    assert_eq!(doc.vis, "ab\ncd");
    let headings: Vec<u8> = doc.paragraphs().iter().map(|p| p.heading).collect();
    assert_eq!(headings, vec![2, 2]);
}

#[test]
fn enter_at_the_end_of_a_heading_starts_a_plain_line() {
    let raw = parse("<H1>Title</H1>").replace(5..5, "\n");
    assert_eq!(raw, "<H1>Title</H1>\n");
    let headings: Vec<u8> = parse(&raw).paragraphs().iter().map(|p| p.heading).collect();
    assert_eq!(headings, vec![1, 0]);
}

#[test]
fn enter_at_the_start_of_a_heading_gives_an_empty_plain_line_above() {
    assert_eq!(parse("<H1>Title</H1>").replace(0..0, "\n"), "\n<H1>Title</H1>");
}

#[test]
fn deleting_a_heading_line_with_its_newline_keeps_the_next_line_plain() {
    assert_eq!(parse("<H1>A</H1>\nB").replace(0..2, ""), "B");
}

#[test]
fn backspace_at_the_start_of_a_line_joins_it_under_the_first_heading() {
    let raw = parse("<H1>A</H1>\nB").replace(1..2, "");
    let doc = parse(&raw);
    assert_eq!(doc.vis, "AB");
    assert!(doc.atoms.iter().all(|a| a.style.heading == 1), "{raw:?}");
}

#[test]
fn joining_a_plain_line_with_a_heading_below_makes_the_whole_line_plain() {
    let raw = parse("A\n<H1>B</H1>").replace(1..2, "");
    assert!(parse(&raw).atoms.iter().all(|a| a.style.heading == 0), "{raw:?}");
}

#[test]
fn joined_lines_keep_inline_styles_on_their_own_characters() {
    let raw = parse("<Bold>ab</Bold>\n<Italic>cd</Italic>").replace(2..3, "");
    let doc = parse(&raw);
    assert_eq!(doc.vis, "abcd");
    let bold: Vec<bool> = doc.atoms.iter().map(|a| a.style.bold).collect();
    let italic: Vec<bool> = doc.atoms.iter().map(|a| a.style.italic).collect();
    assert_eq!(bold, vec![true, true, false, false], "{raw:?}");
    assert_eq!(italic, vec![false, false, true, true], "{raw:?}");
}

#[test]
fn deleting_across_lines_keeps_the_style_of_the_text_that_remains() {
    let raw = parse("<H1>A</H1>\n<Bold>BC</Bold>").replace(1..3, "");
    let doc = parse(&raw);
    assert_eq!(doc.vis, "AC");
    assert!(doc.atoms[1].style.bold, "{raw:?}");
}
