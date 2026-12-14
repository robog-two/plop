//! Markdown from a document.
//!
//! Each line of the editor becomes its own paragraph, with a blank line
//! between paragraphs, and an empty line in the editor stays as one more blank
//! line. Characters that Markdown would read as markup are escaped. Bold and
//! italic are written with asterisks, and with HTML tags in the rare places
//! where asterisks would not be read as intended. Colors are left out.

use super::{blocks, Block};
use crate::lists::ListKind;

pub fn markdown(raw: &str) -> String {
    let mut out = String::new();
    let mut before = ListKind::None;
    for block in blocks(raw) {
        let line = line(&block);
        // Items of one list follow each other without a blank line.
        let same_list = block.list != ListKind::None && block.list == before;
        before = block.list;
        if line.is_empty() {
            out.push('\n');
        } else {
            if !out.is_empty() && !same_list {
                out.push('\n');
            }
            out.push_str(&line);
            out.push('\n');
        }
    }
    let end = out.trim_end_matches('\n').len();
    if end == 0 {
        return String::new();
    }
    out.truncate(end + 1);
    out
}

#[derive(Clone, Copy)]
struct Ch {
    c: char,
    bold: bool,
    italic: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Bold,
    Italic,
}

impl Ch {
    fn has(&self, mark: Mark) -> bool {
        match mark {
            Mark::Bold => self.bold,
            Mark::Italic => self.italic,
        }
    }
}

fn line(block: &Block) -> String {
    let mut chars: Vec<Ch> = block
        .runs
        .iter()
        .flat_map(|r| r.text.chars().map(|c| Ch { c, bold: r.bold, italic: r.italic }))
        .collect();
    while chars.last().is_some_and(|c| c.c.is_whitespace()) {
        chars.pop();
    }
    // Spaces at the start would be dropped, or turn the line into code, so
    // they are written as spaces that Markdown keeps.
    let indent = chars.iter().take_while(|c| c.c.is_whitespace()).count();
    let marker = match block.list {
        ListKind::None => String::new(),
        ListKind::Bullet => "- ".to_string(),
        ListKind::Number => format!("{}. ", block.number.max(1)),
    };
    let mut prefix = match block.heading {
        0 => marker.clone(),
        n => format!("{marker}{} ", "#".repeat(n.min(6) as usize)),
    };
    for c in chars.drain(..indent) {
        prefix.push_str(&"&nbsp;".repeat(if c.c == '\t' { 4 } else { 1 }));
    }
    if chars.is_empty() {
        // An empty item still counts, so the next ones keep their numbers.
        return marker.trim_end().to_string();
    }
    unstyle_spaces(&mut chars);
    let escaped = escapes(&chars, block.heading > 0);
    let body = styled(&chars, &escaped, false).unwrap_or_else(|| styled(&chars, &escaped, true).unwrap_or_default());
    prefix + &body
}

/// A style cannot begin or end with a space in Markdown, so a stretch of
/// spaces only keeps the styles that the text on both sides has.
fn unstyle_spaces(chars: &mut [Ch]) {
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].c.is_whitespace() {
            i += 1;
            continue;
        }
        let end = i + chars[i..].iter().take_while(|c| c.c.is_whitespace()).count();
        let left = i.checked_sub(1).map(|p| chars[p]);
        let right = chars.get(end).copied();
        let bold = left.is_some_and(|c| c.bold) && right.is_some_and(|c| c.bold);
        let italic = left.is_some_and(|c| c.italic) && right.is_some_and(|c| c.italic);
        for c in &mut chars[i..end] {
            c.bold = bold;
            c.italic = italic;
        }
        i = end;
    }
}

/// Which characters need a backslash so they are read as themselves.
fn escapes(chars: &[Ch], heading: bool) -> Vec<bool> {
    let n = chars.len();
    let tildes = chars.iter().filter(|c| c.c == '~').count();
    let mut out: Vec<bool> = (0..n)
        .map(|i| match chars[i].c {
            '\\' | '`' | '*' | '[' | ']' | '<' => true,
            // Inside a word an underscore is only a character, as in file_name.
            '_' => {
                let inside = |j: Option<usize>| {
                    j.and_then(|j| chars.get(j)).is_some_and(|c| {
                        c.c.is_alphanumeric() && c.bold == chars[i].bold && c.italic == chars[i].italic
                    })
                };
                !(inside(i.checked_sub(1)) && inside(Some(i + 1)))
            }
            // Strikethrough needs two.
            '~' => tildes > 1,
            '&' => starts_entity(&chars[i + 1..]),
            _ => false,
        })
        .collect();
    let space_or_end = |i: usize| chars.get(i).map_or(true, |c| c.c.is_whitespace());
    if heading {
        // Hashes at the end of a heading would be taken as its closing marks.
        let start = n - chars.iter().rev().take_while(|c| c.c == '#').count();
        if start < n && (start == 0 || chars[start - 1].c.is_whitespace()) {
            out[start] = true;
        }
        return out;
    }
    // Marks that mean something only at the start of a line.
    match chars[0].c {
        '#' | '>' => out[0] = true,
        '+' if space_or_end(1) => out[0] = true,
        '-' if space_or_end(1) || chars.iter().all(|c| c.c == '-' || c.c.is_whitespace()) => out[0] = true,
        _ => {}
    }
    // "1. " and "1) " would start a numbered list.
    let digits = chars.iter().take_while(|c| c.c.is_ascii_digit()).count();
    if (1..=9).contains(&digits) && chars.get(digits).is_some_and(|c| c.c == '.' || c.c == ')') && space_or_end(digits + 1) {
        out[digits] = true;
    }
    out
}

