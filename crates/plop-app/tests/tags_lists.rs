//! Lists in the raw text: how they parse, survive edits and are written.

use plop_app::lists::{self, ListKind};
use plop_app::styling::{self, StyleState};
use plop_app::tags::{normalize, parse};

fn kinds(raw: &str) -> Vec<ListKind> {
    parse(raw).paragraphs().iter().map(|p| p.list).collect()
}

#[test]
fn list_lines_parse_with_their_kind_and_hide_the_tags() {
    let doc = parse("a\n<Bullet>b</Bullet>\n<Number>c</Number>");
    assert_eq!(doc.vis, "a\nb\nc");
    assert_eq!(kinds(&doc.raw), vec![ListKind::None, ListKind::Bullet, ListKind::Number]);
}

#[test]
fn an_empty_item_is_kept_and_has_its_kind() {
    let raw = "<Bullet>a</Bullet>\n<Bullet></Bullet>";
    assert_eq!(normalize(raw), raw);
    assert_eq!(kinds(raw), vec![ListKind::Bullet, ListKind::Bullet]);
    assert_eq!(normalize(&normalize(raw)), raw);
    // An open item with nothing in it is closed, not dropped.
    assert_eq!(normalize("<Number>"), "<Number></Number>");
}

#[test]
fn a_heading_inside_an_item_keeps_both() {
    let doc = parse("<Bullet><H2>t</H2></Bullet>");
    let p = &doc.paragraphs()[0];
    assert_eq!((p.list, p.heading), (ListKind::Bullet, 2));
}

#[test]
fn return_at_the_end_of_an_item_starts_a_new_item_of_the_same_list() {
    let doc = parse("<Number>one</Number>");
    let raw = doc.replace(3..3, "\n");
    assert_eq!(raw, "<Number>one</Number>\n<Number></Number>");
    assert_eq!(kinds(&raw), vec![ListKind::Number, ListKind::Number]);
}

#[test]
fn return_in_the_middle_of_an_item_splits_it_in_two_items() {
    let raw = parse("<Bullet>onetwo</Bullet>").replace(3..3, "\n");
    assert_eq!(raw, "<Bullet>one</Bullet>\n<Bullet>two</Bullet>");
}

#[test]
fn typing_in_an_empty_item_stays_in_the_list() {
    let doc = parse("<Bullet>a</Bullet>\n<Bullet></Bullet>");
    let raw = doc.replace(2..2, "x");
    assert_eq!(raw, "<Bullet>a</Bullet>\n<Bullet>x</Bullet>");
    let only = parse("<Number></Number>");
    assert_eq!(only.replace(0..0, "y"), "<Number>y</Number>");
}

#[test]
fn deleting_all_the_text_of_an_item_leaves_an_empty_item() {
    let raw = parse("<Bullet>ab</Bullet>").replace(0..2, "");
    assert_eq!(raw, "<Bullet></Bullet>");
}

#[test]
fn joining_a_plain_line_with_an_item_gives_one_line_of_the_first_kind() {
    let raw = parse("a\n<Bullet>b</Bullet>").replace(1..2, "");
    assert_eq!(raw, "ab");
    let raw = parse("<Bullet>a</Bullet>\nb").replace(1..2, "");
    assert_eq!(raw, "<Bullet>ab</Bullet>");
    let raw = parse("<Bullet>a</Bullet>\n<Number>b</Number>").replace(1..2, "");
    assert_eq!(raw, "<Bullet>ab</Bullet>");
}

#[test]
fn set_list_wraps_the_touched_lines_and_toggling_back_restores_the_text() {
    let doc = parse("one\ntwo\nthree");
    let raw = styling::set_list(&doc, &(0..5), ListKind::Bullet);
    assert_eq!(raw, "<Bullet>one</Bullet>\n<Bullet>two</Bullet>\nthree");
    let raw = styling::set_list(&parse(&raw), &(0..5), ListKind::None);
    assert_eq!(raw, "one\ntwo\nthree");
}

#[test]
fn set_list_switches_kind_and_keeps_inline_styles_and_headings() {
    let doc = parse("<Bullet>a <Bold>b</Bold></Bullet>\n<Bullet><H1>t</H1></Bullet>");
    let raw = styling::set_list(&doc, &(0..doc.vis.len()), ListKind::Number);
    assert_eq!(raw, "<Number>a <Bold>b</Bold></Number>\n<Number><H1>t</H1></Number>");
    assert_eq!(parse(&raw).vis, doc.vis);
}

#[test]
fn set_list_works_on_an_empty_line() {
    let raw = styling::set_list(&parse("a\n"), &(2..2), ListKind::Number);
    assert_eq!(raw, "a\n<Number></Number>");
    assert_eq!(styling::set_list(&parse(&raw), &(2..2), ListKind::None), "a\n");
}

#[test]
fn bold_and_headings_work_inside_list_items() {
    let doc = parse("<Bullet>one two</Bullet>");
    let raw = styling::set_inline(&doc, &(0..3), styling::Inline::Bold, true);
    assert_eq!(raw, "<Bullet><Bold>one</Bold> two</Bullet>");
    let raw = styling::set_heading(&parse(&raw), &(0..0), 1);
    let p = &parse(&raw).paragraphs()[0];
    assert_eq!((p.list, p.heading), (ListKind::Bullet, 1));
    assert_eq!(parse(&raw).vis, "one two");
}

#[test]
fn the_state_reports_the_list_of_the_lines_touched() {
    let doc = parse("<Bullet>a</Bullet>\n<Bullet>b</Bullet>\nc\n<Number></Number>");
    let state = |r: std::ops::Range<usize>| -> StyleState { styling::style_state(&doc, &r) };
    assert_eq!(state(0..0).list, Some(ListKind::Bullet));
    assert_eq!(state(0..3).list, Some(ListKind::Bullet));
    assert_eq!(state(0..5).list, None);
    assert_eq!(state(4..4).list, Some(ListKind::None));
    assert_eq!(state(6..6).list, Some(ListKind::Number));
}

#[test]
fn numbers_follow_the_paragraphs_of_a_document() {
    let kinds = kinds("<Number>a</Number>\n<Number>b</Number>\n\n<Number>c</Number>\n<Bullet>d</Bullet>");
    assert_eq!(lists::numbers(&kinds), vec![1, 2, 0, 1, 0]);
}

#[test]
fn a_pasted_fragment_keeps_list_tags_and_still_drops_unknown_ones() {
    let metadata = format!("{}<Bullet>ab</Bullet>", styling::clip_metadata(""));
    assert_eq!(styling::fragment_from_clip(Some(&metadata), "ab"), Some("<Bullet>ab</Bullet>".to_string()));
    let metadata = format!("{}<Foo><Number>ab</Number></Foo>", styling::clip_metadata(""));
    assert_eq!(styling::fragment_from_clip(Some(&metadata), "ab"), Some("<Number>ab</Number>".to_string()));
}

#[test]
fn list_lines_are_not_lists_while_codes_are_shown() {
    let doc = plop_app::tags::parse_revealed("<Bullet>a</Bullet>");
    assert_eq!(doc.paragraphs()[0].list, ListKind::None);
}
