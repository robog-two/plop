//! Spelling and grammar checking of one paragraph of plain English, offline.
//! The engine is Harper (rules, a dictionary and a small part-of-speech
//! tagger). Nothing here knows about windows, so it can run on any thread.

use std::ops::Range;

use harper_core::linting::{LintGroup, LintKind, Linter};
use harper_core::parsers::PlainEnglish;
use harper_core::spell::FstDictionary;
use harper_core::{Dialect, Document};

/// One problem found in a paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// Where it is, as byte offsets into the paragraph text.
    pub range: Range<usize>,
    /// A misspelled word. Everything else (grammar, style, punctuation)
    /// is not.
    pub spelling: bool,
}

/// A checker keeps Harper's rules loaded, which takes a moment to build, so
/// make one per worker thread and reuse it.
pub struct Checker {
    group: LintGroup,
}

impl Default for Checker {
    fn default() -> Self {
        Self::new()
    }
}

impl Checker {
    pub fn new() -> Self {
        Checker { group: LintGroup::new_curated(FstDictionary::curated(), Dialect::American) }
    }

    /// The problems in one paragraph, in order of position, never overlapping.
    pub fn check(&mut self, paragraph: &str) -> Vec<Finding> {
        if paragraph.trim().is_empty() {
            return Vec::new();
        }
        let document = Document::new_curated(paragraph, &PlainEnglish);
        let mut lints = self.group.lint(&document);
        // A "sentence is long" note would underline a whole sentence, and
        // win over the misspelled word inside it.
        lints.retain(|lint| lint.lint_kind != LintKind::Readability);
        harper_core::remove_overlaps(&mut lints);
        let chars = char_starts(paragraph);
        let mut out: Vec<Finding> = lints
            .iter()
            .filter_map(|lint| {
                let (start, end) = (lint.span.start, lint.span.end);
                let range = *chars.get(start)?..*chars.get(end)?;
                (range.start < range.end).then_some(Finding { range, spelling: lint.lint_kind == LintKind::Spelling })
            })
            .collect();
        out.sort_by_key(|f| (f.range.start, f.range.end));
        out
    }
}

/// The byte offset of every character, and of the end, so a span counted in
/// characters turns into one counted in bytes.
fn char_starts(text: &str) -> Vec<usize> {
    let mut starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    starts.push(text.len());
    starts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_misspelling_is_spelling_and_a_wrong_article_is_not() {
        let mut checker = Checker::new();
        let text = "Ths is an test.";
        let found = checker.check(text);
        let word = found.iter().find(|f| &text[f.range.clone()] == "Ths").expect("spelling error");
        assert!(word.spelling);
        let article = found.iter().find(|f| text[f.range.clone()].starts_with("an")).expect("article error");
        assert!(!article.spelling);
    }

    #[test]
    fn offsets_are_bytes_even_after_multibyte_text() {
        let mut checker = Checker::new();
        let text = "Café déjà vu, and a speling mistake.";
        let found = checker.check(text);
        let word = found.iter().find(|f| &text[f.range.clone()] == "speling").expect("spelling error");
        assert!(word.spelling);
    }

    #[test]
    fn a_misspelling_inside_a_very_long_sentence_is_still_found() {
        let mut checker = Checker::new();
        let text = format!("This sentance {}and it goes on.", "is long and winding and ".repeat(40));
        let found = checker.check(&text);
        assert!(found.iter().any(|f| f.spelling && &text[f.range.clone()] == "sentance"));
        assert!(found.iter().all(|f| f.range.len() < 100), "no lint marks the whole sentence");
    }

    #[test]
    fn clean_and_empty_text_has_no_findings() {
        let mut checker = Checker::new();
        assert!(checker.check("").is_empty());
        assert!(checker.check("   ").is_empty());
        assert!(checker.check("This is a clean sentence.").is_empty());
    }
}
