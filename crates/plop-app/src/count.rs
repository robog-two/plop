//! Counts for the View menu's Count submenu: characters, words and pages of
//! the visible prose. Hidden tags, list markers and heading marks are not
//! part of the text, because `export::blocks` already turns them into styles.

use crate::export::{blocks, Block, PAGE_BODY_SIZE, PAGE_MARGIN};
use crate::export::pdf::Paper;
use crate::fonts::{heading_scale, LINE_HEIGHT};
use crate::lists;
use crate::strings::tf;

/// A guess at the average width of a character, as a multiple of the font
/// size. The real layout needs Core Text, which only exists on macOS.
const AVERAGE_CHARACTER_EM: f64 = 0.5;

/// The visible text of each paragraph, without line breaks.
fn paragraphs(raw: &str) -> Vec<String> {
    blocks(raw).iter().map(|b| b.runs.iter().map(|r| r.text.as_str()).collect::<String>()).collect()
}

/// Unicode scalar values of the visible text, not counting line breaks.
pub fn characters(raw: &str) -> usize {
    paragraphs(raw).iter().map(|p| p.chars().filter(|c| *c != '\n' && *c != '\r').count()).sum()
}

/// Runs of non-whitespace with at least one letter or digit. A lone dash or
/// a row of punctuation is not a word.
pub fn words(raw: &str) -> usize {
    paragraphs(raw).iter().map(|p| p.split_whitespace().filter(|w| w.chars().any(char::is_alphanumeric)).count()).sum()
}

/// An estimate of the pages the PDF export would make, at least 1. It uses
/// the export's paper, margins, text size and line height, and guesses how
/// text wraps from an average character width, so the real export can differ
/// by a page. Headings are not kept with the line after them here.
pub fn pages_estimate(raw: &str, paper: Paper) -> usize {
    estimate(&blocks(raw), paper)
}

fn gap_between(above: lists::ListKind, below: lists::ListKind) -> f64 {
    f64::from(lists::gap_after(above, Some(below), 12.0)) * PAGE_BODY_SIZE / 17.0
}

fn estimate(blocks: &[Block], paper: Paper) -> usize {
    let (width, height) = paper.size();
    let (width, height) = (width - PAGE_MARGIN * 2.0, height - PAGE_MARGIN * 2.0);
    let mut pages = 1;
    let mut y = 0.0;
    for (i, block) in blocks.iter().enumerate() {
        let size = PAGE_BODY_SIZE * f64::from(heading_scale(block.heading));
        let indent = f64::from(lists::indent(block.list, size as f32));
        let room = f64::from(lists::text_width(width as f32, indent as f32));
        let chars: usize = block.runs.iter().map(|r| r.text.chars().count()).sum();
        let lines = ((chars as f64 * size * AVERAGE_CHARACTER_EM / room).ceil() as usize).max(1);
        let line = size * f64::from(LINE_HEIGHT);
        if i > 0 && y > 0.0 {
            y += gap_between(blocks[i - 1].list, block.list);
        }
        for _ in 0..lines {
            if y > 0.0 && y + line > height {
                pages += 1;
                y = 0.0;
            }
            y += line;
        }
    }
    pages
}

/// Digits with a comma between each group of three.
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn message(one: &str, many: &str, n: usize) -> String {
    tf(if n == 1 { one } else { many }, &[("count", &grouped(n))])
}

pub fn characters_message(n: usize) -> String {
    message("count.characters_one", "count.characters_many", n)
}

pub fn words_message(n: usize) -> String {
    message("count.words_one", "count.words_many", n)
}

/// The pages are an estimate, so the wording says "about".
pub fn pages_message(n: usize) -> String {
    message("count.pages_one", "count.pages_many", n)
}

/// How long a count message stays up when nothing is typed.
pub const NOTICE_MS: f64 = 15_000.0;

/// A count message in the status line, and when it appeared. Only a status
/// that still reads the same text is this notice, so a save or export problem
/// that took its place is never dismissed by it.
#[derive(Clone, Debug, PartialEq)]
pub struct CountNotice {
    text: String,
    since: f64,
}

impl CountNotice {
    /// A count message shown at `now` (milliseconds). A newer one restarts the clock.
    pub fn new(text: &str, now: f64) -> Self {
        CountNotice { text: text.to_string(), since: now }
    }

    pub fn since(&self) -> f64 {
        self.since
    }

