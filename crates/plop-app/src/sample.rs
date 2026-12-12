//! Sample content for the prototype. The words come from the files in sample/.

pub const DOCUMENT: &str = include_str!("../sample/document.txt");
const PASSAGES: &str = include_str!("../sample/passages.toml");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passage {
    pub title: String,
    pub text: String,
}

pub fn passages() -> Vec<Passage> {
    let table: toml::Table = PASSAGES.parse().expect("sample passages are valid toml");
    let list = table.get("passage").and_then(|v| v.as_array()).expect("passage list");
    list.iter()
        .map(|p| Passage {
            title: p["title"].as_str().expect("title").to_string(),
            text: p["text"].as_str().expect("text").to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::parse;

    #[test]
    fn there_are_eight_passages_for_eight_bubbles() {
        assert_eq!(passages().len(), 8);
    }

    #[test]
    fn the_document_has_enough_paragraphs_to_anchor_eight_bubbles() {
        assert!(parse(DOCUMENT).paragraphs().len() >= 8);
    }

    #[test]
    fn the_document_uses_each_tag_the_prototype_shows() {
        for tag in ["<H1>", "<Bold>", "<Italic>", "<Color value=", "&lt;", "&amp;"] {
            assert!(DOCUMENT.contains(tag), "{tag}");
        }
        let doc = parse(DOCUMENT);
        assert!(doc.vis.contains("< 10 percent"));
        assert!(!doc.vis.contains("&lt;") && !doc.vis.contains("<Bold>"));
    }
}
