//! A document's own dictionary: words the spell checker leaves alone in that
//! document. It is kept in a text file inside the document package, one word
//! per line, so it travels with the document. A document without the file has
//! an empty dictionary. Words match without regard to case.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::proofing::Mark;

/// Name of the dictionary file inside a document package.
pub const FILE: &str = "dictionary.txt";

pub fn dictionary_file(package: &Path) -> PathBuf {
    package.join(FILE)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dictionary {
    words: BTreeSet<String>,
}

/// The form a word is kept and compared in. None for text that is not one word.
fn key(word: &str) -> Option<String> {
    let word = word.trim();
    (!word.is_empty() && !word.chars().any(char::is_whitespace)).then(|| word.to_lowercase())
}

impl Dictionary {
    /// Adds a word. False when it was already there or is not a word.
    pub fn add(&mut self, word: &str) -> bool {
        key(word).is_some_and(|k| self.words.insert(k))
    }

    /// Removes a word. False when it was not there.
    pub fn remove(&mut self, word: &str) -> bool {
        key(word).is_some_and(|k| self.words.remove(&k))
    }

    pub fn contains(&self, word: &str) -> bool {
        key(word).is_some_and(|k| self.words.contains(&k))
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// The marks that are not spelling marks of a word in the dictionary.
    pub fn filter(&self, marks: Vec<Mark>, text: &str) -> Vec<Mark> {
        if self.words.is_empty() {
            return marks;
        }
        marks.into_iter().filter(|m| !self.hides(m, text)).collect()
    }

    /// Whether the dictionary silences this mark.
    pub fn hides(&self, mark: &Mark, text: &str) -> bool {
        mark.spelling && text.get(mark.range.clone()).is_some_and(|w| self.contains(w))
    }

    pub fn serialize(&self) -> String {
        self.words.iter().map(|w| format!("{w}\n")).collect()
    }

    pub fn parse(text: &str) -> Dictionary {
        Dictionary { words: text.lines().filter_map(key).collect() }
    }
}

/// Loads the dictionary of a package. A missing or unreadable file is an empty one.
pub fn load(package: &Path) -> Dictionary {
    fs::read_to_string(dictionary_file(package)).map(|t| Dictionary::parse(&t)).unwrap_or_default()
}

/// Writes the dictionary next to the document, replacing the file in one step.
pub fn save(package: &Path, dictionary: &Dictionary) -> io::Result<()> {
    let temp = package.join(format!("{FILE}.{}.new", std::process::id()));
    {
        use io::Write;
        let mut f = fs::File::create(&temp)?;
        f.write_all(dictionary.serialize().as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(temp, dictionary_file(package))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn mark(range: std::ops::Range<usize>, spelling: bool) -> Mark {
        Mark { range, spelling, help: Arc::default() }
    }

    #[test]
    fn adding_ignores_case_and_repeats() {
        let mut d = Dictionary::default();
        assert!(d.add("Plop"));
        assert!(!d.add("plop"), "the same word in another case");
        assert!(d.contains("PLOP"));
        assert!(!d.add("  "), "nothing to add");
        assert!(!d.add("two words"));
        assert!(d.remove("pLoP"));
        assert!(!d.remove("plop"));
        assert!(d.is_empty());
    }

    #[test]
    fn filtering_drops_only_spelling_marks_of_known_words() {
        let text = "teh Teh teh x";
        let mut d = Dictionary::default();
        let marks = vec![mark(0..3, true), mark(4..7, true), mark(8..11, false), mark(12..13, true)];
        assert_eq!(d.filter(marks.clone(), text), marks, "an empty dictionary hides nothing");
        d.add("teh");
        let kept = d.filter(marks, text);
        assert_eq!(kept, vec![mark(8..11, false), mark(12..13, true)]);
        assert_eq!(d.filter(vec![mark(0..99, true)], text).len(), 1, "a mark off the text stays");
    }

    #[test]
    fn the_words_survive_saving_and_loading() {
        let dir = std::env::temp_dir().join(format!("plop-dictionary-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).is_empty(), "an old document has no file");
        let mut d = Dictionary::default();
        d.add("Zorblax");
        d.add("plop");
        save(&dir, &d).unwrap();
        assert_eq!(load(&dir), d);
        assert!(load(&dir).contains("zorblax"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_file_keeps_its_good_lines() {
        let d = Dictionary::parse("one\n\n  two  \nthree four\n");
        assert!(d.contains("one") && d.contains("two") && !d.contains("four"));
    }
}
