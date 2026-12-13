//! Rebuilding paragraphs from the lines of a PDF's pages. Pure text work, so
//! it is the same on every platform and easy to test. PDFs carry lines, not
//! paragraphs, so this is a set of guesses: wrapped lines are joined, words
//! split at a line end are mended, page numbers and repeated headers and
//! footers are dropped, and a paragraph that runs over a page break is kept
//! whole when the next page starts in the middle of a sentence.

use crate::import::ExtractedParagraph;
use std::collections::{HashMap, HashSet};

/// Lines at the top and bottom of a page that may be headers or footers.
const EDGE: usize = 2;

fn normalize_line(l: &str) -> String {
    let mut s = String::with_capacity(l.len());
    for c in l.chars() {
        match c {
            '\u{fb00}' => s.push_str("ff"),
            '\u{fb01}' => s.push_str("fi"),
            '\u{fb02}' => s.push_str("fl"),
            '\u{fb03}' => s.push_str("ffi"),
            '\u{fb04}' => s.push_str("ffl"),
            '\u{a0}' | '\t' => s.push(' '),
            c if c.is_control() => {}
            c => s.push(c),
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The line with digits replaced, so "Chapter 3  12" and "Chapter 4  13" match.
fn key(l: &str) -> String {
    l.to_lowercase().chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect()
}

fn is_page_number(l: &str) -> bool {
    let core: String = l.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect();
    let core = core.trim().to_lowercase();
    if core.is_empty() {
        return false;
    }
    let digits_only = |s: &str| !s.is_empty() && s.len() <= 5 && s.chars().all(|c| c.is_ascii_digit());
    if digits_only(&core) {
        return true;
    }
    if let Some(rest) = core.strip_prefix("page ") {
        return digits_only(rest.trim());
    }
    let parts: Vec<&str> = core.split_whitespace().collect();
    if parts.len() == 3 && parts[1] == "of" && digits_only(parts[0]) && digits_only(parts[2]) {
        return true;
    }
    core.len() <= 6 && core.chars().all(|c| matches!(c, 'i' | 'v' | 'x' | 'l' | 'c')) && (l.trim().chars().all(|c| !c.is_uppercase()) || l.trim().chars().all(|c| !c.is_lowercase()))
}

fn ends_sentence(s: &str) -> bool {
    s.chars().last().is_some_and(|c| matches!(c, '.' | '?' | '!' | ':' | ';' | '"' | '\u{201d}' | '\u{2019}' | '\'' | ')' | ']' | '\u{2026}' | '\u{bb}'))
}

fn starts_lower(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_lowercase())
}

fn is_bullet(s: &str) -> bool {
    s.starts_with(['\u{2022}', '\u{25aa}', '\u{25e6}', '\u{25cf}', '\u{2023}'])
}

/// Length that most lines of a page reach (about the 80th percentile).
fn typical_width(lines: &[&str]) -> usize {
    let mut lens: Vec<usize> = lines.iter().map(|l| l.chars().count()).collect();
    if lens.is_empty() {
        return 0;
    }
    lens.sort_unstable();
    lens[(lens.len() * 4 / 5).min(lens.len() - 1)]
}

/// A page with fewer letters of its own than this is read from its picture.
/// Real text of any length has far more, and a page number, a stamp or a
/// document code has far less.
pub const MIN_PAGE_LETTERS: usize = 50;
/// A line on this many pages is something stamped on them, such as a download
/// notice, and says nothing about whether the page has text.
const STAMP_PAGES: usize = 3;

fn letters(s: &str) -> usize {
    s.chars().filter(|c| c.is_alphabetic()).count()
}

/// Text from a font that does not say which characters its shapes are.
fn is_garbled(page: &str) -> bool {
    let unknown = |c: char| matches!(c, '\u{fffd}' | '\u{e000}'..='\u{f8ff}') || (c.is_control() && !c.is_whitespace());
    let all = page.chars().filter(|c| !c.is_whitespace()).count();
    page.chars().filter(|&c| unknown(c)).count() * 4 > all
}

/// The pages, counted from 0, whose own text is missing or unusable, so they
/// should be read as pictures. Page numbers and lines stamped on several
/// pages do not count as text. A short page that is really text is picked
/// too, which costs a moment, and `prefer_recognised` then keeps its text.
pub fn pages_to_recognise(pages: &[String]) -> Vec<usize> {
    let lines: Vec<Vec<String>> =
        pages.iter().map(|p| p.replace('\r', "\n").split('\n').map(normalize_line).filter(|l| !l.is_empty()).collect()).collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for page in &lines {
        for k in page.iter().map(|l| key(l)).collect::<HashSet<_>>() {
            *seen.entry(k).or_default() += 1;
        }
    }
    let own = |l: &&String| !is_page_number(l) && seen[&key(l)] < STAMP_PAGES;
    (0..pages.len())
        .filter(|&i| is_garbled(&pages[i]) || lines[i].iter().filter(own).map(|l| letters(l)).sum::<usize>() < MIN_PAGE_LETTERS)
        .collect()
}

/// Whether what was read from a page's picture should stand in for the page's
/// own text: it has clearly more to say, or the page's own text is unusable.
pub fn prefer_recognised(own: &str, recognised: &str) -> bool {
    if is_garbled(own) {
        return true;
    }
    let (own, recognised) = (letters(own), letters(recognised));
    recognised > own + own / 5
}

/// `pages` holds the text of each page in order. Locators are page numbers
/// counted from 1. Lines are separated by newlines; a blank line is a break.
pub fn rebuild(pages: &[String]) -> Vec<ExtractedParagraph> {
    let pages: Vec<Vec<String>> = pages
        .iter()
        .map(|p| p.replace('\r', "\n").split('\n').map(normalize_line).collect())
        .collect();

    // Count how many pages each edge line appears on.
    let edge_idx = |lines: &[String]| -> Vec<usize> {
        let nonblank: Vec<usize> = (0..lines.len()).filter(|&i| !lines[i].is_empty()).collect();
        let n = nonblank.len();
        let mut v: Vec<usize> = nonblank.iter().take(EDGE).copied().collect();
        let tail: Vec<usize> = nonblank.iter().skip(n.saturating_sub(EDGE)).copied().filter(|i| !v.contains(i)).collect();
        v.extend(tail);
        v
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    for lines in &pages {
        let keys: HashSet<String> = edge_idx(lines).into_iter().map(|i| key(&lines[i])).collect();
        for k in keys {
            *seen.entry(k).or_default() += 1;
        }
    }
    let threshold = pages.len().min(3).max(2);

    let mut out: Vec<ExtractedParagraph> = Vec::new();
    let mut cur = String::new();
    let mut cur_page = 0usize;
    let flush = |cur: &mut String, page: usize, out: &mut Vec<ExtractedParagraph>| {
        let t = cur.trim();
        if !t.is_empty() {
            out.push(ExtractedParagraph { text: t.to_string(), locator: page.to_string() });
        }
        cur.clear();
    };

    for (pi, lines) in pages.iter().enumerate() {
        let drop: HashSet<usize> = edge_idx(lines)
            .into_iter()
            .filter(|&i| is_page_number(&lines[i]) || seen.get(&key(&lines[i])).copied().unwrap_or(0) >= threshold)
            .collect();
        let kept: Vec<&str> = lines.iter().enumerate().filter(|(i, l)| !drop.contains(i) || l.is_empty()).map(|(_, l)| l.as_str()).collect();
        let body: Vec<&str> = kept.iter().copied().filter(|l| !l.is_empty()).collect();
        let width = typical_width(&body);
        let mut prev_len = 0usize;
        let mut first_on_page = true;
        for line in kept {
            if line.is_empty() {
                flush(&mut cur, cur_page, &mut out);
                continue;
            }
            if cur.is_empty() {
                cur_page = pi + 1;
                cur.push_str(line);
            } else {
                let hyphenated = cur.ends_with('-') && cur.chars().rev().nth(1).is_some_and(|c| c.is_alphabetic());
                let soft = cur.ends_with('\u{ad}');
                let join = if first_on_page {
                    // Across a page break, only join when the sentence is clearly unfinished.
                    starts_lower(line) && (!ends_sentence(&cur) || hyphenated || soft)
                } else {
                    let short = prev_len * 10 < width * 8;
                    let very_short = prev_len * 2 < width;
                    !((short && ends_sentence(&cur)) || (very_short && !starts_lower(line)) || is_bullet(line))
                };
                if !join {
                    flush(&mut cur, cur_page, &mut out);
                    cur_page = pi + 1;
                    cur.push_str(line);
                } else if soft {
                    cur.pop();
                    cur.push_str(line);
                } else if hyphenated {
                    if starts_lower(line) {
                        cur.pop();
                    }
                    cur.push_str(line);
                } else {
                    cur.push(' ');
                    cur.push_str(line);
                }
            }
            prev_len = line.chars().count();
            first_on_page = false;
        }
    }
    flush(&mut cur, cur_page, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(n: usize, body: &[&str]) -> String {
        let mut v = vec!["The Running Title".to_string()];
        v.extend(body.iter().map(|s| s.to_string()));
        v.push(n.to_string());
        v.join("\n")
    }

    #[test]
    fn wrapped_lines_join_hyphens_mend_and_edges_go() {
        let pages = vec![
            page(1, &["The first paragraph wraps over three lines of the", "page and has an inter-", "esting split word ends.", "A short heading", "The second paragraph begins here and runs on and on and", "on until the page ends and it keeps going and going and"]),
            page(2, &["going into the next page, done.", "Third paragraph is a new one that fills the whole line up.", "Another line of the third paragraph fills the full line too."]),
            page(3, &["Last page text fills out the line so it is as wide as others."]),
        ];
        let p = rebuild(&pages);
        let t: Vec<&str> = p.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(t[0], "The first paragraph wraps over three lines of the page and has an interesting split word ends.");
        assert_eq!(t[1], "A short heading");
        assert!(t[2].starts_with("The second paragraph") && t[2].ends_with("and going and going into the next page, done."));
        assert!(t[3].starts_with("Third paragraph") && t[3].ends_with("too."));
        assert_eq!(p[2].locator, "1");
        assert_eq!(p[3].locator, "2");
        assert!(!t.iter().any(|s| s.contains("Running Title")));
        assert_eq!(p.last().unwrap().locator, "3");
    }

    fn owned(pages: &[&str]) -> Vec<String> {
        pages.iter().map(|p| p.to_string()).collect()
    }

    const PROSE: &str = "Moss grows on the north side of old stones in damp forests,\nwhere the shade keeps the rock wet for most of the year.";

    #[test]
    fn pages_with_only_stray_characters_are_picked() {
        let pages = owned(&["", PROSE, "12", "Page 3 of 9", "ACME-000417\n- 4 -", "  \n ", PROSE]);
        assert_eq!(pages_to_recognise(&pages), [0, 2, 3, 4, 5]);
    }

    #[test]
    fn a_stamp_on_every_page_is_not_text() {
        let stamp = |n: usize, body: &str| format!("{body}\nThis content was downloaded on day {n} from an archive under its terms of use\n{n}");
        let pages = vec![stamp(1, ""), stamp(2, PROSE), stamp(3, ""), stamp(4, "")];
        assert_eq!(pages_to_recognise(&pages), [0, 2, 3]);
    }

    #[test]
    fn unreadable_characters_are_not_text() {
        let garbled = "\u{e012}\u{e044}\u{fffd}\u{e101} \u{e012}\u{e044}\u{fffd}\u{e101} ".repeat(20);
        assert_eq!(pages_to_recognise(&[garbled.clone(), PROSE.to_string()]), [0]);
        assert!(prefer_recognised(&garbled, "Moss"));
    }

    #[test]
    fn recognised_text_replaces_only_when_it_says_more() {
        assert!(prefer_recognised("", PROSE));
        assert!(prefer_recognised("12", PROSE));
        assert!(!prefer_recognised("Part Two", "PART TWO"));
        assert!(!prefer_recognised("Part Two", ""));
        assert!(!prefer_recognised("", "12"));
    }

    #[test]
    fn page_numbers_are_recognized() {
        for s in ["12", "- 12 -", "Page 4", "4 of 10", "xiv", "XIV"] {
            assert!(is_page_number(s), "{s}");
        }
        for s in ["Mix", "Chapter 2", "2020 was a year"] {
            assert!(!is_page_number(s), "{s}");
        }
    }
}
