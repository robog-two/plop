//! Checks on strings/en.toml and on how the code uses it.

use plop_app::strings::flatten;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Keys from the plan's first draft that later milestones will use.
/// A key on this list that the code starts using fails the test, so the
/// list shrinks as the app grows.
const NOT_YET_USED: &[&str] = &[
    "menu.restore",
    "menu.dictionary",
    "bubble.open",
    "source.download_failed",
];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn rust_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root().join("src"), &mut out);
    out
}

/// Keys written as plain string literals, as the menu data does.
fn literal_keys() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let known = english();
    for file in rust_files() {
        if file.ends_with("strings.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for key in known.keys() {
            if text.contains(&format!("\"{key}\"")) {
                keys.insert(key.clone());
            }
        }
    }
    keys
}

/// Finds every key passed to t("...") or tf("...") in the source.
fn called_keys() -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for file in rust_files() {
        if file.ends_with("strings.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for opener in ["t(\"", "tf(\""] {
            let mut rest = text.as_str();
            while let Some(at) = rest.find(opener) {
                let before = rest[..at].chars().last();
                let after = &rest[at + opener.len()..];
                if !before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    if let Some(end) = after.find('"') {
                        keys.insert(after[..end].to_string());
                    }
                }
                rest = after;
            }
        }
    }
    keys
}

/// Keys the bundle script reads, such as `string_for app name`.
fn script_keys() -> BTreeSet<String> {
    let text = fs::read_to_string(root().join("../../scripts/build-bundle.sh")).unwrap();
    let mut keys = BTreeSet::new();
    for line in text.lines() {
        let mut words = line.split(|c: char| c.is_whitespace() || c == '$' || c == '(' || c == ')');
        while let Some(word) = words.next() {
            if word == "string_for" {
                if let (Some(a), Some(b)) = (words.next(), words.next()) {
                    keys.insert(format!("{a}.{b}"));
                }
            }
        }
    }
    keys
}

fn used_keys() -> BTreeSet<String> {
    let mut keys = called_keys();
    keys.extend(literal_keys());
    keys.extend(script_keys());
    keys
}

fn english() -> std::collections::HashMap<String, String> {
    flatten(&fs::read_to_string(root().join("strings/en.toml")).unwrap())
}

#[test]
fn every_key_used_in_code_exists() {
    let strings = english();
    for key in called_keys() {
        assert!(strings.contains_key(&key), "code uses missing key {key}");
    }
}

#[test]
fn every_menu_label_exists() {
    let strings = english();
    for state in [true, false] {
        let menus = plop_app::menu::menus(plop_app::menu::State::with_document(state));
        for key in plop_app::menu::label_keys(&menus) {
            assert!(strings.contains_key(key), "menu uses missing key {key}");
        }
    }
}

#[test]
fn every_key_is_used_or_listed_as_not_yet_used() {
    let used = used_keys();
    for key in english().keys() {
        let listed = NOT_YET_USED.contains(&key.as_str());
        assert!(
            used.contains(key) || listed,
            "key {key} is not used anywhere"
        );
        assert!(
            !(used.contains(key) && listed),
            "key {key} is used, remove it from NOT_YET_USED"
        );
    }
}

#[test]
fn not_yet_used_list_names_real_keys() {
    let strings = english();
    for key in NOT_YET_USED {
        assert!(strings.contains_key(*key), "{key} is not in en.toml");
    }
}

/// Dashes, bullets, middle dots, pipes, slashes, arrows and symbols or emoji
/// must not appear as separators or decoration in any language file.
fn banned(c: char) -> bool {
    matches!(c,
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '|' | '/' | '\\' | '\u{00B7}' | '\u{2022}'
        | '\u{2023}' | '\u{25E6}' | '\u{2043}' | '\u{2219}' | '\u{22C5}' | '\u{30FB}'
        | '\u{2190}'..='\u{21FF}' | '\u{27F0}'..='\u{27FF}' | '\u{2900}'..='\u{297F}'
        | '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}'
        | '\u{FE0F}' | '\u{200D}')
}

/// The text without its web addresses, whose slashes are not decoration.
fn without_web_addresses(value: &str) -> String {
    value.split_whitespace().filter(|word| !word.starts_with("https://")).collect::<Vec<_>>().join(" ")
}

#[test]
fn only_web_addresses_may_hold_slashes() {
    assert_eq!(without_web_addresses("See https://example.org/a/ now"), "See now");
    assert_eq!(without_web_addresses("this/that"), "this/that");
}

#[test]
fn banned_separators_are_detected() {
    for c in ['\u{2014}', '\u{2013}', '\u{2022}', '\u{00B7}', '|', '/', '\u{2192}', '\u{1F600}'] {
        assert!(banned(c), "{c:?} should be banned");
    }
    for c in ['a', ' ', '\'', ',', '.', '{', '}', '-'] {
        assert!(!banned(c), "{c:?} should be allowed");
    }
}

#[test]
fn no_language_file_uses_separator_characters() {
    for entry in fs::read_dir(root().join("strings")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "toml") {
            let strings = flatten(&fs::read_to_string(&path).unwrap());
            for (key, value) in strings {
                if let Some(c) = without_web_addresses(&value).chars().find(|c| banned(*c)) {
                    panic!("{} {key} contains {c:?}", path.display());
                }
            }
        }
    }
}

#[test]
fn strings_are_plain_text() {
    for (key, value) in english() {
        assert!(!value.trim().is_empty(), "{key} is empty");
        assert_eq!(value, value.trim(), "{key} has stray spacing");
        // The new version notice is worded as a happy announcement, on purpose.
        assert!(key == "update.message" || !value.contains('!'), "{key} has an exclamation mark");
        assert!(!value.contains("  "), "{key} has double spaces");
    }
}

/// UI code must not put words in the window itself. This looks for the usual
/// ways of showing a literal in the GPUI files.
#[test]
fn ui_code_has_no_hardcoded_words() {
    let patterns = [".child(\"", "SharedString::from(\"", ".into_any_element()", "name: \""];
    for file in rust_files() {
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        if matches!(name.as_str(), "strings.rs" | "tags.rs" | "lib.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap();
        for (number, line) in text.lines().enumerate() {
            for pattern in &patterns[..2] {
                if line.contains(pattern) {
                    panic!("{name} line {}: literal in UI code: {line}", number + 1);
                }
            }
            if line.contains(patterns[3]) && !line.contains("t(\"") {
                panic!("{name} line {}: literal menu name: {line}", number + 1);
            }
        }
    }
}