/// True when the text after an ampersand makes it read as a character
/// reference, such as "amp;" or "#38;".
fn starts_entity(rest: &[Ch]) -> bool {
    let skip = usize::from(rest.first().is_some_and(|c| c.c == '#'));
    let name = rest[skip..].iter().take_while(|c| c.c.is_ascii_alphanumeric()).count();
    name > 0 && rest.get(skip + name).is_some_and(|c| c.c == ';')
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Space,
    Punctuation,
    Word,
    /// Emoji, combining marks and other things that are not surely either.
    Other,
}

fn class(c: Option<char>) -> Class {
    match c {
        None => Class::Space,
        Some(c) if c.is_whitespace() => Class::Space,
        Some(c) if c.is_alphanumeric() => Class::Word,
        Some(c) if c.is_ascii_punctuation() => Class::Punctuation,
        Some('\u{2010}'..='\u{2027}' | '\u{3001}'..='\u{3011}' | '\u{AB}' | '\u{BB}' | '\u{A1}' | '\u{BF}') => {
            Class::Punctuation
        }
        Some(_) => Class::Other,
    }
}

/// Writes the line with its bold and italic marks. With asterisks it answers
/// None when Markdown would not read some mark as meant. With HTML tags it
/// always answers.
fn styled(chars: &[Ch], escaped: &[bool], html: bool) -> Option<String> {
    let both = chars.iter().any(|c| c.bold) && chars.iter().any(|c| c.italic);
    let mut out = String::new();
    let mut open: Vec<Mark> = Vec::new();
    for i in 0..=chars.len() {
        let next = chars.get(i);
        let wanted = |m: Mark| next.is_some_and(|c| c.has(m));
        let keep = open.iter().position(|&m| !wanted(m)).unwrap_or(open.len());
        let closed = open.len() > keep;
        for mark in open.drain(keep..).rev() {
            out.push_str(match (mark, html) {
                (Mark::Bold, false) => "**",
                (Mark::Italic, false) => "*",
                (Mark::Bold, true) => "</strong>",
                (Mark::Italic, true) => "</em>",
            });
        }
        let mut new: Vec<Mark> =
            [Mark::Bold, Mark::Italic].into_iter().filter(|&m| wanted(m) && !open.contains(&m)).collect();
        // The style that lasts longer goes outside.
        let lasts = |m: Mark| chars[i..].iter().take_while(|c| c.has(m)).count();
        new.sort_by_key(|&m| std::cmp::Reverse(lasts(m)));
        for &mark in &new {
            out.push_str(match (mark, html) {
                (Mark::Bold, false) => "**",
                (Mark::Italic, false) => "*",
                (Mark::Bold, true) => "<strong>",
                (Mark::Italic, true) => "<em>",
            });
        }
        let opened = !new.is_empty();
        open.extend(new);
        if !html && (closed || opened) {
            let before = class(i.checked_sub(1).map(|p| chars[p].c));
            let after = class(next.map(|c| c.c));
            let edge = |c: Class| matches!(c, Class::Space | Class::Punctuation);
            let reads = match (closed, opened) {
                (true, true) => false,
                (false, true) => after == Class::Word || edge(before),
                _ => before == Class::Word || edge(after),
            };
            if !reads || (both && before == Class::Word && after == Class::Word) {
                return None;
            }
        }
        if let Some(c) = next {
            if escaped[i] {
                out.push('\\');
            }
            out.push(c.c);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(raw: &str) -> String {
        markdown(raw).trim_end_matches('\n').to_string()
    }

    #[test]
    fn headings_bold_and_italic() {
        assert_eq!(
            markdown("<H1>One</H1>\n<H2>Two</H2>\n<H3>Three</H3>\na <Bold>b</Bold> <Italic>c</Italic> <Bold><Italic>d</Italic></Bold>"),
            "# One\n\n## Two\n\n### Three\n\na **b** *c **d***\n"
        );
        assert_eq!(one("x <Bold><Italic>d</Italic></Bold>"), "x ***d***");
    }

    #[test]
    fn lines_are_paragraphs_and_empty_lines_are_kept() {
        assert_eq!(markdown("a\nb\n\nc\n\n\n"), "a\n\nb\n\n\nc\n");
        assert_eq!(markdown(""), "");
        assert_eq!(markdown("\n\n"), "");
    }

    #[test]
    fn literal_markup_characters_are_escaped() {
        assert_eq!(one("a*b* `c` [d](e) \\ &lt;f>"), "a\\*b\\* \\`c\\` \\[d\\](e) \\\\ \\<f>");
        assert_eq!(one("_x_ and file_name"), "\\_x\\_ and file_name");
        assert_eq!(one("AT&T & &amp;copy; a?x=1&y=2"), "AT&T & \\&copy; a?x=1&y=2");
        assert_eq!(one("~5 minutes"), "~5 minutes");
        assert_eq!(one("~~no~~"), "\\~\\~no\\~\\~");
    }

    #[test]
    fn marks_at_the_start_of_a_line_are_escaped() {
        for (raw, out) in [
            ("# not a heading", "\\# not a heading"),
            ("> not a quote", "\\> not a quote"),
            ("- not a list", "\\- not a list"),
            ("+ not a list", "\\+ not a list"),
            ("* not a list", "\\* not a list"),
            ("---", "\\---"),
            ("1. not a list", "1\\. not a list"),
            ("12) not a list", "12\\) not a list"),
            ("-5 and 3.5", "-5 and 3.5"),
            ("1.5 litres", "1.5 litres"),
        ] {
            assert_eq!(one(raw), out, "{raw}");
        }
    }

    #[test]
    fn a_heading_keeps_its_hashes() {
        assert_eq!(one("<H1>C# and F #</H1>"), "# C# and F \\#");
        assert_eq!(one("<H2>1. First</H2>"), "## 1. First");
    }

    #[test]
    fn indented_lines_do_not_become_code() {
        assert_eq!(one("    four"), "&nbsp;&nbsp;&nbsp;&nbsp;four");
        assert_eq!(one("\tx  "), "&nbsp;&nbsp;&nbsp;&nbsp;x");
    }

    #[test]
    fn spaces_move_outside_the_marks() {
        assert_eq!(one("a<Bold> b </Bold>c"), "a **b** c");
        assert_eq!(one("<Bold>a </Bold><Italic>b</Italic>"), "**a** *b*");
    }

    #[test]
    fn a_style_inside_a_style_nests() {
        assert_eq!(one("<Bold>a <Italic>b</Italic> c</Bold>"), "**a *b* c**");
        assert_eq!(one("<Italic><Bold>a</Bold> b</Italic>"), "***a** b*");
    }

    #[test]
    fn part_of_a_word_can_be_bold() {
        assert_eq!(one("un<Bold>bel</Bold>ievable"), "un**bel**ievable");
    }

    #[test]
    fn html_tags_are_used_where_asterisks_would_not_work() {
        assert_eq!(one("a<Bold>\"b\"</Bold>c"), "a<strong>\"b\"</strong>c");
        assert_eq!(one("<Italic>a</Italic><Bold>b</Bold>"), "<em>a</em><strong>b</strong>");
        assert_eq!(one("x<Italic>y<Bold>z</Bold></Italic>"), "x<em>y<strong>z</strong></em>");
    }

    #[test]
    fn other_scripts_and_emoji_pass_through() {
        assert_eq!(one("caf\u{e9} \u{65e5}\u{672c} <Bold>\u{1F600}</Bold>"), "caf\u{e9} \u{65e5}\u{672c} **\u{1F600}**");
    }

    #[test]
    fn bulleted_and_numbered_items_become_list_lines_without_blank_lines_between() {
        assert_eq!(markdown("<Bullet>a</Bullet>\n<Bullet>b <Bold>c</Bold></Bullet>"), "- a\n- b **c**\n");
        assert_eq!(markdown("<Number>a</Number>\n<Number>b</Number>\n<Number>c</Number>"), "1. a\n2. b\n3. c\n");
    }

    #[test]
    fn a_list_is_set_apart_from_the_text_around_it_and_numbers_restart() {
        assert_eq!(
            markdown("before\n<Number>a</Number>\n<Number>b</Number>\nbetween\n<Number>c</Number>\n<Bullet>d</Bullet>"),
            "before\n\n1. a\n2. b\n\nbetween\n\n1. c\n\n- d\n"
        );
    }

    #[test]
    fn empty_items_are_kept_and_count_in_numbers() {
        assert_eq!(markdown("<Number>a</Number>\n<Number></Number>\n<Number>c</Number>"), "1. a\n2.\n3. c\n");
        assert_eq!(markdown("<Bullet>a</Bullet>\n<Bullet></Bullet>"), "- a\n-\n");
    }

    #[test]
    fn a_heading_in_an_item_and_text_that_looks_like_markup_are_safe() {
        assert_eq!(markdown("<Bullet><H2>t</H2></Bullet>"), "- ## t\n");
        assert_eq!(markdown("<Bullet>1. x</Bullet>"), "- 1\\. x\n");
    }
}
