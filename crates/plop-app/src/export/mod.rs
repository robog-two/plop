//! Export of a document's text and styling to other formats. Nothing here
//! touches the document, its package or its save state: every function takes
//! the raw text and returns or writes something new.

pub mod file;
pub mod markdown;
pub mod pdf;

use crate::tags::{self, Rgb};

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
    pub runs: Vec<Run>,
}

/// The paragraphs of a document as the editor shows them: hidden tags turned
/// into styles, and escapes into the characters they stand for.
pub fn blocks(raw: &str) -> Vec<Block> {
    let doc = tags::parse(&tags::normalize(raw));
    doc.paragraphs()
        .into_iter()
        .map(|p| {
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
            Block { heading: p.heading, runs }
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
        assert_eq!(b[0], Block { heading: 2, runs: vec![run("T & U", false, false)] });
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
}
