//! Export of a document's text and styling to other formats. Nothing here
//! touches the document, its package or its save state: every function takes
//! the raw text and returns or writes something new.

pub mod docx;
pub mod file;
pub mod markdown;
pub mod odt;
#[cfg(target_os = "macos")]
pub mod pdf;
// Other platforms cannot lay out a PDF yet; see pdf_other.rs.
#[cfg(not(target_os = "macos"))]
#[path = "pdf_other.rs"]
pub mod pdf;

use crate::lists::{self, ListKind};
use crate::tags::{self, Rgb};

/// Space around the text on every side of a PDF page, in points. 72 points are one inch.
pub const PAGE_MARGIN: f64 = 72.0;
/// The size of body text in a PDF, in points.
pub const PAGE_BODY_SIZE: f64 = 12.0;
/// The text color of a PDF, which Word and OpenDocument files share, as hex digits.
pub const TEXT_COLOR_HEX: &str = "1D1D1F";
/// The family of text in a PDF. Word and OpenDocument files name it too and
/// fall back to Helvetica and Arial where it is not installed.
pub const FONT_FAMILY: &str = "Avenir";
/// The family a reader falls back to where the main one is not installed.
pub const FALLBACK_FAMILY: &str = "Helvetica Neue";

/// The space between two paragraphs in a PDF, in points: the editor's gap in
/// proportion to the text size (12 of 17), and less between items of a list.
pub fn gap_between(above: ListKind, below: ListKind) -> f64 {
    f64::from(lists::gap_after(above, Some(below), 12.0)) * PAGE_BODY_SIZE / 17.0
}

/// The indent of the text of a list item in a PDF, in points.
pub fn list_indent() -> f64 {
    f64::from(lists::indent(ListKind::Bullet, PAGE_BODY_SIZE as f32))
}

/// How far a list marker ends before its text in a PDF, in points.
pub fn marker_gap() -> f64 {
    f64::from(lists::GAP_EM) * PAGE_BODY_SIZE
}

/// Text made safe for XML content or an attribute value. Characters XML cannot
/// hold at all are dropped.
pub(crate) fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// A stretch of one line with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub color: Option<Rgb>,
}

/// One line of the editor, which is one paragraph.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    /// 0 for body text, 1 to 3 for headings.
    pub heading: u8,
    /// Whether the line is an item of a bulleted or numbered list.
    pub list: ListKind,
    /// The position of a numbered item in its list, counting from 1. Zero otherwise.
    pub number: usize,
    pub runs: Vec<Run>,
}

/// The paragraphs of a document as the editor shows them: hidden tags turned
/// into styles, and escapes into the characters they stand for.
pub fn blocks(raw: &str) -> Vec<Block> {
    let doc = tags::parse(&tags::normalize(raw));
    let paragraphs = doc.paragraphs();
    let numbers = lists::numbers(&paragraphs.iter().map(|p| p.list).collect::<Vec<_>>());
    paragraphs
        .into_iter()
        .zip(numbers)
        .map(|(p, number)| {
            let mut at = p.vis.start;
            let mut runs = Vec::new();
            for (len, style) in doc.runs(p.vis.clone()) {
                // A carriage return left over from pasted text is not shown.
                let text = doc.vis[at..at + len].replace('\r', "");
                at += len;
                if !text.is_empty() {
                    runs.push(Run { text, bold: style.bold, italic: style.italic, color: style.color });
                }
            }
            Block { heading: p.heading, list: p.list, number, runs }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, bold: bool, italic: bool) -> Run {
        Run { text: text.into(), bold, italic, color: None }
    }

    #[test]
    fn tags_become_styles_and_escapes_become_characters() {
        let b = blocks("<H2>T &amp; U</H2>\na <Bold>b<Italic>c</Italic></Bold>\n\n&lt;x>\r");
        assert_eq!(b.len(), 4);
        assert_eq!(b[0], Block { heading: 2, runs: vec![run("T & U", false, false)], ..Block::default() });
        assert_eq!(b[1].runs, vec![run("a ", false, false), run("b", true, false), run("c", true, true)]);
        assert_eq!(b[2], Block::default());
        assert_eq!(b[3].runs, vec![run("<x>", false, false)]);
    }

    #[test]
    fn color_is_carried_and_unknown_tags_are_dropped() {
        let b = blocks("<Color value=\"#ff0000\">r</Color><Bubble>s</Bubble>");
        assert_eq!(b[0].runs[0].color, Some(Rgb(255, 0, 0)));
        assert_eq!(b[0].runs[1], run("s", false, false));
    }

    #[test]
    fn list_items_carry_their_kind_and_number() {
        let b = blocks("a\n<Number>x</Number>\n<Number>y</Number>\n<Bullet>z</Bullet>\n<Number></Number>");
        let got: Vec<_> = b.iter().map(|b| (b.list, b.number)).collect();
        assert_eq!(
            got,
            vec![
                (ListKind::None, 0),
                (ListKind::Number, 1),
                (ListKind::Number, 2),
                (ListKind::Bullet, 0),
                (ListKind::Number, 1),
            ]
        );
        assert!(b[4].runs.is_empty());
    }
}
