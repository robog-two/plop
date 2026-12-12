//! Pure splitting of text into paragraphs and sentences.

/// Paragraphs and sentences shorter than this are not useful as passages.
pub const MIN_PARAGRAPH_CHARS: usize = 40;
pub const MIN_SENTENCE_CHARS: usize = 30;
const MIN_WORDS: usize = 5;

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "sr", "jr", "st", "vs", "etc", "e.g", "i.e", "fig", "figs", "no", "vol", "al", "cf",
    "inc", "ltd", "co", "approx", "ca", "ed", "eds", "pp", "p", "ch", "sec", "eq", "dept", "univ", "mt", "jan", "feb",
    "mar", "apr", "jun", "jul", "aug", "sep", "sept", "oct", "nov", "dec",
];

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

/// Splits on blank lines and joins the wrapped lines inside each paragraph.
/// Keeps short ones, since the caller decides what is too short.
pub fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    fn flush(current: &mut Vec<&str>, out: &mut Vec<String>) {
        if !current.is_empty() {
            out.push(current.join(" "));
            current.clear();
        }
    }
    let text = text.replace("\r\n", "\n");
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            flush(&mut current, &mut out);
        } else {
            current.push(line);
        }
    }
    flush(&mut current, &mut out);
    out
}

pub fn is_useful_paragraph(p: &str) -> bool {
    p.chars().count() >= MIN_PARAGRAPH_CHARS && words(p) >= MIN_WORDS
}

pub fn is_useful_sentence(s: &str) -> bool {
    s.chars().count() >= MIN_SENTENCE_CHARS && words(s) >= MIN_WORDS
}

fn is_closer(c: char) -> bool {
    matches!(c, '"' | '\'' | '”' | '’' | ')' | ']' | '»')
}

/// Splits a paragraph into sentences. Handles abbreviations (Dr., e.g.),
/// initials (J. R. R. Tolkien), decimals (3.5), closing quotes and brackets,
/// and citation marks after the full stop ("...found.[12] Next").
pub fn sentences(paragraph: &str) -> Vec<String> {
    let chars: Vec<char> = paragraph.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if matches!(c, '.' | '?' | '!' | '…') {
            // Take any run of the same kind of mark, then closers and citations.
            let mut j = i + 1;
            while j < chars.len() && matches!(chars[j], '.' | '?' | '!' | '…') {
                j += 1;
            }
            loop {
                if j < chars.len() && is_closer(chars[j]) {
                    j += 1;
                } else if j < chars.len() && chars[j] == '[' {
                    let mut k = j + 1;
                    while k < chars.len() && (chars[k].is_ascii_digit() || matches!(chars[k], ',' | '-' | '–' | ' ')) {
                        k += 1;
                    }
                    if k < chars.len() && chars[k] == ']' && k > j + 1 {
                        j = k + 1;
                    } else {
                        break;
                    }
                } else {
                    break;
                }
            }
            let at_end = j >= chars.len();
            let followed_by_space = !at_end && chars[j].is_whitespace();
            if at_end || followed_by_space {
                let mut n = j;
                while n < chars.len() && chars[n].is_whitespace() {
                    n += 1;
                }
                let next = chars.get(n).copied();
                let next_ok = match next {
                    None => true,
                    Some(ch) => !ch.is_lowercase(),
                };
                let boundary = next_ok && !(c == '.' && j == i + 1 && is_abbreviation(&chars[start..i]));
                if boundary {
                    let s: String = chars[start..j].iter().collect();
                    out.push(s.trim().to_string());
                    start = n;
                    i = n;
                    continue;
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    if start < chars.len() {
        let s: String = chars[start..].iter().collect();
        let s = s.trim();
        if !s.is_empty() {
            out.push(s.to_string());
        }
    }
    out
}

/// Whether the text just before a full stop ends in an abbreviation or an initial.
fn is_abbreviation(before: &[char]) -> bool {
    let mut k = before.len();
    while k > 0 && !before[k - 1].is_whitespace() && !matches!(before[k - 1], '(' | '"' | '“' | '[') {
        k -= 1;
    }
    let word: String = before[k..].iter().collect();
    if word.is_empty() {
        return false;
    }
    let lower = word.to_lowercase();
    if ABBREVIATIONS.contains(&lower.as_str()) {
        return true;
    }
    // One capital letter, as in "J. K. Rowling", or a dotted form like "U.S" or "e.g".
    let mut it = word.chars();
    let first = it.next().unwrap();
    if it.next().is_none() && first.is_uppercase() {
        return true;
    }
    word.contains('.') && word.split('.').all(|part| part.chars().count() <= 1)
}

/// One passage the index will store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub sentences: Vec<String>,
}

/// The piece for one paragraph, or none when it is too short to be useful.
pub fn piece(paragraph: &str) -> Option<Piece> {
    if !is_useful_paragraph(paragraph) {
        return None;
    }
    let all: Vec<String> = sentences(paragraph).into_iter().filter(|s| is_useful_sentence(s)).collect();
    let sentences = if all.len() <= 1 { Vec::new() } else { all };
    Some(Piece { text: paragraph.to_string(), sentences })
}

/// Paragraphs worth keeping, each with its useful sentences. A paragraph with
/// a single useful sentence has no sentence entries, so its text is stored once.
pub fn pieces(text: &str) -> Vec<Piece> {
    paragraphs(text).iter().filter_map(|p| piece(p)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abbreviations_initials_decimals_quotes_and_citations_do_not_split() {
        let t = "Dr. Smith met J. R. R. Tolkien in Oxford. The dose was 3.5 mg, e.g. a small one. \
                 \"It works,\" she said. \"Really?\" He nodded.[12] Then they left (see Fig. 2). Done at last.";
        let s = sentences(t);
        assert_eq!(
            s,
            vec![
                "Dr. Smith met J. R. R. Tolkien in Oxford.",
                "The dose was 3.5 mg, e.g. a small one.",
                "\"It works,\" she said.",
                "\"Really?\"",
                "He nodded.[12]",
                "Then they left (see Fig. 2).",
                "Done at last."
            ]
        );
    }

    #[test]
    fn lines_are_joined_and_blank_lines_split_paragraphs() {
        let p = paragraphs("one two\nthree\n\n\nfour five\r\n\r\nsix");
        assert_eq!(p, vec!["one two three", "four five", "six"]);
    }

    #[test]
    fn short_fragments_are_skipped_and_one_sentence_paragraphs_have_no_sentences() {
        let text = "Too short.\n\nThis paragraph is a single and reasonably long sentence about coffee.\n\n\
                    The first sentence here is long enough to keep around. Short one. The second sentence is also long enough to keep.";
        let pieces = pieces(text);
        assert_eq!(pieces.len(), 2);
        assert!(pieces[0].sentences.is_empty());
        assert_eq!(pieces[1].sentences.len(), 2);
    }
}
