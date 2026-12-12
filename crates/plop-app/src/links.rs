//! Picks web links out of dragged text.

/// Returns the link if `text` holds an http or https address. Browsers drag a
/// link as one line, or as a list with comment lines starting with #.
pub fn extract_url(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#'))?;
    if line.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let lower = line.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with('.') || host.starts_with(':') {
        return None;
    }
    Some(line.to_string())
}

/// The last part of a path, for showing a dropped file's name.
pub fn file_name(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn accepts_http_and_https() {
        assert_eq!(extract_url("https://example.com/a?b=1"), Some("https://example.com/a?b=1".into()));
        assert_eq!(extract_url("http://example.com"), Some("http://example.com".into()));
        assert_eq!(extract_url("HTTPS://Example.com"), Some("HTTPS://Example.com".into()));
    }

    #[test]
    fn rejects_other_schemes() {
        for text in ["javascript:alert(1)", "ftp://example.com", "file:///Users/a/b.pdf", "mailto:a@b.c", "data:text/html,x"] {
            assert_eq!(extract_url(text), None, "{text}");
        }
    }

    #[test]
    fn rejects_text_that_only_contains_a_link() {
        assert_eq!(extract_url("see https://example.com"), None);
        assert_eq!(extract_url("https://example.com is good"), None);
        assert_eq!(extract_url("just words"), None);
        assert_eq!(extract_url(""), None);
    }

    #[test]
    fn rejects_an_address_with_no_host() {
        assert_eq!(extract_url("https://"), None);
        assert_eq!(extract_url("http:///path"), None);
        assert_eq!(extract_url("https://?q=1"), None);
    }

    #[test]
    fn takes_the_first_link_from_a_list_and_skips_comments() {
        assert_eq!(
            extract_url("# a comment\nhttps://example.com/one\nhttps://example.com/two\n"),
            Some("https://example.com/one".into())
        );
    }

    #[test]
    fn trims_surrounding_space() {
        assert_eq!(extract_url("  https://example.com \n"), Some("https://example.com".into()));
    }

    #[test]
    fn file_names_come_from_the_last_path_part() {
        assert_eq!(file_name(Path::new("/a/b/report.pdf")), "report.pdf");
    }
}
