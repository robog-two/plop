//! Turning file bytes into paragraphs. More formats come later behind the
//! same trait.

use crate::Result;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedParagraph {
    pub text: String,
    /// Where in the source this came from, such as a page. Empty when unknown.
    pub locator: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    pub title: String,
    pub paragraphs: Vec<ExtractedParagraph>,
}

/// What a first look at a source gave.
pub enum Pass {
    Done(Extracted),
    /// Some pages are only pictures and still have to be read, which is slow.
    Scan(Box<dyn Scan>),
}

/// The pages of a source that have to be read from their pictures, a few at a
/// time. Pages are numbered from 0.
pub trait Scan: Send {
    /// How many pages need reading.
    fn total(&self) -> usize;
    /// How many of those are done.
    fn done(&self) -> usize;
    /// Takes pages read earlier, as `turn` reported them, so they are not read again.
    fn restore(&mut self, pages: HashMap<usize, String>);
    /// Reads up to `max` more pages of the file at `path`, reporting each with
    /// its number, its text and how many are done by then. True when none are
    /// left. Fails with `IndexError::Stopped` between pages once `stop` is set.
    fn turn(
        &mut self,
        path: &Path,
        max: usize,
        stop: &AtomicBool,
        on_page: &mut dyn FnMut(usize, &str, usize),
    ) -> Result<bool>;
    /// Everything in the source, once `turn` has said that no page is left.
    fn finish(self: Box<Self>) -> Result<Extracted>;
}

pub trait Importer: Send + Sync {
    /// Lowercase file extensions this importer reads.
    fn extensions(&self) -> &[&str];
    /// Increase when the output for the same bytes changes.
    fn version(&self) -> u32;
    /// `file_name` is used as the title when the text has none.
    fn extract(&self, bytes: &[u8], file_name: &str) -> Result<Extracted>;
    /// Like `extract`, but gives up with `IndexError::Stopped` soon after
    /// `stop` is set. Large formats override this to check it as they go.
    fn extract_stoppable(&self, bytes: &[u8], file_name: &str, _stop: &AtomicBool) -> Result<Extracted> {
        self.extract(bytes, file_name)
    }
    /// Like `extract_stoppable`, but leaves slow reading of pictured pages to
    /// the caller, to be done later.
    fn first_pass(&self, bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<Pass> {
        self.extract_stoppable(bytes, file_name, stop).map(Pass::Done)
    }
}

pub fn importer_for(extension: &str) -> Option<Box<dyn Importer>> {
    let ext = extension.to_lowercase();
    let mut all = vec![
        Box::new(PlainTextImporter) as Box<dyn Importer>,
        Box::new(MarkdownImporter),
        Box::new(crate::epub::EpubImporter),
    ];
    #[cfg(target_os = "macos")]
    all.push(Box::new(crate::pdf::PdfImporter));
    all.into_iter()
        .find(|i| i.extensions().contains(&ext.as_str()))
}

pub(crate) fn stem(file_name: &str) -> String {
    match file_name.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s.to_string(),
        _ => file_name.to_string(),
    }
}

pub struct PlainTextImporter;

impl Importer for PlainTextImporter {
    fn extensions(&self) -> &[&str] {
        &["txt", "text"]
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, bytes: &[u8], file_name: &str) -> Result<Extracted> {
        let text = String::from_utf8_lossy(bytes);
        let paragraphs =
            crate::split::paragraphs(&text).into_iter().map(|text| ExtractedParagraph { text, locator: String::new() }).collect();
        Ok(Extracted { title: stem(file_name), paragraphs })
    }
}

pub struct MarkdownImporter;

impl Importer for MarkdownImporter {
    fn extensions(&self) -> &[&str] {
        &["md", "markdown"]
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, bytes: &[u8], file_name: &str) -> Result<Extracted> {
        let text = String::from_utf8_lossy(bytes);
        let mut title = None;
        let mut lines = Vec::new();
        let mut in_code = false;
        for raw in text.replace("\r\n", "\n").lines() {
            let line = raw.trim();
            if line.starts_with("```") || line.starts_with("~~~") {
                in_code = !in_code;
                continue;
            }
            if in_code {
                continue;
            }
            let is_heading = line.starts_with('#');
            let cleaned = strip_line(line);
            if is_heading {
                if title.is_none() && !cleaned.is_empty() {
                    title = Some(cleaned.clone());
                }
                // A heading stands apart from the text around it.
                lines.push(String::new());
                lines.push(String::new());
                continue;
            }
            if is_rule(line) {
                lines.push(String::new());
                continue;
            }
            lines.push(cleaned);
        }
        let paragraphs = crate::split::paragraphs(&lines.join("\n"))
            .into_iter()
            .map(|text| ExtractedParagraph { text, locator: String::new() })
            .collect();
        Ok(Extracted { title: title.unwrap_or_else(|| stem(file_name)), paragraphs })
    }
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3 && line.chars().all(|c| matches!(c, '-' | '*' | '_' | '=' | ' ')) && line.chars().any(|c| c != ' ')
}

/// Removes Markdown symbols from one line, keeping the words.
fn strip_line(line: &str) -> String {
    let mut s = line.trim_start_matches('#').trim_start().to_string();
    while let Some(rest) = s.strip_prefix('>') {
        s = rest.trim_start().to_string();
    }
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = s.strip_prefix(bullet) {
            s = rest.to_string();
            break;
        }
    }
    // Numbered list marker: digits then ". " or ") ".
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && digits <= 3 {
        let rest = &s[digits..];
        if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
            s = rest.to_string();
        }
    }
    let s = strip_links(&s);
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        match c {
            '*' | '`' | '~' => {}
            // Underscores are emphasis only at word edges.
            '_' => {
                let prev = i.checked_sub(1).and_then(|p| chars.get(p)).is_some_and(|c| c.is_alphanumeric());
                let next = chars.get(i + 1).is_some_and(|c| c.is_alphanumeric());
                if prev && next {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

/// `[text](url)` and `![alt](url)` become the text, and `<https://...>` is dropped.
fn strip_links(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '!' && chars.get(i + 1) == Some(&'[') {
            i += 1;
            continue;
        }
        if c == '[' {
            if let Some(close) = chars[i..].iter().position(|&c| c == ']').map(|p| p + i) {
                if chars.get(close + 1) == Some(&'(') {
                    if let Some(end) = chars[close..].iter().position(|&c| c == ')').map(|p| p + close) {
                        out.extend(&chars[i + 1..close]);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_symbols_are_removed_and_the_first_heading_is_the_title() {
        let md = "# My Title\n\nSome **bold** and _italic_ text with a [link](http://x.y) and `code`.\n\n- item one\n- item two\n\n> quoted words\n\n```\nlet x = 1;\n```\n\nsnake_case stays.";
        let e = MarkdownImporter.extract(md.as_bytes(), "a.md").unwrap();
        assert_eq!(e.title, "My Title");
        let t: Vec<&str> = e.paragraphs.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(
            t,
            vec![
                "Some bold and italic text with a link and code.",
                "item one item two",
                "quoted words",
                "snake_case stays."
            ]
        );
    }

    #[test]
    fn plain_text_uses_the_file_name_as_title() {
        let e = PlainTextImporter.extract(b"One.\n\nTwo.", "notes.txt").unwrap();
        assert_eq!(e.title, "notes");
        assert_eq!(e.paragraphs.len(), 2);
    }
}
