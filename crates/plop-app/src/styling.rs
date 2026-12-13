//! Applying styles to document text. Pure logic, no window.
//!
//! Every function takes a `Doc` and a range of visible bytes and returns new
//! raw text. The visible text never changes, and neither do colors, the other
//! inline style, headings, unknown tags, bubble tags or escapes.
//!
//! Callers must not use these functions while `doc.reveal` is on, because then
//! tags are shown as text and there is nothing to style. In that case every
//! function returns the raw text unchanged.
//!
//! Inline tags never cross a line break, so a range over three lines writes
//! three pairs. A heading tag wraps a whole line, outside the inline tags.
//! The raw format cannot hold an empty heading line, because `normalize`
//! drops a pair with nothing inside. So `set_heading` leaves an empty line
//! alone. The editor keeps the chosen level in memory and passes it to
//! `insert_styled` with the first typed text.

use std::ops::Range;

use crate::tags::{normalize, open_tags, parse, read_entity, read_tag, tag_name, Doc, KNOWN_TAGS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inline {
    Bold,
    Italic,
}

impl Inline {
    fn name(self) -> &'static str {
        match self {
            Inline::Bold => "Bold",
            Inline::Italic => "Italic",
        }
    }
}

/// What a range looks like, for menu checkmarks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StyleState {
    /// Every character has it. For a caret, typing there would be bold.
    pub bold: bool,
    pub italic: bool,
    /// 0 to 3, or None when the lines touched do not agree.
    pub heading: Option<u8>,
}

/// Choices made with nothing selected, applied to the next typed text. None
/// means keep whatever is around the caret.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pending {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub heading: Option<u8>,
}

enum Tok {
    Open(String, String),
    Close(String),
    /// A tag the editor does not know. It is kept and never matched.
    Hidden(String),
    /// One visible character as raw text, and its visible byte length.
    Char(String, usize),
}

fn tokenize(line: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if let Some(tag) = read_tag(rest) {
            let text = &rest[..tag.len];
            if !KNOWN_TAGS.contains(&tag.name) {
                out.push(Tok::Hidden(text.to_string()));
            } else if tag.closing {
                out.push(Tok::Close(tag.name.to_string()));
            } else {
                out.push(Tok::Open(tag.name.to_string(), text.to_string()));
            }
            i += tag.len;
        } else if let Some((ch, len)) = read_entity(rest) {
            out.push(Tok::Char(rest[..len].to_string(), ch.len_utf8()));
            i += len;
        } else {
            let c = rest.chars().next().unwrap();
            let text = match c {
                '<' => "&lt;".to_string(),
                '&' => "&amp;".to_string(),
                _ => c.to_string(),
            };
            out.push(Tok::Char(text, c.len_utf8()));
            i += c.len_utf8();
        }
    }
    out
}