    /// Whether the status line should drop its message: the writer edited the
    /// text, or the notice is 15 seconds old. Any other status stays.
    pub fn should_clear(&self, status: Option<&str>, now: f64, edited: bool) -> bool {
        status == Some(self.text.as_str()) && (edited || now - self.since >= NOTICE_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_text_has_nothing_but_one_page() {
        assert_eq!((characters(""), words(""), pages_estimate("", Paper::A4)), (0, 0, 1));
    }

    #[test]
    fn one_word() {
        assert_eq!((characters("Hello"), words("Hello")), (5, 1));
    }

    #[test]
    fn punctuation_only_tokens_are_not_words() {
        assert_eq!(words("- -- ... ! hi"), 1);
        assert_eq!(words("well-known e.g. 3.5"), 3);
    }

    #[test]
    fn unicode_counts_scalars_and_words() {
        assert_eq!(characters("héllo"), 5);
        assert_eq!(words("héllo wörld 日本語"), 3);
    }

    #[test]
    fn emoji_is_one_character_and_not_a_word_alone() {
        assert_eq!(characters("a😀b"), 3);
        assert_eq!(words("😀 hi"), 1);
    }

    #[test]
    fn spaces_and_newlines_do_not_make_words_or_characters() {
        assert_eq!(words("  a   b \n\n c  "), 3);
        assert_eq!(characters("a\n\nb"), 2);
    }

    #[test]
    fn tags_and_list_marks_are_not_counted() {
        assert_eq!(words("<H1>Title here</H1>\n<Bold>two</Bold> words"), 4);
        assert_eq!(characters("<H1>Hi</H1>\n<Bold>ab</Bold>"), 4);
        assert_eq!(characters("&lt;x>"), 3);
    }

    #[test]
    fn grouping() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1204), "1,204");
        assert_eq!(grouped(1_000_000), "1,000,000");
    }

    #[test]
    fn singular_and_plural_wording() {
        assert_eq!(characters_message(1), "1 character");
        assert_eq!(characters_message(1204), "1,204 characters");
        assert_eq!(words_message(1), "1 word");
        assert_eq!(words_message(0), "0 words");
        assert_eq!(words_message(312), "312 words");
        assert_eq!(pages_message(1), "About 1 page");
        assert_eq!(pages_message(2), "About 2 pages");
    }

    #[test]
    fn page_count_changes_at_the_page_boundary() {
        let (_, height) = Paper::A4.size();
        let per_page = ((height - 144.0) / (PAGE_BODY_SIZE * f64::from(LINE_HEIGHT))).floor() as usize;
        let lines = |n: usize| vec!["x"; n].join("\n");
        // Gaps between paragraphs make a page hold fewer lines than this, so
        // use blank-free text in one paragraph instead.
        let one_paragraph = |n: usize| "word ".repeat(n * 20);
        assert_eq!(pages_estimate(&one_paragraph(1), Paper::A4), 1);
        assert!(pages_estimate(&one_paragraph(per_page * 2), Paper::A4) >= 2);
        assert!(pages_estimate(&lines(per_page * 3), Paper::A4) >= 3);
        assert_eq!(pages_estimate(&lines(3), Paper::Letter), 1);
    }

    #[test]
    fn count_notice_clears_on_typing_or_after_fifteen_seconds() {
        let n = CountNotice::new("12 words", 1000.0);
        assert!(!n.should_clear(Some("12 words"), 1000.0, false));
        assert!(!n.should_clear(Some("12 words"), 15_999.0, false));
        assert!(n.should_clear(Some("12 words"), 16_000.0, false));
        assert!(n.should_clear(Some("12 words"), 1001.0, true));
    }

    #[test]
    fn count_notice_never_clears_other_statuses() {
        let n = CountNotice::new("12 words", 0.0);
        assert!(!n.should_clear(Some("Save failed"), 99_000.0, true));
        assert!(!n.should_clear(None, 99_000.0, true));
    }

    #[test]
    fn newer_count_restarts_the_clock() {
        let old = CountNotice::new("12 words", 0.0);
        let new = CountNotice::new("13 words", 10_000.0);
        assert!(old.should_clear(Some("12 words"), 15_000.0, false));
        assert!(!new.should_clear(Some("13 words"), 15_000.0, false));
        assert!(new.should_clear(Some("13 words"), 25_000.0, false));
        assert!(!old.should_clear(Some("13 words"), 25_000.0, false));
    }
}
