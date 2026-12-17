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

use crate::lists::ListKind;
use crate::tags::{is_list_tag, line_list, closers, normalize, open_tags, openers, parse, read_entity, read_tag, tag_name, Doc, KNOWN_TAGS};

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
    /// The list kind of the lines touched, None when they do not agree.
    pub list: Option<ListKind>,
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

/// The list kind of each line in the span, in order.
fn line_lists(doc: &Doc, first: usize, last: usize) -> Vec<ListKind> {
    doc.raw.split('\n').enumerate().filter(|(n, _)| *n >= first && *n <= last).map(|(_, line)| line_list(line)).collect()
}

/// What the range looks like. For a caret, bold and italic say what text typed
/// there would get, and the heading is that of the caret line.
pub fn style_state(doc: &Doc, range: &Range<usize>) -> StyleState {
    let (first, last) = line_span(doc, range);
    let levels = line_levels(doc, first, last);
    let heading = levels.first().copied().filter(|l| levels.iter().all(|x| x == l));
    let list = crate::lists::shared(&line_lists(doc, first, last));
    if range.is_empty() {
        let at = doc.vis_to_raw_insert(range.start);
        let open = open_tags(&doc.raw[..at]);
        let has = |name: &str| open.iter().any(|t| tag_name(t) == name);
        return StyleState { bold: has("Bold"), italic: has("Italic"), heading, list };
    }
    let chars = chars_in(doc, range);
    StyleState {
        bold: !chars.is_empty() && chars.iter().all(|c| c.bold),
        italic: !chars.is_empty() && chars.iter().all(|c| c.italic),
        heading,
        list,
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

/// Makes every line the range touches an item of this kind of list, or takes
/// it out of lists with `ListKind::None`. A caret touches its own line. An
/// empty line can be a list item, because list tags are kept without text.
/// Headings and inline styles stay as they are.
pub fn set_list(doc: &Doc, range: &Range<usize>, kind: ListKind) -> String {
    if doc.reveal {
        return doc.raw.clone();
    }
    let (first, last) = line_span(doc, range);
    edit_lines(doc, |n, _, toks| {
        if n < first || n > last {
            return None;
        }
        let mut toks: Vec<Tok> = toks
            .into_iter()
            .filter(|t| !matches!(t, Tok::Open(n, _) | Tok::Close(n) if is_list_tag(n)))
            .collect();
        if let Some(name) = kind.tag() {
            toks.insert(0, Tok::Open(name.to_string(), format!("<{name}>")));
            toks.push(Tok::Close(name.to_string()));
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

/// What goes on the clipboard next to the plain text, so a paste inside Plop
/// can keep styles. The first line marks it as Plop's own, so metadata from
/// another app is ignored.
const CLIP_MARK: &str = "plop-styled-text-v1\n";

pub fn clip_metadata(fragment: &str) -> String {
    format!("{CLIP_MARK}{fragment}")
}

/// The styled fragment for a paste, when the metadata is Plop's own and its
/// visible text is exactly the text on the clipboard. Unknown tags are
/// dropped, so a damaged fragment cannot unbalance the document.
pub fn fragment_from_clip(metadata: Option<&str>, clip_text: &str) -> Option<String> {
    let fragment = clean_fragment(metadata?.strip_prefix(CLIP_MARK)?);
    (parse(&fragment).vis == clip_text).then_some(fragment)
}

/// Keeps known tags and text, drops everything else, and tidies the result.
fn clean_fragment(fragment: &str) -> String {
    // List tags stay: a copy brings them only for lines it holds whole.
    let toks: Vec<Tok> = tokenize(fragment).into_iter().filter(|t| !matches!(t, Tok::Hidden(_))).collect();
    normalize(&render(&toks))
}

fn run_tags(style: &crate::tags::Style) -> (String, String) {
    let (mut open, mut close) = (String::new(), String::new());
    if style.bold {
        open.push_str("<Bold>");
        close.insert_str(0, "</Bold>");
    }
    if style.italic {
        open.push_str("<Italic>");
        close.insert_str(0, "</Italic>");
    }
    if let Some(crate::tags::Rgb(r, g, b)) = style.color {
        open.push_str(&format!("<Color value=\"rgb({r},{g},{b})\">"));
        close.insert_str(0, "</Color>");
    }
    (open, close)
}

/// The raw text for a visible range, to carry on the clipboard. Every line
/// is balanced on its own. A heading is kept only for a line whose whole text
/// is in the range. Unknown tags and bubbles are left out. The visible text of
/// the result is the visible text of the range.
pub fn copy_fragment(doc: &Doc, range: &Range<usize>) -> String {
    if doc.reveal || range.is_empty() {
        return String::new();
    }
    let line_start = doc.vis[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = doc.vis[range.end..].find('\n').map_or(doc.vis.len(), |i| range.end + i);
    let mut lines: Vec<Vec<&crate::tags::Atom>> = vec![Vec::new()];
    for atom in doc.atoms.iter().filter(|a| a.vis.start >= range.start && a.vis.end <= range.end) {
        if &doc.vis[atom.vis.clone()] == "\n" {
            lines.push(Vec::new());
        } else {
            lines.last_mut().unwrap().push(atom);
        }
    }
    let count = lines.len();
    let first_line = doc.vis[..range.start].matches('\n').count();
    let raw_lines: Vec<&str> = doc.raw.split('\n').collect();
    let out: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(n, atoms)| {
            let (Some(first), Some(last)) = (atoms.first(), atoms.last()) else { return String::new() };
            let whole = (n > 0 || first.vis.start == line_start) && (n + 1 < count || last.vis.end == line_end);
            let mut text = String::new();
            let mut at = 0;
            while at < atoms.len() {
                let style = &atoms[at].style;
                let mut end = at;
                while end + 1 < atoms.len() && same_inline(&atoms[end + 1].style, style) {
                    end += 1;
                }
                let (open, close) = run_tags(style);
                text.push_str(&open);
                for a in &atoms[at..=end] {
                    text.push_str(&crate::tags::escape(&doc.vis[a.vis.clone()]));
                }
                text.push_str(&close);
                at = end + 1;
            }
            let text = match first.style.heading {
                level @ 1..=3 if whole => format!("<H{level}>{text}</H{level}>"),
                _ => text,
            };
            // A line held whole stays a list item. A part of a line does not.
            let kind = raw_lines.get(first_line + n).map_or(ListKind::None, |l| line_list(l));
            match kind.tag() {
                Some(tag) if whole => format!("<{tag}>{text}</{tag}>"),
                _ => text,
            }
        })
        .collect();
    normalize(&out.join("\n"))
}

fn same_inline(a: &crate::tags::Style, b: &crate::tags::Style) -> bool {
    a.bold == b.bold && a.italic == b.italic && a.color == b.color
}

/// The result of putting a fragment into a document.
#[derive(Debug, PartialEq, Eq)]
pub struct Pasted {
    pub raw: String,
    /// Visible offset just after the pasted text.
    pub caret: usize,
}

/// One line of a fragment: its heading, its list kind and its inline tags
/// without either.
fn fragment_lines(fragment: &str) -> Vec<(u8, ListKind, String)> {
    clean_fragment(fragment)
        .split('\n')
        .map(|line| {
            let kind = line_list(line);
            let toks = tokenize(line);
            let mut stack = Vec::new();
            let mut level = 0;
            let mut kept = Vec::new();
            for tok in toks {
                track(&mut stack, &tok);
                if level == 0 && matches!(tok, Tok::Char(..)) {
                    level = heading_in(&stack);
                }
                if !matches!(&tok, Tok::Open(n, _) | Tok::Close(n) if matches!(n.as_str(), "H1" | "H2" | "H3") || is_list_tag(n)) {
                    kept.push(tok);
                }
            }
            (level, kind, normalize(&render(&kept)))
        })
        .collect()
}

fn is_heading_open(tag: &str) -> bool {
    matches!(tag_name(tag), "H1" | "H2" | "H3")
}

/// A tag that covers a whole line: a heading or a list.
fn is_block_open(tag: &str) -> bool {
    is_heading_open(tag) || is_list_tag(tag_name(tag))
}

fn wrap_list(kind: ListKind, inner: &str) -> String {
    match kind.tag() {
        Some(tag) => format!("<{tag}>{inner}</{tag}>"),
        None => inner.to_string(),
    }
}

fn wrap_heading(level: u8, inline: &str) -> String {
    if level > 0 && !inline.is_empty() {
        format!("<H{level}>{inline}</H{level}>")
    } else {
        inline.to_string()
    }
}

fn close_all(open: &[String]) -> String {
    open.iter().rev().map(|t| format!("</{}>", tag_name(t))).collect()
}

/// How far the pointer must travel from a press inside the selection before
/// it counts as a drag of the text, in pixels.
pub const DRAG_THRESHOLD: f32 = 4.0;

/// Whether the pointer has gone far enough from where it was pressed to start
/// moving the selected text instead of placing a caret.
pub fn past_drag_threshold(down: (f32, f32), now: (f32, f32)) -> bool {
    let (dx, dy) = (now.0 - down.0, now.1 - down.1);
    dx * dx + dy * dy > DRAG_THRESHOLD * DRAG_THRESHOLD
}

/// Where dropped text goes once `src` is cut out: the drop offset moves back
/// by the removed length when it is after the source. None when the drop is
/// inside the source or at its edges, which moves nothing.
pub fn drop_offset(src: &Range<usize>, at: usize) -> Option<usize> {
    if at >= src.start && at <= src.end {
        None
    } else if at > src.end {
        Some(at - (src.end - src.start))
    } else {
        Some(at)
    }
}

/// Moves the visible range `src` to the visible offset `at`, as cut and paste
/// do, with its styles. Gives the new raw text and the range the moved text
/// now covers. None when the drop changes nothing. Not for use while codes
/// are shown.
pub fn move_range(doc: &Doc, src: &Range<usize>, at: usize) -> Option<(String, Range<usize>)> {
    let to = drop_offset(src, at)?;
    let fragment = copy_fragment(doc, src);
    let without = parse(&doc.replace(src.clone(), ""));
    let pasted = insert_fragment(&without, &(to..to), &fragment);
    Some((pasted.raw, to..pasted.caret))
}

/// Replaces a visible range with a fragment made by `copy_fragment`. The text
/// looks as it did when copied, whatever is around it. A heading of the
/// fragment applies only to a line the pasted text fills: the first line when
/// nothing comes before it (and nothing after it, unless the paste has more
/// lines), the last line when nothing comes after it, and every line between.
/// Other lines keep the heading they had. Not for use while codes are shown.
pub fn insert_fragment(doc: &Doc, range: &Range<usize>, fragment: &str) -> Pasted {
    let lines = fragment_lines(fragment);
    let plain_len = parse(&clean_fragment(fragment)).vis.len();
    let caret = range.start + plain_len;
    // Remove the range first, which also settles line joins and stray brackets.
    let raw0 = doc.replace(range.clone(), "");
    let doc0 = parse(&raw0);
    let at = doc0.vis_to_raw_insert(range.start);
    let line_raw = raw0[..at].rfind('\n').map_or(0, |i| i + 1);
    let vis_line = doc0.vis[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let prefix_empty = vis_line == range.start;
    let suffix_empty = doc0.vis[range.start..].starts_with('\n') || range.start == doc0.vis.len();
    let ctx = open_tags(&raw0[..at]);
    let lead = ctx.iter().take_while(|t| is_block_open(t)).count();
    let inline_ctx = &ctx[lead..];
    let wrap_inline = |inline: &str| format!("{}{}{}", closers(inline_ctx, 0), inline, openers(inline_ctx, 0));
    let multi = lines.len() > 1;
    let (level0, kind0, inline0) = &lines[0];
    let fill_first = prefix_empty && (*level0 > 0 || *kind0 != ListKind::None) && (multi || suffix_empty);

    let mut out;
    let first_ctx: Vec<String> = if fill_first {
        out = raw0[..line_raw].to_string();
        let mut head = Vec::new();
        if let Some(tag) = kind0.tag() {
            head.push(format!("<{tag}>"));
        }
        if *level0 > 0 {
            head.push(format!("<H{level0}>"));
        }
        out.push_str(&head.concat());
        head
    } else {
        out = raw0[..at].to_string();
        ctx.clone()
    };
    let first_inline_ctx: Vec<String> = first_ctx.iter().filter(|t| !is_block_open(t)).cloned().collect();
    out.push_str(&closers(&first_inline_ctx, 0));
    out.push_str(inline0);
    out.push_str(&openers(&first_inline_ctx, 0));
    if !multi {
        if fill_first {
            out.push_str(&close_all(&first_ctx));
        }
        out.push_str(&raw0[at..]);
        return Pasted { raw: normalize(&out), caret };
    }
    out.push_str(&close_all(&first_ctx));
    out.push('\n');
    for (level, kind, inline) in &lines[1..lines.len() - 1] {
        out.push_str(&wrap_list(*kind, &wrap_heading(*level, inline)));
        out.push('\n');
    }
    let (level_last, kind_last, inline_last) = lines.last().unwrap();
    let rest = &raw0[at..];
    let (rest_line, after) = rest.split_at(rest.find('\n').unwrap_or(rest.len()));
    if suffix_empty && (*level_last > 0 || *kind_last != ListKind::None) {
        // The line holds only the pasted text, so it takes the heading and the
        // list. What is left of the old line is only closing tags.
        out.push_str(&wrap_list(*kind_last, &wrap_heading(*level_last, inline_last)));
        out.push_str(after);
    } else {
        out.push_str(&openers(&ctx, 0));
        out.push_str(&wrap_inline(inline_last));
        out.push_str(rest_line);
        out.push_str(after);
    }
    Pasted { raw: normalize(&out), caret }
}

/// Puts plain text, which may have several lines, into a document as a
/// fragment of its own, so that lines after the first are not made list items.
pub fn insert_plain(doc: &Doc, range: &Range<usize>, text: &str) -> Pasted {
    insert_fragment(doc, range, &crate::tags::escape(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::Style;

    const RED: &str = "<Color value=\"rgb(200,0,0)\">";

    fn doc(raw: &str) -> Doc {
        parse(raw)
    }

    #[test]
    fn drag_threshold_needs_real_travel() {
        assert!(!past_drag_threshold((10., 10.), (12., 11.)));
        assert!(!past_drag_threshold((10., 10.), (14., 10.)));
        assert!(past_drag_threshold((10., 10.), (14.5, 10.)));
        assert!(past_drag_threshold((10., 10.), (10., 3.)));
    }

    #[test]
    fn drop_offset_adjusts_for_the_removed_range() {
        assert_eq!(drop_offset(&(2..5), 0), Some(0));
        assert_eq!(drop_offset(&(2..5), 1), Some(1));
        assert_eq!(drop_offset(&(2..5), 6), Some(3));
        assert_eq!(drop_offset(&(2..5), 9), Some(6));
        for inside in 2..=5 {
            assert_eq!(drop_offset(&(2..5), inside), None);
        }
    }

    #[test]
    fn move_range_moves_forward_and_back() {
        let d = doc("abc def ghi");
        let (raw, sel) = move_range(&d, &(0..4), 11).unwrap();
        assert_eq!(parse(&raw).vis, "def ghiabc ");
        assert_eq!(sel, 7..11);
        let (raw, sel) = move_range(&d, &(8..11), 0).unwrap();
        assert_eq!(parse(&raw).vis, "ghiabc def ");
        assert_eq!(sel, 0..3);
        assert!(move_range(&d, &(0..4), 2).is_none());
    }

    #[test]
    fn move_range_handles_multibyte_text() {
        let d = doc("héllo wörld ñ");
        let src = 0.."héllo ".len();
        let (raw, sel) = move_range(&d, &src, "héllo wörld".len()).unwrap();
        assert_eq!(parse(&raw).vis, "wörldhéllo  ñ");
        assert_eq!(&parse(&raw).vis[sel], "héllo ");
    }

    #[test]
    fn move_range_selection_covers_the_moved_text_across_lines() {
        let d = doc("ab\ncd\nef");
        // The moved text holds a line break, and cutting it joins lines.
        let (raw, sel) = move_range(&d, &(1..4), 8).unwrap();
        let v = parse(&raw).vis;
        assert_eq!(v, "ad\nefb\nc");
        assert_eq!(&v[sel], "b\nc");
        let (raw, sel) = move_range(&d, &(3..6), 0).unwrap();
        let v = parse(&raw).vis;
        assert_eq!(&v[sel.clone()], "cd\n");
        assert_eq!(v, "cd\nab\nef");
        let (raw, sel) = move_range(&d, &(0..3), 5).unwrap();
        let v = parse(&raw).vis;
        assert_eq!(&v[sel], "ab\n");
    }

    #[test]
    fn move_range_keeps_styles() {
        let d = doc("a <Bold>bc</Bold> d");
        let (raw, sel) = move_range(&d, &(2..4), 0).unwrap();
        let moved = parse(&raw);
        assert_eq!(moved.vis, "bca  d");
        assert_eq!(sel, 0..2);
        assert!(moved.atoms[0].style.bold && moved.atoms[1].style.bold);
        assert!(!moved.atoms[2].style.bold);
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
        assert_eq!(style_state(&e, &(0..0)), StyleState { bold: false, italic: false, heading: Some(0), list: Some(ListKind::None) });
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

    // Copy and paste of styled fragments.

    fn copy(raw: &str, range: Range<usize>) -> String {
        let d = doc(raw);
        let f = copy_fragment(&d, &range);
        assert_eq!(normalize(&f), f, "fragment not normalized");
        assert_eq!(parse(&f).vis, d.vis[range], "fragment text differs");
        f
    }

    /// Pastes and checks the visible text, the caret and that the result is tidy.
    fn paste(raw: &str, range: Range<usize>, fragment: &str) -> String {
        let d = doc(raw);
        let p = insert_fragment(&d, &range, fragment);
        let mut want = d.vis.clone();
        want.replace_range(range.clone(), &parse(fragment).vis);
        assert_eq!(normalize(&p.raw), p.raw, "not normalized");
        assert_eq!(parse(&p.raw).vis, want, "visible text wrong");
        assert_eq!(p.caret, range.start + parse(fragment).vis.len());
        p.raw
    }

    #[test]
    fn copy_partial_bold_and_plain() {
        assert_eq!(copy("a<Bold>bcd</Bold>e", 0..3), "a<Bold>bc</Bold>");
        assert_eq!(copy("a<Bold>bcd</Bold>e", 2..5), "<Bold>cd</Bold>e");
    }

    #[test]
    fn copy_keeps_nested_styles_and_color() {
        let raw = format!("<Bold><Italic>{RED}ab</Color></Italic></Bold>");
        let f = copy(&raw, 0..2);
        let s = styles(&f);
        assert!(s.iter().all(|x| x.bold && x.italic && x.color.is_some()));
    }

    #[test]
    fn copy_escapes_and_multibyte() {
        assert_eq!(copy("<Bold>a<b&c</Bold>", 0..5), "<Bold>a&lt;b&amp;c</Bold>");
        let f = copy("é<Bold>😀 x</Bold>", 0..8);
        assert_eq!(f, "é<Bold>😀 x</Bold>");
        assert_eq!(copy("é<Bold>😀</Bold>", 2..6), "<Bold>😀</Bold>");
    }

    #[test]
    fn copy_heading_only_for_whole_lines() {
        assert_eq!(copy("<H1>Title</H1>", 0..5), "<H1>Title</H1>");
        assert_eq!(copy("<H1>Title</H1>", 1..5), "itle");
        assert_eq!(copy("<H1>Title</H1>", 0..3), "Tit");
        // A range that stops at the end of a line holds the whole last line.
        assert_eq!(copy("a\n<H2>bc</H2>\nd", 0..4), "a\n<H2>bc</H2>");
        assert_eq!(copy("a\n<H2>bc</H2>\nd", 0..3), "a\nb");
        assert_eq!(copy("<H1>x<Bold>y</Bold></H1>", 0..2), "<H1>x<Bold>y</Bold></H1>");
    }

    #[test]
    fn copy_multi_line_with_empty_line() {
        let f = copy("<Bold>ab</Bold>\n\n<Bold>cd</Bold>", 1..5);
        assert_eq!(f, "<Bold>b</Bold>\n\n<Bold>c</Bold>");
    }

    #[test]
    fn copy_drops_unknown_tags_and_bubbles() {
        let raw = "a<Bubble id=\"3\">b<Foo>c</Foo></Bubble><Bold>d</Bold>";
        let f = copy(raw, 0..4);
        assert_eq!(f, "abc<Bold>d</Bold>");
        // A fragment from outside is cleaned the same way.
        let d = doc("xy");
        let p = insert_fragment(&d, &(1..1), "<Foo>a</Foo><Bubble>b</Bubble>");
        assert_eq!(p.raw, "xaby");
    }

    #[test]
    fn paste_styled_into_plain_and_plain_into_bold() {
        assert_eq!(paste("abcd", 2..2, "<Bold>XY</Bold>"), "ab<Bold>XY</Bold>cd");
        // Copied plain text stays plain inside a bold run.
        assert_eq!(paste("<Bold>abcd</Bold>", 2..2, "XY"), "<Bold>ab</Bold>XY<Bold>cd</Bold>");
        // Bold copied into italic keeps its own look and the italic around.
        assert_eq!(paste("<Italic>abcd</Italic>", 4..4, "<Bold>X</Bold>"), "<Italic>abcd</Italic><Bold>X</Bold>");
    }

    #[test]
    fn paste_replaces_a_range_and_places_the_caret() {
        let raw = paste("a<Bold>bcd</Bold>e", 1..4, "é<Italic>😀</Italic>");
        assert_eq!(raw, "aé<Italic>😀</Italic>e");
    }

    #[test]
    fn paste_escapes_survive() {
        assert_eq!(paste("xy", 1..1, "&lt;<Bold>&amp;</Bold>"), "x&lt;<Bold>&amp;</Bold>y");
    }

    #[test]
    fn paste_heading_line_rules() {
        // On an empty line it makes a heading.
        assert_eq!(paste("", 0..0, "<H1>Title</H1>"), "<H1>Title</H1>");
        assert_eq!(paste("a\n\nb", 2..2, "<H2>T</H2>"), "a\n<H2>T</H2>\nb");
        // In the middle of a line with text it does not change the heading.
        assert_eq!(paste("abcd", 2..2, "<H1>T</H1>"), "abTcd");
        assert_eq!(paste("<H3>abcd</H3>", 2..2, "<H1>T</H1>"), "<H3>abTcd</H3>");
        // After the text of a body line, or before it, also no heading.
        assert_eq!(paste("abcd", 4..4, "<H1>T</H1>"), "abcdT");
        assert_eq!(paste("abcd", 0..0, "<H1>T</H1>"), "Tabcd");
    }

    #[test]
    fn paste_multi_line_keeps_middle_headings() {
        let frag = "x\n<H1>Mid</H1>\ny\n<H2>Last</H2>";
        // Into the middle of a body line: ends are joined to the text around.
        let raw = paste("abcd", 2..2, frag);
        assert_eq!(raw, "abx\n<H1>Mid</H1>\ny\nLastcd");
        // Into a heading line, the first and last line keep that heading.
        let raw = paste("<H3>abcd</H3>", 2..2, "x\n<H1>Mid</H1>\ny");
        assert_eq!(raw, "<H3>abx</H3>\n<H1>Mid</H1>\n<H3>ycd</H3>");
        // On an empty line the heading lines at the ends are made too.
        let raw = paste("", 0..0, "<H1>A</H1>\n\n<H2>B</H2>");
        assert_eq!(raw, "<H1>A</H1>\n\n<H2>B</H2>");
        // A body line in the middle of a heading target has no heading.
        let raw = paste("<H1>ab</H1>", 1..1, "p\nq\nr");
        assert_eq!(raw, "<H1>ap</H1>\nq\n<H1>rb</H1>");
    }

    #[test]
    fn paste_multi_line_in_bold_text() {
        let raw = paste("<Bold>abcd</Bold>", 2..2, "x\n<Italic>y</Italic>\n\nz");
        assert_eq!(raw, "<Bold>ab</Bold>x\n<Italic>y</Italic>\n\nz<Bold>cd</Bold>");
    }

    #[test]
    fn paste_heading_line_at_start_of_text_in_multi_paste() {
        // First pasted line is a whole heading line placed at the start of a line.
        assert_eq!(paste("abc", 0..0, "<H1>T</H1>\nx"), "<H1>T</H1>\nxabc");
        // At the end of a line, a last heading line fills the line.
        assert_eq!(paste("abc", 3..3, "x\n<H1>T</H1>"), "abcx\n<H1>T</H1>");
    }

    #[test]
    fn paste_over_a_range_across_lines() {
        let raw = paste("<H1>ab</H1>\ncd", 1..4, "<Bold>X</Bold>");
        assert_eq!(raw, "<H1>a<Bold>X</Bold>d</H1>");
    }

    #[test]
    fn paste_leaves_unknown_tags_around_alone() {
        let raw = "<Bubble id=\"1\">ab</Bubble><Foo>cd</Foo>";
        let out = paste(raw, 2..2, "<Bold>X</Bold>");
        assert!(out.contains("<Bubble id=\"1\">") && out.contains("<Foo>"));
        assert_eq!(parse(&out).vis, "abXcd");
    }

    #[test]
    fn round_trip_copy_then_paste() {
        let src = "é<Bold>a<b</Bold>\n<H1>head</H1>\n<Italic>😀z</Italic>";
        let d = doc(src);
        let f = copy_fragment(&d, &(0..d.vis.len()));
        assert_eq!(f, src.replace("a<b", "a&lt;b"));
        let out = paste("", 0..0, &f);
        assert_eq!(out, f);
    }

    #[test]
    fn clip_metadata_checks() {
        let meta = clip_metadata("<Bold>a</Bold>");
        assert_eq!(fragment_from_clip(Some(&meta), "a").as_deref(), Some("<Bold>a</Bold>"));
        // Text that differs from the clipboard text, other apps and none.
        assert_eq!(fragment_from_clip(Some(&meta), "b"), None);
        assert_eq!(fragment_from_clip(Some("{\"zed\":1}"), "a"), None);
        assert_eq!(fragment_from_clip(None, "a"), None);
        // Tags we do not know are dropped from the fragment.
        let odd = clip_metadata("<Bubble>a</Bubble>");
        assert_eq!(fragment_from_clip(Some(&odd), "a").as_deref(), Some("a"));
    }

    // Lists in copy and paste.

    #[test]
    fn copying_whole_list_lines_keeps_their_list_tags() {
        let raw = "intro\n<Bullet>one</Bullet>\n<Number>two</Number>\nend";
        let d = doc(raw);
        // From the start of "one" to the end of "two".
        let start = d.vis.find("one").unwrap();
        let end = d.vis.find("two").unwrap() + 3;
        assert_eq!(copy(raw, start..end), "<Bullet>one</Bullet>\n<Number>two</Number>");
        // A single whole item.
        assert_eq!(copy(raw, start..start + 3), "<Bullet>one</Bullet>");
    }

    #[test]
    fn copying_part_of_a_list_line_drops_the_list_tags() {
        let raw = "<Bullet>one</Bullet>\n<Bullet>two</Bullet>";
        assert_eq!(copy(raw, 1..3), "ne");
        // The first line is held in part, the last whole.
        assert_eq!(copy(raw, 1..7), "ne\n<Bullet>two</Bullet>");
        // The first line is whole, the last in part.
        assert_eq!(copy(raw, 0..5), "<Bullet>one</Bullet>\nt");
    }

    #[test]
    fn a_list_fragment_pasted_on_an_empty_line_makes_items() {
        let p = paste("a\n", 2..2, "<Bullet>one</Bullet>\n<Number>two</Number>");
        assert_eq!(p, "a\n<Bullet>one</Bullet>\n<Number>two</Number>");
        let p = paste("a\n", 2..2, "<Number>two</Number>");
        assert_eq!(p, "a\n<Number>two</Number>");
    }

    #[test]
    fn a_list_fragment_pasted_between_lines_keeps_the_text_around() {
        let p = paste("a\nb", 2..2, "<Bullet>one</Bullet>\n<Bullet>two</Bullet>\n");
        assert_eq!(p, "a\n<Bullet>one</Bullet>\n<Bullet>two</Bullet>\nb");
    }

    #[test]
    fn a_fragment_without_list_tags_does_not_start_items_in_a_list() {
        let raw = "<Bullet>abcd</Bullet>";
        let p = paste(raw, 2..2, "x\ny\nz");
        assert_eq!(p, "<Bullet>abx</Bullet>\ny\n<Bullet>zcd</Bullet>");
        // Inside one line the item stays one item.
        assert_eq!(paste(raw, 2..2, "x"), "<Bullet>abxcd</Bullet>");
    }

    #[test]
    fn plain_multi_line_text_inside_an_item_makes_one_item_before_and_after() {
        let d = doc("<Number>abcd</Number>");
        let p = insert_plain(&d, &(2..2), "x\ny\nz");
        assert_eq!(p.raw, "<Number>abx</Number>\ny\n<Number>zcd</Number>");
        assert_eq!(p.caret, 2 + "x\ny\nz".len());
        let p = insert_plain(&d, &(2..2), "a<b&c");
        assert_eq!(parse(&p.raw).vis, "aba<b&ccd");
    }

    #[test]
    fn list_tags_in_a_fragment_from_outside_are_balanced_and_checked_like_the_rest() {
        let d = doc("xy");
        let p = insert_fragment(&d, &(1..1), "<Bullet>a");
        assert_eq!(normalize(&p.raw), p.raw);
        assert_eq!(parse(&p.raw).vis, "xay");
        // A fragment that matches the clipboard text keeps its list tags.
        let f = fragment_from_clip(Some(&clip_metadata("<Bullet>a</Bullet>")), "a");
        assert_eq!(f.as_deref(), Some("<Bullet>a</Bullet>"));
    }
}
