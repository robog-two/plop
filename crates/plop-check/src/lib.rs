//! Spelling and grammar checking of one paragraph of plain English, offline.
//! The engine is Harper (rules, a dictionary and a small part-of-speech
//! tagger). Nothing here knows about windows, so it can run on any thread.

use std::ops::Range;
use std::sync::Arc;

use harper_core::linting::{LintGroup, LintKind, Linter, Suggestion};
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
    /// What to tell the user. Shared, so marks made from a cached finding are cheap.
    pub help: Arc<Help>,
}

/// The most replacements kept for a misspelled word, and for anything else.
pub const MAX_SPELLING_FIXES: usize = 5;
pub const MAX_OTHER_FIXES: usize = 3;

/// How to explain a problem and fix it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Help {
    /// Harper's own wording for a grammar or style problem. Empty for a
    /// misspelling, which the app words itself.
    pub message: String,
    /// Texts that can replace the whole marked range, best first. An empty
    /// text means the range is deleted.
    pub fixes: Vec<String>,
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
                if range.start >= range.end {
                    return None;
                }
                let spelling = lint.lint_kind == LintKind::Spelling;
                let help = help_for(spelling, &lint.message, &lint.suggestions, &paragraph[range.clone()]);
                Some(Finding { range, spelling, help: Arc::new(help) })
            })
            .collect();
        out.sort_by_key(|f| (f.range.start, f.range.end));
        out
    }
}

/// The help for one lint. `marked` is the text under the squiggle, which an
/// insert-after suggestion keeps.
fn help_for(spelling: bool, message: &str, suggestions: &[Suggestion], marked: &str) -> Help {
    let limit = if spelling { MAX_SPELLING_FIXES } else { MAX_OTHER_FIXES };
    let mut fixes: Vec<String> = Vec::new();
    for s in suggestions {
        let text = match s {
            Suggestion::ReplaceWith(chars) => chars.iter().collect(),
            Suggestion::InsertAfter(chars) => format!("{marked}{}", chars.iter().collect::<String>()),
            Suggestion::Remove => String::new(),
        };
        if text != marked && !fixes.contains(&text) {
            fixes.push(text);
        }
        if fixes.len() == limit {
            break;
        }
    }
    Help { message: if spelling { String::new() } else { message.trim().to_string() }, fixes }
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
    fn a_misspelling_carries_up_to_five_nearby_words_and_a_grammar_problem_its_message() {
        let mut checker = Checker::new();
        let text = "Ths is an test.";
        let found = checker.check(text);
        let word = found.iter().find(|f| &text[f.range.clone()] == "Ths").unwrap();
        assert!(!word.help.fixes.is_empty() && word.help.fixes.len() <= MAX_SPELLING_FIXES);
        assert!(word.help.fixes.contains(&"This".to_string()), "{:?}", word.help.fixes);
        assert!(word.help.message.is_empty());
        let article = found.iter().find(|f| text[f.range.clone()].starts_with("an")).unwrap();
        assert!(!article.help.message.is_empty());
        assert!(article.help.fixes.len() <= MAX_OTHER_FIXES);
    }

    #[test]
    fn suggestions_become_whole_replacement_texts() {
        let fix = |s: Suggestion| help_for(false, " Note. ", &[s], "an").fixes;
        assert_eq!(fix(Suggestion::ReplaceWith("a".chars().collect())), vec!["a"]);
        assert_eq!(fix(Suggestion::InsertAfter(" x".chars().collect())), vec!["an x"]);
        assert_eq!(fix(Suggestion::Remove), vec![""]);
        assert_eq!(help_for(false, " Note. ", &[], "an").message, "Note.");
        let many: Vec<_> = (0..9).map(|i| Suggestion::ReplaceWith(format!("w{i}").chars().collect())).collect();
        assert_eq!(help_for(true, "m", &many, "x").fixes.len(), 5);
        assert_eq!(help_for(false, "m", &many, "x").fixes.len(), 3);
    }

    #[test]
    fn clean_and_empty_text_has_no_findings() {
        let mut checker = Checker::new();
        assert!(checker.check("").is_empty());
        assert!(checker.check("   ").is_empty());
        assert!(checker.check("This is a clean sentence.").is_empty());
    }
}
