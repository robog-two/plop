//! Document text with hidden tags.
//!
//! The raw text is the only source of truth. It holds tags such as
//! `<Bold>x</Bold>` and escapes such as `&lt;`. This module turns raw text into
//! what is shown (the visible text) and keeps a map between the two, so the
//! editor can show, select and edit visible text while changing raw text.
//!
//! Offsets named `vis` count bytes of visible text. Offsets named `raw` count
//! bytes of raw text. A visible character is an atom: one raw character, or
//! one escape such as `&lt;` that shows as one character.

use std::ops::Range;

use crate::lists::ListKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rgb(pub u8, pub u8, pub u8);

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub color: Option<Rgb>,
    /// 0 for body text, 1 to 3 for headings.
    pub heading: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Atom {
    pub raw: Range<usize>,
    pub vis: Range<usize>,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paragraph {
    pub vis: Range<usize>,
    pub heading: u8,
    /// Whether the line is a list item. This is read from the line itself,
    /// because an empty item has no character to carry the style.
    pub list: ListKind,
}

#[derive(Clone, Debug)]
pub struct Doc {
    pub raw: String,
    pub vis: String,
    pub atoms: Vec<Atom>,
    /// When true every raw character is shown, tags included.
    pub reveal: bool,
}

pub(crate) struct Tag<'a> {
    pub(crate) name: &'a str,
    pub(crate) closing: bool,
    pub(crate) attrs: &'a str,
    pub(crate) len: usize,
}

/// Reads a tag at the start of `s`, such as `<Bold>`, `</Bold>` or
/// `<Color value="rgb(1,2,3)">`.
pub(crate) fn read_tag(s: &str) -> Option<Tag<'_>> {
    let rest = s.strip_prefix('<')?;
    let (closing, rest) = match rest.strip_prefix('/') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let name_len = rest
        .char_indices()
        .find(|(i, c)| !(c.is_ascii_alphabetic() || (*i > 0 && c.is_ascii_digit())))
        .map_or(rest.len(), |(i, _)| i);
    if name_len == 0 {
        return None;
    }
    let name = &rest[..name_len];
    let after = &rest[name_len..];
    let end = after.find('>')?;
    let attrs = &after[..end];
    if attrs.contains('<') || attrs.contains('\n') {
        return None;
    }
    if !attrs.is_empty() && !attrs.starts_with(' ') {
        return None;
    }
    if closing && !attrs.trim().is_empty() {
        return None;
    }
    let len = s.len() - after.len() + end + 1;
    Some(Tag { name, closing, attrs: attrs.trim(), len })
}

pub(crate) fn read_entity(s: &str) -> Option<(char, usize)> {
    for (text, ch) in [("&lt;", '<'), ("&gt;", '>'), ("&amp;", '&'), ("&quot;", '"'), ("&apos;", '\'')] {
        if s.starts_with(text) {
            return Some((ch, text.len()));
        }
    }
    None
}

/// Reads `rgb(r,g,b)` or `#rrggbb`.
pub fn parse_color(text: &str) -> Option<Rgb> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        if hex.len() == 6 && hex.is_ascii() {
            let n = u32::from_str_radix(hex, 16).ok()?;
            return Some(Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8));
        }
        return None;
    }
    let inner = text.strip_prefix("rgb(")?.strip_suffix(')')?;
    let mut parts = inner.split(',').map(|p| p.trim().parse::<u8>());
    let (r, g, b) = (parts.next()?.ok()?, parts.next()?.ok()?, parts.next()?.ok()?);
    if parts.next().is_some() {
        return None;
    }
    Some(Rgb(r, g, b))
}

fn color_value(attrs: &str) -> Option<Rgb> {
    let rest = attrs.strip_prefix("value=\"")?;
    parse_color(&rest[..rest.find('"')?])
}

fn style_of(open: &[(String, Option<Rgb>)]) -> Style {
    let mut style = Style::default();
    for (name, color) in open {
        match name.as_str() {
            "Bold" => style.bold = true,
            "Italic" => style.italic = true,
            "Color" => style.color = *color,
            "H1" => style.heading = 1,
            "H2" => style.heading = 2,
            "H3" => style.heading = 3,
            _ => {}
        }
    }
    style
}