fn render(toks: &[Tok]) -> String {
    let mut out = String::new();
    for t in toks {
        match t {
            Tok::Open(_, text) | Tok::Hidden(text) | Tok::Char(text, _) => out.push_str(text),
            Tok::Close(name) => {
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
        }
    }
    out
}

fn track(stack: &mut Vec<String>, tok: &Tok) {
    match tok {
        Tok::Open(name, _) => stack.push(name.clone()),
        Tok::Close(name) => {
            if let Some(at) = stack.iter().rposition(|n| n == name) {
                stack.remove(at);
            }
        }
        _ => {}
    }
}

fn heading_in(stack: &[String]) -> u8 {
    stack
        .iter()
        .rev()
        .find_map(|n| match n.as_str() {
            "H1" => Some(1),
            "H2" => Some(2),
            "H3" => Some(3),
            _ => None,
        })
        .unwrap_or(0)
}

/// Rewrites the lines `f` returns new tokens for. `f` gets the line number,
/// the visible offset where the line starts and the tokens. Other lines are
/// kept as they are, and rewritten lines are normalized.
fn edit_lines(doc: &Doc, mut f: impl FnMut(usize, usize, Vec<Tok>) -> Option<Vec<Tok>>) -> String {
    let mut vis = 0;
    let mut out = Vec::new();
    for (n, line) in doc.raw.split('\n').enumerate() {
        let toks = tokenize(line);
        let len: usize = toks.iter().map(|t| if let Tok::Char(_, l) = t { *l } else { 0 }).sum();
        let start = vis;
        vis += len + 1;
        let new = f(n, start, toks).map(|t| normalize(&render(&t)));
        out.push(new.unwrap_or_else(|| line.to_string()));
    }
    out.join("\n")
}

struct CharInfo {
    bold: bool,
    italic: bool,
}

/// Every visible character in the range, line breaks left out.
fn chars_in(doc: &Doc, range: &Range<usize>) -> Vec<CharInfo> {
    let mut out = Vec::new();
    let mut vis = 0;
    for line in doc.raw.split('\n') {
        let mut stack = Vec::new();
        for tok in tokenize(line) {
            track(&mut stack, &tok);
            if let Tok::Char(_, len) = tok {
                if vis >= range.start && vis < range.end {
                    out.push(CharInfo {
                        bold: stack.iter().any(|n| n == "Bold"),
                        italic: stack.iter().any(|n| n == "Italic"),
                    });
                }
                vis += len;
            }
        }
        vis += 1;
    }
    out
}

/// The first and last line a range touches. An empty range is one line. A
/// range that ends right after a line break does not touch the next line.
fn line_span(doc: &Doc, range: &Range<usize>) -> (usize, usize) {
    let line_of = |at: usize| doc.vis.as_bytes()[..at.min(doc.vis.len())].iter().filter(|b| **b == b'\n').count();
    let first = line_of(range.start);
    let last = if range.end > range.start { line_of(range.end - 1) } else { first };
    (first, last.max(first))
}

/// The heading level of each line in the span, in order. An empty line is 0.
fn line_levels(doc: &Doc, first: usize, last: usize) -> Vec<u8> {
    doc.raw
        .split('\n')
        .enumerate()
        .filter(|(n, _)| *n >= first && *n <= last)
        .map(|(_, line)| {
            let mut stack = Vec::new();
            for tok in tokenize(line) {
                track(&mut stack, &tok);
                if matches!(tok, Tok::Char(..)) {
                    return heading_in(&stack);
                }
            }
            0
        })
        .collect()
}

/// What the range looks like. For a caret, bold and italic say what text typed
/// there would get, and the heading is that of the caret line.
pub fn style_state(doc: &Doc, range: &Range<usize>) -> StyleState {
    let (first, last) = line_span(doc, range);
    let levels = line_levels(doc, first, last);
    let heading = levels.first().copied().filter(|l| levels.iter().all(|x| x == l));
    if range.is_empty() {
        let at = doc.vis_to_raw_insert(range.start);
        let open = open_tags(&doc.raw[..at]);
        let has = |name: &str| open.iter().any(|t| tag_name(t) == name);
        return StyleState { bold: has("Bold"), italic: has("Italic"), heading };
    }
    let chars = chars_in(doc, range);
    StyleState {
        bold: !chars.is_empty() && chars.iter().all(|c| c.bold),
        italic: !chars.is_empty() && chars.iter().all(|c| c.italic),
        heading,
    }
}

/// Finds the pieces of a run of characters, from token `first` to token `last`
/// (both characters), that can each be wrapped in one pair without crossing
/// another tag. Returns the first and last character of each piece.
fn split_run(toks: &[Tok], first: usize, last: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut p = first;
    loop {
        let mut stack: Vec<&str> = Vec::new();
        let mut best = p;
        let mut last_char = p;
        let mut q = p;
        while q <= last {
            match &toks[q] {
                Tok::Open(name, _) => stack.push(name),
                Tok::Close(name) => match stack.iter().rposition(|n| *n == name.as_str()) {
                    Some(at) => {
                        stack.remove(at);
                        if stack.is_empty() {
                            best = last_char;
                        }
                    }
                    None => break,
                },
                Tok::Hidden(_) => {}
                Tok::Char(..) => {
                    last_char = q;
                    if stack.is_empty() {
                        best = q;
                    }
                }
            }
            q += 1;
        }
        out.push((p, best));
        match (best + 1..=last).find(|r| matches!(toks[*r], Tok::Char(..))) {
            Some(r) => p = r,
            None => break,
        }
    }
    out
}

/// Sets or clears one inline style on the characters of a line that are in the
/// range. Returns None when no character of the line is in the range.
fn edit_inline(toks: Vec<Tok>, line_start: usize, range: &Range<usize>, name: &str, on: bool) -> Option<Vec<Tok>> {
    let mut stack = Vec::new();
    let mut vis = line_start;
    let mut want = Vec::new();
    let mut touched = false;
    for tok in &toks {
        track(&mut stack, tok);
        if let Tok::Char(_, len) = tok {
            let inside = vis >= range.start && vis < range.end;
            touched |= inside;
            want.push(if inside { on } else { stack.iter().any(|n| n == name) });
            vis += len;
        }
    }
    if !touched {
        return None;
    }
    let kept: Vec<Tok> = toks
        .into_iter()
        .filter(|t| !matches!(t, Tok::Open(n, _) | Tok::Close(n) if n == name))
        .collect();
    let chars: Vec<usize> = (0..kept.len()).filter(|i| matches!(kept[*i], Tok::Char(..))).collect();
    let mut opens = vec![false; kept.len()];
    let mut closes = vec![false; kept.len()];
    let mut k = 0;
    while k < chars.len() {
        if !want[k] {
            k += 1;
            continue;
        }
        let mut end = k;
        while end + 1 < chars.len() && want[end + 1] {
            end += 1;
        }
        for (a, b) in split_run(&kept, chars[k], chars[end]) {
            opens[a] = true;
            closes[b] = true;
        }
        k = end + 1;
    }
    let mut out = Vec::new();
    for (i, tok) in kept.into_iter().enumerate() {
        if opens[i] {
            out.push(Tok::Open(name.to_string(), format!("<{name}>")));
        }
        out.push(tok);
        if closes[i] {
            out.push(Tok::Close(name.to_string()));
        }
    }
    Some(out)
}

/// Turns one inline style on or off for the visible range.
pub fn set_inline(doc: &Doc, range: &Range<usize>, style: Inline, on: bool) -> String {
    if doc.reveal {
        return doc.raw.clone();
    }
    edit_lines(doc, |_, start, toks| edit_inline(toks, start, range, style.name(), on))
}

/// Cmd-B and Cmd-I over a selection. When every character already has the
/// style it is removed from the range, otherwise added to all of it. A range
/// with no characters changes nothing: use `Pending` and `insert_styled`.
pub fn toggle_inline(doc: &Doc, range: &Range<usize>, style: Inline) -> String {
    let chars = chars_in(doc, range);
    if chars.is_empty() {
        return doc.raw.clone();
    }
    let all = chars.iter().all(|c| if style == Inline::Bold { c.bold } else { c.italic });
    set_inline(doc, range, style, !all)
}

/// Sets the heading level, 0 to 3, of every line the range touches. A caret
/// touches its own line. An empty line stays as it is, see the module notes.
pub fn set_heading(doc: &Doc, range: &Range<usize>, level: u8) -> String {
    if doc.reveal {
        return doc.raw.clone();
    }
    let level = level.min(3);
    let (first, last) = line_span(doc, range);
    edit_lines(doc, |n, _, toks| {
        if n < first || n > last {
            return None;
        }
        let mut toks: Vec<Tok> = toks
            .into_iter()
            .filter(|t| !matches!(t, Tok::Open(n, _) | Tok::Close(n) if matches!(n.as_str(), "H1" | "H2" | "H3")))
            .collect();
        if level > 0 && toks.iter().any(|t| matches!(t, Tok::Char(..))) {
            let name = format!("H{level}");
            toks.insert(0, Tok::Open(name.clone(), format!("<{name}>")));
            toks.push(Tok::Close(name));
        }
        Some(toks)
    })
}

/// Replaces the visible range with typed text, then gives that text the
/// pending choices whatever is around it. This is for typing after Cmd-B or a
/// heading choice with nothing selected. A pending heading applies to the line
/// where the text starts.
pub fn insert_styled(doc: &Doc, range: &Range<usize>, text: &str, pending: Pending) -> String {
    let mut raw = doc.replace(range.clone(), text);
    if doc.reveal || text.is_empty() {
        return raw;
    }
    let typed = range.start..range.start + text.len();
    for (inline, choice) in [(Inline::Bold, pending.bold), (Inline::Italic, pending.italic)] {
        if let Some(on) = choice {
            raw = set_inline(&parse(&raw), &typed, inline, on);
        }
    }
    if let Some(level) = pending.heading {
        raw = set_heading(&parse(&raw), &(range.start..range.start), level);
    }
    raw
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::Style;

    const RED: &str = "<Color value=\"rgb(200,0,0)\">";

    fn doc(raw: &str) -> Doc {
        parse(raw)
    }

    /// Checks the output is tidy and the visible text is the same, and
    /// returns it.
    fn checked(before: &Doc, out: String) -> String {
        assert_eq!(normalize(&out), out, "not normalized");
        assert_eq!(parse(&out).vis, before.vis, "visible text changed");
        out
    }

    fn bold(raw: &str, range: Range<usize>) -> String {
        let d = doc(raw);
        checked(&d, toggle_inline(&d, &range, Inline::Bold))
    }

    fn styles(raw: &str) -> Vec<Style> {
        parse(raw).atoms.into_iter().map(|a| a.style).collect()
    }

    #[test]
    fn bold_plain_range() {
        assert_eq!(bold("abcd", 1..3), "a<Bold>bc</Bold>d");
    }

    #[test]
    fn bold_next_to_bold_merges() {
        assert_eq!(bold("<Bold>a</Bold>b", 1..2), "<Bold>ab</Bold>");
        assert_eq!(bold("a<Bold>b</Bold>", 0..1), "<Bold>ab</Bold>");
    }

    #[test]
    fn unbold_middle_of_a_run() {
        assert_eq!(bold("<Bold>abcde</Bold>", 2..3), "<Bold>ab</Bold>c<Bold>de</Bold>");
        assert_eq!(bold("<Bold>abc</Bold>", 0..3), "abc");
    }

    #[test]
    fn range_starting_mid_bold() {
        // Not all bold, so it turns bold everywhere and merges into one pair.
        assert_eq!(bold("x<Bold>abc</Bold>", 0..3), "<Bold>xabc</Bold>");
        assert_eq!(bold("<Bold>ab</Bold>cd", 1..4), "<Bold>abcd</Bold>");
        // All bold, so only the range loses it.
        assert_eq!(bold("x<Bold>abc</Bold>", 2..4), "x<Bold>a</Bold>bc");
    }

    #[test]
    fn multibyte_text() {
        assert_eq!(bold("é😀 x", 0..6), "<Bold>é😀</Bold> x");
        assert_eq!(bold("é😀 x", 2..6), "é<Bold>😀</Bold> x");
        assert_eq!(bold("<Bold>é😀</Bold>", 2..6), "<Bold>é</Bold>😀");
    }

    #[test]
    fn nested_styles_survive() {
        let raw = format!("<Bold><Italic>{RED}abc</Color></Italic></Bold>");
        let d = doc(&raw);
        let out = checked(&d, toggle_inline(&d, &(1..2), Inline::Bold));
        let s = styles(&out);
        assert_eq!(s.iter().map(|x| x.bold).collect::<Vec<_>>(), [true, false, true]);
        assert!(s.iter().all(|x| x.italic && x.color.is_some()));
        // Turn it back on and the other styles are still there.
        let d2 = doc(&out);
        let back = checked(&d2, toggle_inline(&d2, &(0..3), Inline::Bold));
        assert!(styles(&back).iter().all(|x| x.bold && x.italic && x.color.is_some()));
        // Italic toggled off leaves bold and color alone.
        let off = checked(&d, toggle_inline(&d, &(0..3), Inline::Italic));
        assert!(styles(&off).iter().all(|x| x.bold && !x.italic && x.color.is_some()));
    }

    #[test]
    fn tags_that_cross_the_run_stay_balanced() {
        let raw = format!("<Italic>a</Italic>b{RED}c</Color>");
        let d = doc(&raw);
        let out = checked(&d, toggle_inline(&d, &(0..3), Inline::Bold));
        assert!(styles(&out).iter().all(|x| x.bold));
        assert_eq!(styles(&out)[0].italic, true);
        assert_eq!(styles(&out)[2].color, Some(crate::tags::Rgb(200, 0, 0)));
    }

    #[test]
    fn several_lines_with_an_empty_one() {
        let out = bold("ab\n\ncd", 0..6);
        assert_eq!(out, "<Bold>ab</Bold>\n\n<Bold>cd</Bold>");
        assert_eq!(bold(&out, 0..6), "ab\n\ncd");
        // Only the lines in the range change.
        assert_eq!(bold("ab\ncd\nef", 3..5), "ab\n<Bold>cd</Bold>\nef");
    }

    #[test]
    fn untouched_lines_are_not_tidied() {
        let raw = "<Bold>a</Bold><Bold>b</Bold>\ncd";
        assert_eq!(bold(raw, 3..4), "<Bold>a</Bold><Bold>b</Bold>\n<Bold>c</Bold>d");
    }

    #[test]
    fn other_content_is_kept() {
        let raw = "a &lt; <Bubble id=\"1\">b</Bubble> &amp; c";
        let d = doc(raw);
        let out = checked(&d, toggle_inline(&d, &(0..d.vis.len()), Inline::Italic));
        assert!(out.contains("<Bubble id=\"1\">") && out.contains("</Bubble>"));
        assert!(out.contains("&lt;") && out.contains("&amp;"));
        assert!(styles(&out).iter().all(|x| x.italic));
        let d2 = doc(&out);
        assert_eq!(toggle_inline(&d2, &(0..d2.vis.len()), Inline::Italic), raw);
    }

    #[test]
    fn empty_range_toggle_changes_nothing() {
        assert_eq!(bold("abc", 1..1), "abc");
        assert_eq!(bold("a\nb", 1..2), "a\nb");
    }

    #[test]
    fn heading_on_lines() {
        let d = doc("ab\ncd\nef");
        assert_eq!(checked(&d, set_heading(&d, &(1..1), 1)), "<H1>ab</H1>\ncd\nef");
        assert_eq!(checked(&d, set_heading(&d, &(1..4), 2)), "<H2>ab</H2>\n<H2>cd</H2>\nef");
        // A range ending at the start of a line leaves that line alone.
        assert_eq!(checked(&d, set_heading(&d, &(0..3), 3)), "<H3>ab</H3>\ncd\nef");
    }

    #[test]
    fn heading_replaces_and_wraps_outside() {
        let d = doc("<H1>ab</H1>");
        assert_eq!(set_heading(&d, &(0..0), 2), "<H2>ab</H2>");
        assert_eq!(set_heading(&d, &(0..0), 0), "ab");
        let d = doc("<Bold>a</Bold>b");
        let out = checked(&d, set_heading(&d, &(0..1), 1));
        assert_eq!(out, "<H1><Bold>a</Bold>b</H1>");
        // Bolding inside a heading goes inside the heading tag.
        let d = doc(&out);
        assert_eq!(toggle_inline(&d, &(0..2), Inline::Bold), "<H1><Bold>ab</Bold></H1>");
    }

    #[test]
    fn heading_on_an_empty_line_is_left_alone() {
        let d = doc("ab\n\ncd");
        assert_eq!(set_heading(&d, &(3..3), 1), "ab\n\ncd");
        assert_eq!(set_heading(&d, &(0..6), 1), "<H1>ab</H1>\n\n<H1>cd</H1>");
    }

    #[test]
    fn queries() {
        let d = doc("<Bold>ab</Bold>c\n<H2><Bold><Italic>d</Italic></Bold></H2>");
        let s = style_state(&d, &(0..2));
        assert_eq!((s.bold, s.italic, s.heading), (true, false, Some(0)));
        let s = style_state(&d, &(0..3));
        assert_eq!((s.bold, s.heading), (false, Some(0)));
        let s = style_state(&d, &(0..6));
        assert_eq!((s.bold, s.heading), (false, None));
        let s = style_state(&d, &(4..5));
        assert_eq!((s.bold, s.italic, s.heading), (true, true, Some(2)));
        // A caret reports what typing there would get.
        let s = style_state(&d, &(2..2));
        assert!(s.bold && !s.italic);
        let s = style_state(&d, &(3..3));
        assert!(!s.bold);
        let s = style_state(&d, &(4..4));
        assert_eq!((s.bold, s.italic, s.heading), (true, true, Some(2)));
        let e = doc("");
        assert_eq!(style_state(&e, &(0..0)), StyleState { bold: false, italic: false, heading: Some(0) });
    }

    #[test]
    fn typing_with_a_chosen_style() {
        let d = doc("<Bold>ab</Bold>");
        let off = Pending { bold: Some(false), ..Pending::default() };
        assert_eq!(insert_styled(&d, &(2..2), "c", off), "<Bold>ab</Bold>c");
        let d = doc("ab");
        let on = Pending { bold: Some(true), ..Pending::default() };
        assert_eq!(insert_styled(&d, &(2..2), "c<", on), "ab<Bold>c&lt;</Bold>");
        // Mid word, inside an italic run, with bold and italic both chosen.
        let d = doc("<Italic>ab</Italic>");
        let both = Pending { bold: Some(true), italic: Some(true), heading: None };
        let out = insert_styled(&d, &(1..1), "é", both);
        assert_eq!(normalize(&out), out);
        assert_eq!(parse(&out).vis, "aéb");
        assert_eq!(styles(&out).iter().map(|s| (s.bold, s.italic)).collect::<Vec<_>>(), [(false, true), (true, true), (false, true)]);
        // No choice means the same as plain typing.
        assert_eq!(insert_styled(&d, &(2..2), "c", Pending::default()), d.replace(2..2, "c"));
    }

    #[test]
    fn typing_into_an_empty_line_with_a_heading() {
        let d = doc("ab\n\ncd");
        let h = Pending { heading: Some(1), ..Pending::default() };
        assert_eq!(insert_styled(&d, &(3..3), "x", h), "ab\n<H1>x</H1>\ncd");
        let e = doc("");
        assert_eq!(insert_styled(&e, &(0..0), "x", h), "<H1>x</H1>");
    }

    #[test]
    fn reveal_mode_is_left_alone() {
        let d = Doc::new("<Bold>a</Bold>", true);
        assert_eq!(toggle_inline(&d, &(0..3), Inline::Bold), d.raw);
        assert_eq!(set_heading(&d, &(0..0), 1), d.raw);
    }

    #[test]
    fn save_style_round_trip() {
        // What we write parses back to the styles we asked for.
        let d = doc("é😀 ok\nnext");
        let a = set_inline(&d, &(0..6), Inline::Bold, true);
        let b = set_inline(&doc(&a), &(7..9), Inline::Italic, true);
        let c = set_heading(&doc(&b), &(0..0), 2);
        assert_eq!(c, "<H2><Bold>é😀</Bold> <Italic>ok</Italic></H2>\nnext");
        let s = styles(&c);
        assert_eq!(s.len(), 10);
        let flags: Vec<(bool, bool, u8)> = s.iter().map(|x| (x.bold, x.italic, x.heading)).collect();
        let (b, i, n) = ((true, false, 2), (false, true, 2), (false, false, 0));
        assert_eq!(flags[..5], [b, b, (false, false, 2), i, i]);
        assert_eq!(flags[5..], [n, n, n, n, n]);
        assert_eq!(parse(&c).vis, d.vis);
        assert_eq!(normalize(&c), c);
    }
}
