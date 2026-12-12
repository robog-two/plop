//! All displayed text lives in strings/en.toml. Code refers to keys only.

use std::collections::HashMap;
use std::sync::OnceLock;

const EN: &str = include_str!("../strings/en.toml");

fn table() -> &'static HashMap<String, String> {
    static TABLE: OnceLock<HashMap<String, String>> = OnceLock::new();
    TABLE.get_or_init(|| flatten(EN))
}

/// Turns the two level toml file into keys such as "toolbar.save".
pub fn flatten(source: &str) -> HashMap<String, String> {
    let parsed: toml::Table = source.parse().expect("strings file is valid toml");
    let mut out = HashMap::new();
    for (section, value) in parsed {
        let toml::Value::Table(entries) = value else {
            panic!("strings file: {section} must be a table");
        };
        for (key, value) in entries {
            let toml::Value::String(text) = value else {
                panic!("strings file: {section}.{key} must be a string");
            };
            out.insert(format!("{section}.{key}"), text);
        }
    }
    out
}

/// Looks up a whole sentence. A missing key shows the key itself, and the
/// tests in tests/strings.rs make sure that never ships.
pub fn t(key: &str) -> String {
    table().get(key).cloned().unwrap_or_else(|| key.to_string())
}

/// Looks up a sentence and fills its named blanks such as {name}.
pub fn tf(key: &str, blanks: &[(&str, &str)]) -> String {
    fill(&t(key), blanks)
}

pub fn fill(template: &str, blanks: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    for (name, value) in blanks {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_keys() {
        assert_eq!(t("toolbar.sources"), "Sources");
    }

    #[test]
    fn fills_named_blanks() {
        assert_eq!(tf("menu.quit", &[("name", "Plop")]), "Quit Plop");
    }

    #[test]
    fn missing_key_shows_the_key() {
        let key = String::from("nope.nothing");
        assert_eq!(t(&key), "nope.nothing");
    }
}