/// Turns raw text into visible text. Unknown tags are hidden and their
/// contents shown. Inline tags end at a line break.
pub fn parse(raw: &str) -> Doc {
    let mut vis = String::new();
    let mut atoms = Vec::new();
    let mut open: Vec<(String, Option<Rgb>)> = Vec::new();
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        if let Some(tag) = read_tag(rest) {
            if tag.closing {
                if let Some(at) = open.iter().rposition(|(n, _)| n == tag.name) {
                    open.remove(at);
                }
            } else {
                open.push((tag.name.to_string(), color_value(tag.attrs)));
            }
            i += tag.len;
            continue;
        }
        let (ch, len) = read_entity(rest).unwrap_or_else(|| {
            let c = rest.chars().next().unwrap();
            (c, c.len_utf8())
        });
        let start = vis.len();
        vis.push(ch);
        atoms.push(Atom { raw: i..i + len, vis: start..vis.len(), style: style_of(&open) });
        i += len;
        if ch == '\n' {
            open.clear();
        }
    }
    Doc { raw: raw.to_string(), vis, atoms, reveal: false }
}

/// A document that shows its raw text exactly, tags and escapes included.
pub fn parse_revealed(raw: &str) -> Doc {
    let atoms = raw
        .char_indices()
        .map(|(i, c)| Atom { raw: i..i + c.len_utf8(), vis: i..i + c.len_utf8(), style: Style::default() })
        .collect();
    Doc { raw: raw.to_string(), vis: raw.to_string(), atoms, reveal: true }
}

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

pub(crate) const KNOWN_TAGS: [&str; 8] = ["Bold", "Italic", "Color", "H1", "H2", "H3", "Bullet", "Number"];

/// Tags that wrap a whole line and give it a kind. Unlike styles they are
/// kept when they hold no text, so a new list item can be empty.
pub(crate) fn is_list_tag(name: &str) -> bool {
    matches!(name, "Bullet" | "Number")
}

/// The list kind of one raw line: that of its first character, or for a line
/// with no characters that of the first list tag on it.
pub fn line_list(line: &str) -> ListKind {
    let mut open: Vec<&str> = Vec::new();
    let mut first_tag = ListKind::None;
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if let Some(tag) = read_tag(rest) {
            if is_list_tag(tag.name) {
                if !tag.closing {
                    if first_tag == ListKind::None {
                        first_tag = ListKind::from_tag(tag.name);
                    }
                    open.push(tag.name);
                } else if let Some(at) = open.iter().rposition(|n| *n == tag.name) {
                    open.remove(at);
                }
            }
            i += tag.len;
            continue;
        }
        // The first character decides.
        return open.iter().rev().map(|n| ListKind::from_tag(n)).next().unwrap_or(ListKind::None);
    }
    first_tag
}

/// True when the text holds anything but tags.
fn visible_before(text: &str) -> bool {
    let mut i = 0;
    while i < text.len() {
        match read_tag(&text[i..]) {
            Some(tag) => i += tag.len,
            None => return true,
        }
    }
    false
}

/// The tags the editor knows that are open at the end of `text`, which starts
/// somewhere in a line, as the text of their opening tags. Only the last line
/// of `text` counts.
pub(crate) fn open_tags(text: &str) -> Vec<String> {
    let line = &text[text.rfind('\n').map_or(0, |i| i + 1)..];
    let mut open: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if let Some(tag) = read_tag(rest) {
            if KNOWN_TAGS.contains(&tag.name) {
                if tag.closing {
                    if let Some(at) = open.iter().rposition(|(n, _)| n == tag.name) {
                        open.remove(at);
                    }
                } else {
                    open.push((tag.name.to_string(), rest[..tag.len].to_string()));
                }
            }
            i += tag.len;
        } else if let Some((_, len)) = read_entity(rest) {
            i += len;
        } else {
            i += rest.chars().next().unwrap().len_utf8();
        }
    }
    open.into_iter().map(|(_, text)| text).collect()
}

pub(crate) fn tag_name(open: &str) -> &str {
    let inner = &open[1..];
    &inner[..inner.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(inner.len())]
}

/// Closing tags for `open`, innermost first, leaving the first `keep` open.
pub(crate) fn closers(open: &[String], keep: usize) -> String {
    open[keep.min(open.len())..].iter().rev().map(|t| format!("</{}>", tag_name(t))).collect()
}

pub(crate) fn openers(open: &[String], skip: usize) -> String {
    open[skip.min(open.len())..].concat()
}

/// Makes one line a single heading level, the level of its first character.
/// Used after two lines are joined: the joined line takes the heading level of
/// the first line.
fn one_heading(line: &str) -> String {
    let doc = parse(line);
    let Some(first) = doc.atoms.first() else { return line.to_string() };
    let level = first.style.heading;
    if doc.atoms.iter().all(|a| a.style.heading == level) {
        return line.to_string();
    }
    let mut out = String::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        match read_tag(rest) {
            Some(tag) => {
                if !matches!(tag.name, "H1" | "H2" | "H3") {
                    out.push_str(&rest[..tag.len]);
                }
                i += tag.len;
            }
            None => {
                let c = rest.chars().next().unwrap();
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    let out = if level > 0 { format!("<H{level}>{out}</H{level}>") } else { out };
    normalize(&out)
}

/// Makes one line a single list kind, that of its first character. Used after
/// two lines are joined, like `one_heading`.
fn one_list(line: &str) -> String {
    if !line.contains("<Bullet") && !line.contains("<Number") {
        return line.to_string();
    }
    let kind = line_list(line);
    let mut out = String::new();
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        match read_tag(rest) {
            Some(tag) => {
                if !is_list_tag(tag.name) {
                    out.push_str(&rest[..tag.len]);
                }
                i += tag.len;
            }
            None => {
                let c = rest.chars().next().unwrap();
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    match kind.tag() {
        Some(name) => normalize(&format!("<{name}>{out}</{name}>")),
        None => normalize(&out),
    }
}

/// Escapes each `<` and `&` that does not start a tag or an escape. Also maps
/// two raw offsets, which must sit between tags, escapes and characters.
fn escape_strays(raw: &str, marks: [usize; 2]) -> (String, [usize; 2]) {
    let mut out = String::with_capacity(raw.len());
    let mut mapped = [0usize; 2];
    let mut i = 0;
    loop {
        for (k, mark) in marks.iter().enumerate() {
            if *mark == i {
                mapped[k] = out.len();
            }
        }
        if i >= raw.len() {
            break;
        }
        let rest = &raw[i..];
        let len = if let Some(tag) = read_tag(rest) {
            out.push_str(&rest[..tag.len]);
            tag.len
        } else if let Some((_, len)) = read_entity(rest) {
            out.push_str(&rest[..len]);
            len
        } else {
            let c = rest.chars().next().unwrap();
            match c {
                '<' => out.push_str("&lt;"),
                '&' => out.push_str("&amp;"),
                _ => out.push(c),
            }
            c.len_utf8()
        };
        i += len;
    }
    (out, mapped)
}

/// Keeps tags balanced after an edit. On each line it drops closing tags that
/// have no opener, drops pairs with nothing inside, closes tags left open, and
/// escapes any `<` or `&` that does not start a tag or an escape. The visible
/// text never changes. Only the tags the editor knows are touched.
pub fn normalize(raw: &str) -> String {
    raw.split('\n').map(normalize_line).collect::<Vec<_>>().join("\n")
}

fn normalize_line(line: &str) -> String {
    enum Piece {
        Text(String),
        Open(String),
        Close(String),
        Removed,
    }
    let mut pieces: Vec<Piece> = Vec::new();
    // Stack of (name, index of the opener in pieces, text pieces seen so far).
    let mut stack: Vec<(String, usize, usize)> = Vec::new();
    let mut text_count = 0usize;
    let mut i = 0;
    while i < line.len() {
        let rest = &line[i..];
        if let Some(tag) = read_tag(rest) {
            if KNOWN_TAGS.contains(&tag.name) {
                if tag.closing {
                    if let Some(at) = stack.iter().rposition(|(n, _, _)| n == tag.name) {
                        let (_, opener, seen) = stack.remove(at);
                        if seen == text_count && !is_list_tag(tag.name) {
                            pieces[opener] = Piece::Removed;
                            pieces.push(Piece::Removed);
                        } else {
                            pieces.push(Piece::Close(tag.name.to_string()));
                        }
                    }
                } else {
                    stack.push((tag.name.to_string(), pieces.len(), text_count));
                    pieces.push(Piece::Open(line[i..i + tag.len].to_string()));
                }
            } else {
                pieces.push(Piece::Text(line[i..i + tag.len].to_string()));
                text_count += 1;
            }
            i += tag.len;
        } else if let Some((_, len)) = read_entity(rest) {
            pieces.push(Piece::Text(rest[..len].to_string()));
            text_count += 1;
            i += len;
        } else {
            // A character that is not part of a tag or an escape. A stray
            // angle bracket or ampersand is stored as an escape, so that no
            // edit can ever join strays into a hidden tag or an escape.
            let c = rest.chars().next().unwrap();
            match c {
                '<' => pieces.push(Piece::Text("&lt;".to_string())),
                '&' => pieces.push(Piece::Text("&amp;".to_string())),
                _ => pieces.push(Piece::Text(c.to_string())),
            }
            text_count += 1;
            i += c.len_utf8();
        }
    }
    let mut out = String::new();
    let unclosed: Vec<(String, usize)> = stack
        .iter()
        .map(|(n, at, seen)| (n.clone(), if *seen == text_count && !is_list_tag(n) { *at } else { usize::MAX })).collect();
    for (_, at) in &unclosed {
        if *at != usize::MAX {
            pieces[*at] = Piece::Removed;
        }
    }
    for piece in &pieces {
        match piece {
            Piece::Text(t) | Piece::Open(t) => out.push_str(t),
            Piece::Close(name) => {
                out.push_str("</");
                out.push_str(name);
                out.push('>');
            }
            Piece::Removed => {}
        }
    }
    for (name, at) in unclosed.iter().rev() {
        if *at == usize::MAX {
            out.push_str("</");
            out.push_str(name);
            out.push('>');
        }
    }
    out
}

impl Doc {
    pub fn new(raw: &str, reveal: bool) -> Doc {
        if reveal {
            parse_revealed(raw)
        } else {
            parse(raw)
        }
    }

    fn atoms_before(&self, vis: usize) -> usize {
        self.atoms.partition_point(|a| a.vis.start < vis)
    }

    fn is_newline(&self, atom: &Atom) -> bool {
        &self.vis[atom.vis.clone()] == "\n"
    }

    /// The raw offset where text typed at visible offset `vis` goes. After a
    /// character, that is straight after it, so typing at the end of bold text
    /// stays bold. At the start of a line it is after any tags opened there, so
    /// typing at the start of a heading stays in the heading.
    pub fn vis_to_raw_insert(&self, vis: usize) -> usize {
        if self.reveal {
            return vis.min(self.raw.len());
        }
        let n = self.atoms_before(vis);
        let next = self.atoms.get(n);
        let at = match n.checked_sub(1).map(|p| &self.atoms[p]) {
            Some(prev) if !self.is_newline(prev) => return prev.raw.end,
            Some(prev) => next.map_or(prev.raw.end, |a| a.raw.start),
            None => next.map_or(self.raw.len(), |a| a.raw.start),
        };
        // An empty list item holds its tags and no text. Text typed there goes
        // between them, so that it stays in the list.
        let line_start = n.checked_sub(1).map_or(0, |p| self.atoms[p].raw.end);
        if next.is_none_or(|a| self.is_newline(a)) {
            let bound = next.map_or(self.raw.len(), |a| a.raw.start);
            let mut i = line_start;
            while let Some(tag) = read_tag(&self.raw[i..bound]) {
                if tag.closing || !is_list_tag(tag.name) {
                    break;
                }
                i += tag.len;
            }
            if i > line_start {
                return i;
            }
        }
        at
    }

    /// The raw range holding the visible characters in `vis`.
    pub fn vis_range_to_raw(&self, vis: Range<usize>) -> Range<usize> {
        if self.reveal || vis.is_empty() {
            let at = self.vis_to_raw_insert(vis.start);
            return if self.reveal { vis.start..vis.end.min(self.raw.len()) } else { at..at };
        }
        let first = self.atoms_before(vis.start);
        let last = self.atoms_before(vis.end);
        self.atoms[first].raw.start..self.atoms[last - 1].raw.end
    }

    /// The visible offset for a raw offset. A raw offset inside a hidden tag or
    /// an escape maps to the next visible character.
    pub fn raw_to_vis(&self, raw: usize) -> usize {
        if self.reveal {
            return raw.min(self.vis.len());
        }
        let n = self.atoms.partition_point(|a| a.raw.end <= raw);
        self.atoms.get(n).map_or(self.vis.len(), |a| a.vis.start)
    }

    /// Replaces a visible range with typed text and returns the new raw text.
    /// Typed text is escaped, so typing `<` stores `&lt;`.
    pub fn replace(&self, vis: Range<usize>, text: &str) -> String {
        let at = self.vis_range_to_raw(vis);
        if self.reveal {
            let mut raw = String::with_capacity(self.raw.len() + text.len());
            raw.push_str(&self.raw[..at.start]);
            raw.push_str(text);
            raw.push_str(&self.raw[at.end..]);
            return raw;
        }
        // Stray brackets are escaped before the edit, so that the edit cannot
        // join them into a tag.
        let (clean, cut) = escape_strays(&self.raw, [at.start, at.end]);
        let [mut start, end] = cut;
        let joins_lines = clean[start..end].contains('\n');
        if joins_lines {
            // A removal that begins at the first character of a line and runs
            // past its line break takes the whole line, tags included, so the
            // next line does not inherit them.
            let line_start = clean[..start].rfind('\n').map_or(0, |i| i + 1);
            if !visible_before(&clean[line_start..start]) {
                start = line_start;
            }
        }
        let before = open_tags(&clean[..start]);
        let mut middle = String::new();
        let typed = escape(text);
        let mut lines = typed.split('\n');
        middle.push_str(lines.next().unwrap_or(""));
        for line in lines {
            // A line break inside styled text closes the styles on the first
            // half and opens them again on the second.
            middle.push_str(&closers(&before, 0));
            middle.push('\n');
            middle.push_str(&openers(&before, 0));
            middle.push_str(line);
        }
        if joins_lines {
            // The text after the removal keeps the styles it had.
            let after = open_tags(&clean[..end]);
            let common = before.iter().zip(&after).take_while(|(a, b)| a == b).count();
            middle.push_str(&closers(&before, common));
            middle.push_str(&openers(&after, common));
        }
        let first_line = clean[..start].matches('\n').count();
        let touched = first_line + middle.matches('\n').count();
        let raw = normalize(&format!("{}{}{}", &clean[..start], middle, &clean[end..]));
        if !joins_lines {
            return raw;
        }
        raw.split('\n')
            .enumerate()
            .map(|(n, line)| if (first_line..=touched).contains(&n) { one_list(&one_heading(line)) } else { line.to_string() })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Style runs for a visible range, as (length in bytes, style).
    pub fn runs(&self, vis: Range<usize>) -> Vec<(usize, Style)> {
        let mut runs: Vec<(usize, Style)> = Vec::new();
        let first = self.atoms_before(vis.start);
        for atom in &self.atoms[first..] {
            if atom.vis.start >= vis.end {
                break;
            }
            match runs.last_mut() {
                Some((len, style)) if *style == atom.style => *len += atom.vis.len(),
                _ => runs.push((atom.vis.len(), atom.style.clone())),
            }
        }
        runs
    }

    /// Like `runs`, but cuts the runs at the edges of `mark`, the text an input
    /// method is composing, and reports whether each piece is inside it.
    pub fn runs_with_mark(&self, vis: Range<usize>, mark: Option<&Range<usize>>) -> Vec<(usize, Style, bool)> {
        let mut out = Vec::new();
        let mut at = vis.start;
        for (len, style) in self.runs(vis) {
            let end = at + len;
            let mut cuts = vec![at];
            if let Some(m) = mark {
                for edge in [m.start, m.end] {
                    if edge > at && edge < end {
                        cuts.push(edge);
                    }
                }
            }
            cuts.sort_unstable();
            cuts.push(end);
            for pair in cuts.windows(2) {
                let inside = mark.is_some_and(|m| pair[0] >= m.start && pair[1] <= m.end);
                out.push((pair[1] - pair[0], style.clone(), inside));
            }
            at = end;
        }
        out
    }

    pub fn paragraphs(&self) -> Vec<Paragraph> {
        let mut out = Vec::new();
        let mut start = 0;
        let mut lines = self.raw.split('\n');
        for piece in self.vis.split('\n') {
            let list = if self.reveal { ListKind::None } else { lines.next().map_or(ListKind::None, line_list) };
            let range = start..start + piece.len();
            let heading = self
                .atoms
                .get(self.atoms_before(range.start))
                .filter(|a| a.vis.start < range.end)
                .map_or(0, |a| a.style.heading);
            out.push(Paragraph { vis: range, heading, list });
            start += piece.len() + 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_unchanged() {
        let doc = parse("hello");
        assert_eq!(doc.vis, "hello");
        assert_eq!(doc.atoms.len(), 5);
    }

    #[test]
    fn tags_are_hidden() {
        let doc = parse("a <Bold>b</Bold> c");
        assert_eq!(doc.vis, "a b c");
    }

    #[test]
    fn bold_color_and_heading_styles_apply() {
        let doc = parse("<H1>T</H1>\n<Bold>b</Bold><Color value=\"rgb(180,40,40)\">c</Color>");
        assert_eq!(doc.vis, "T\nbc");
        assert_eq!(doc.atoms[0].style.heading, 1);
        assert!(doc.atoms[2].style.bold);
        assert_eq!(doc.atoms[3].style.color, Some(Rgb(180, 40, 40)));
        assert_eq!(doc.paragraphs()[0].heading, 1);
        assert_eq!(doc.paragraphs()[1].heading, 0);
    }

    #[test]
    fn nested_tags_combine() {
        let doc = parse("<Bold><Italic>x</Italic></Bold>");
        let style = &doc.atoms[0].style;
        assert!(style.bold && style.italic);
    }

    #[test]
    fn escapes_show_as_one_character() {
        let doc = parse("a &lt; b &amp; c");
        assert_eq!(doc.vis, "a < b & c");
        assert_eq!(doc.atoms[2].raw, 2..6);
        assert_eq!(doc.atoms[2].vis, 2..3);
    }

    #[test]
    fn unknown_tags_are_hidden_and_contents_shown() {
        assert_eq!(parse("<Marquee speed=\"3\">hi</Marquee>").vis, "hi");
    }

    #[test]
    fn a_lone_angle_bracket_is_kept_as_text() {
        assert_eq!(parse("a < b").vis, "a < b");
    }

    #[test]
    fn unknown_entities_are_kept_as_text() {
        assert_eq!(parse("&nbsp;").vis, "&nbsp;");
    }

    #[test]
    fn inline_tags_end_at_a_line_break() {
        let doc = parse("<Bold>a\nb</Bold>");
        assert!(doc.atoms[0].style.bold);
        assert!(!doc.atoms[2].style.bold);
    }

    #[test]
    fn colors_parse() {
        assert_eq!(parse_color("rgb(1, 2, 3)"), Some(Rgb(1, 2, 3)));
        assert_eq!(parse_color("#ff8000"), Some(Rgb(255, 128, 0)));
        assert_eq!(parse_color("rgb(1,2)"), None);
        assert_eq!(parse_color("rgb(300,0,0)"), None);
        assert_eq!(parse_color("blue"), None);
    }

    #[test]
    fn escaping_covers_angle_brackets_and_ampersands() {
        assert_eq!(escape("a<b & c"), "a&lt;b &amp; c");
    }

    #[test]
    fn visible_and_raw_offsets_round_trip_on_visible_characters() {
        let doc = parse("ab<Bold>c&lt;d</Bold>e");
        // Visible text is "abc<de".
        assert_eq!(doc.vis, "abc<de");
        for vis in 0..=doc.vis.len() {
            let raw = doc.vis_to_raw_insert(vis);
            assert_eq!(doc.raw_to_vis(raw), vis, "vis {vis} raw {raw}");
        }
    }

    #[test]
    fn typing_after_bold_text_stays_inside_the_tag() {
        let doc = parse("a <Bold>bc</Bold> d");
        assert_eq!(doc.replace(4..4, "x"), "a <Bold>bcx</Bold> d");
    }

    #[test]
    fn typing_at_the_start_of_a_heading_stays_inside_it() {
        let doc = parse("<H1>Title</H1>\nbody");
        assert_eq!(doc.replace(0..0, "A"), "<H1>ATitle</H1>\nbody");
    }

    #[test]
    fn typing_an_angle_bracket_stores_an_escape() {
        let doc = parse("ab");
        assert_eq!(doc.replace(1..1, "<"), "a&lt;b");
        assert_eq!(doc.replace(1..1, "&"), "a&amp;b");
    }

    #[test]
    fn deleting_an_escaped_character_removes_the_whole_escape() {
        let doc = parse("a&lt;b");
        assert_eq!(doc.replace(1..2, ""), "ab");
    }

    #[test]
    fn deleting_all_text_in_a_tag_removes_the_empty_pair() {
        let doc = parse("a <Bold>bc</Bold> d");
        assert_eq!(doc.replace(2..4, ""), "a  d");
    }

    #[test]
    fn deleting_across_a_closing_tag_keeps_tags_balanced() {
        let doc = parse("<Bold>ab</Bold>cd");
        // The text after the closing tag joins the bold text.
        assert_eq!(doc.replace(1..3, ""), "<Bold>ad</Bold>");
    }

    #[test]
    fn deleting_across_a_line_break_closes_open_tags() {
        let doc = parse("<H1>Title</H1>\nbody");
        let raw = doc.replace(3..7, "");
        assert_eq!(parse(&raw).vis, "Titody");
        assert_eq!(normalize(&raw), raw);
    }

    #[test]
    fn typing_accented_text_works_with_multibyte_characters() {
        let doc = parse("caf<Bold>e</Bold>");
        let raw = doc.replace(3..3, "\u{e9}");
        assert_eq!(parse(&raw).vis, "caf\u{e9}e");
    }

    #[test]
    fn normalize_drops_orphan_closers_and_closes_open_tags() {
        assert_eq!(normalize("a</Bold>b"), "ab");
        assert_eq!(normalize("<Bold>a"), "<Bold>a</Bold>");
        assert_eq!(normalize("<Bold></Bold>x"), "x");
        assert_eq!(normalize("<Bold>a\nb</Bold>"), "<Bold>a</Bold>\nb");
    }

    #[test]
    fn normalize_escapes_stray_brackets_and_keeps_the_visible_text() {
        for raw in ["a < b> c", "<Bold<Italic></Italic>>x", "&lt", "a & b", "</Bold x>", "<1>"] {
            let once = normalize(raw);
            assert_eq!(parse(&once).vis, parse(raw).vis, "{raw}");
            assert_eq!(normalize(&once), once, "{raw}");
            assert!(!once.contains("< "), "{once}");
        }
        assert_eq!(normalize("a < b"), "a &lt; b");
    }

    #[test]
    fn normalize_leaves_unknown_tags_alone() {
        assert_eq!(normalize("<Bubble>a\nb</Bubble>"), "<Bubble>a\nb</Bubble>");
    }

    #[test]
    fn runs_group_equal_styles() {
        let doc = parse("a<Bold>bc</Bold>d");
        let runs = doc.runs(0..4);
        assert_eq!(runs.iter().map(|r| r.0).collect::<Vec<_>>(), vec![1, 2, 1]);
        assert!(runs[1].1.bold);
    }

    #[test]
    fn runs_cover_a_paragraph_range_only() {
        let doc = parse("<Bold>ab</Bold>\ncd");
        assert_eq!(doc.runs(3..5), vec![(2, Style::default())]);
    }

    #[test]
    fn marked_text_is_cut_out_of_runs() {
        let doc = parse("a<Bold>bcd</Bold>e");
        let runs = doc.runs_with_mark(0..5, Some(&(2..4)));
        let shape: Vec<_> = runs.iter().map(|r| (r.0, r.1.bold, r.2)).collect();
        assert_eq!(shape, vec![(1, false, false), (1, true, false), (2, true, true), (1, false, false)]);
    }

    #[test]
    fn runs_without_a_mark_are_not_marked() {
        let doc = parse("abc");
        assert_eq!(doc.runs_with_mark(0..3, None), vec![(3, Style::default(), false)]);
    }

    #[test]
    fn paragraphs_split_at_line_breaks() {
        let doc = parse("ab\n\ncd");
        let ranges: Vec<_> = doc.paragraphs().into_iter().map(|p| p.vis).collect();
        assert_eq!(ranges, vec![0..2, 3..3, 4..6]);
    }

    #[test]
    fn revealed_text_shows_tags_and_edits_raw_text() {
        let doc = parse_revealed("<Bold>a&lt;</Bold>");
        assert_eq!(doc.vis, "<Bold>a&lt;</Bold>");
        assert_eq!(doc.replace(6..7, "b"), "<Bold>b&lt;</Bold>");
        assert_eq!(doc.replace(6..6, "<"), "<Bold><a&lt;</Bold>");
    }

    #[test]
    fn switching_to_revealed_and_back_keeps_the_caret_on_the_same_character() {
        let doc = parse("a<Bold>bc</Bold>");
        let shown = doc.vis_to_raw_insert(2); // after b
        let back = doc.raw_to_vis(shown);
        assert_eq!(back, 2);
    }

    #[test]
    fn raw_offset_inside_a_tag_maps_to_the_next_visible_character() {
        let doc = parse("a<Bold>bc</Bold>");
        assert_eq!(doc.raw_to_vis(3), 1);
    }
}
