//! A small forgiving reader for the XML and XHTML inside books. It never
//! fails: whatever is malformed is skipped or read as text. Book files are
//! untrusted, so nothing here follows links or entities to other files.

#[derive(Debug, PartialEq, Eq)]
pub enum Token {
    /// Lowercase local name (no namespace prefix) and decoded attributes.
    Start { name: String, attrs: Vec<(String, String)>, self_closing: bool },
    End { name: String },
    /// Text with entities decoded.
    Text(String),
}

impl Token {
    pub fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
        attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_ascii_lowercase()
}

/// Elements whose content is not markup.
const RAW: &[&str] = &["script", "style"];

pub fn tokenize(src: &str) -> Vec<Token> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut text_start = 0;
    macro_rules! flush {
        ($end:expr) => {
            if $end > text_start {
                out.push(Token::Text(decode_entities(&src[text_start..$end])));
            }
        };
    }
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &src[i..];
        if rest.starts_with("<!--") {
            flush!(i);
            i = rest.find("-->").map(|p| i + p + 3).unwrap_or(b.len());
            text_start = i;
        } else if rest.starts_with("<![CDATA[") {
            flush!(i);
            let end = rest.find("]]>").map(|p| i + p).unwrap_or(b.len());
            let body = &src[i + 9..end];
            if !body.is_empty() {
                out.push(Token::Text(body.to_string()));
            }
            i = (end + 3).min(b.len());
            text_start = i;
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            flush!(i);
            i = rest.find('>').map(|p| i + p + 1).unwrap_or(b.len());
            text_start = i;
        } else if rest.starts_with("</") {
            flush!(i);
            let end = rest.find('>').map(|p| i + p).unwrap_or(b.len());
            let name = local(src[i + 2..end].trim());
            if !name.is_empty() {
                out.push(Token::End { name });
            }
            i = (end + 1).min(b.len());
            text_start = i;
        } else if b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic()) {
            flush!(i);
            let (tok, next) = read_tag(src, i);
            let raw_name = match &tok {
                Token::Start { name, self_closing: false, .. } if RAW.contains(&name.as_str()) => Some(name.clone()),
                _ => None,
            };
            out.push(tok);
            i = next;
            if let Some(name) = raw_name {
                // Everything up to the closing tag is code, not text.
                let lower = src[i..].to_ascii_lowercase();
                let close = lower.find(&format!("</{name}")).map(|p| i + p).unwrap_or(b.len());
                i = close;
            }
            text_start = i;
        } else {
            // A stray "<" is just text.
            i += 1;
        }
    }
    flush!(b.len());
    out
}

/// Reads a start tag beginning at `<`. Returns the token and the index after it.
fn read_tag(src: &str, start: usize) -> (Token, usize) {
    let b = src.as_bytes();
    let mut i = start + 1;
    let name_start = i;
    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
        i += 1;
    }
    let name = local(&src[name_start..i]);
    let mut attrs = Vec::new();
    let mut self_closing = false;
    while i < b.len() {
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        match b.get(i) {
            None => break,
            Some(b'>') => {
                i += 1;
                break;
            }
            Some(b'/') => {
                self_closing = b.get(i + 1) == Some(&b'>');
                i += 1;
                continue;
            }
            _ => {}
        }
        let k0 = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let key = local(&src[k0..i]);
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let v0 = i + 1;
                    let v1 = src[v0..].find(q as char).map(|p| v0 + p).unwrap_or(b.len());
                    value = decode_entities(&src[v0..v1]);
                    i = (v1 + 1).min(b.len());
                }
                _ => {
                    let v0 = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    value = decode_entities(&src[v0..i]);
                }
            }
        }
        if !key.is_empty() && !attrs.iter().any(|(k, _)| *k == key) {
            attrs.push((key, value));
        }
    }
    (Token::Start { name, attrs, self_closing }, i.min(b.len()))
}

const NAMED: &[(&str, &str)] = &[
    ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", "\u{a0}"), ("shy", "\u{ad}"),
    ("mdash", "\u{2014}"), ("ndash", "\u{2013}"), ("hellip", "\u{2026}"), ("lsquo", "\u{2018}"), ("rsquo", "\u{2019}"),
    ("ldquo", "\u{201c}"), ("rdquo", "\u{201d}"), ("sbquo", "\u{201a}"), ("bdquo", "\u{201e}"), ("laquo", "\u{ab}"),
    ("raquo", "\u{bb}"), ("copy", "\u{a9}"), ("reg", "\u{ae}"), ("trade", "\u{2122}"), ("deg", "\u{b0}"),
    ("middot", "\u{b7}"), ("bull", "\u{2022}"), ("sect", "\u{a7}"), ("para", "\u{b6}"), ("times", "\u{d7}"),
    ("frac12", "\u{bd}"), ("frac14", "\u{bc}"), ("frac34", "\u{be}"), ("euro", "\u{20ac}"), ("pound", "\u{a3}"),
    ("cent", "\u{a2}"), ("yen", "\u{a5}"), ("ensp", "\u{2002}"), ("emsp", "\u{2003}"), ("thinsp", "\u{2009}"),
    ("zwj", "\u{200d}"), ("zwnj", "\u{200c}"), ("dagger", "\u{2020}"), ("Dagger", "\u{2021}"), ("prime", "\u{2032}"),
    ("Prime", "\u{2033}"), ("larr", "\u{2190}"), ("rarr", "\u{2192}"),
    ("Agrave", "À"), ("Aacute", "Á"), ("Acirc", "Â"), ("Atilde", "Ã"), ("Auml", "Ä"), ("Aring", "Å"), ("AElig", "Æ"),
    ("Ccedil", "Ç"), ("Egrave", "È"), ("Eacute", "É"), ("Ecirc", "Ê"), ("Euml", "Ë"), ("Igrave", "Ì"), ("Iacute", "Í"),
    ("Icirc", "Î"), ("Iuml", "Ï"), ("Ntilde", "Ñ"), ("Ograve", "Ò"), ("Oacute", "Ó"), ("Ocirc", "Ô"), ("Otilde", "Õ"),
    ("Ouml", "Ö"), ("Oslash", "Ø"), ("Ugrave", "Ù"), ("Uacute", "Ú"), ("Ucirc", "Û"), ("Uuml", "Ü"), ("szlig", "ß"),
    ("agrave", "à"), ("aacute", "á"), ("acirc", "â"), ("atilde", "ã"), ("auml", "ä"), ("aring", "å"), ("aelig", "æ"),
    ("ccedil", "ç"), ("egrave", "è"), ("eacute", "é"), ("ecirc", "ê"), ("euml", "ë"), ("igrave", "ì"), ("iacute", "í"),
    ("icirc", "î"), ("iuml", "ï"), ("ntilde", "ñ"), ("ograve", "ò"), ("oacute", "ó"), ("ocirc", "ô"), ("otilde", "õ"),
    ("ouml", "ö"), ("oslash", "ø"), ("ugrave", "ù"), ("uacute", "ú"), ("ucirc", "û"), ("uuml", "ü"), ("yuml", "ÿ"),
];

/// Decodes `&amp;`, `&#233;`, `&#xE9;` and common named entities. Anything
/// else, including a bare `&`, stays as it is.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let decoded = rest[1..].find(';').filter(|&e| e <= 10).and_then(|e| {
            let body = &rest[1..1 + e];
            let ch = if let Some(num) = body.strip_prefix('#') {
                let code = match num.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => num.parse::<u32>().ok(),
                };
                code.and_then(char::from_u32).map(String::from)
            } else {
                NAMED.iter().find(|(n, _)| *n == body).map(|(_, v)| v.to_string())
            };
            ch.map(|c| (c, e + 2))
        });
        match decoded {
            Some((c, used)) => {
                out.push_str(&c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_decode_and_unknown_ones_stay() {
        assert_eq!(decode_entities("a &amp; b &#233;&#xE9; &mdash; &nope; AT&T"), "a & b éé \u{2014} &nope; AT&T");
    }

    #[test]
    fn tags_with_loose_syntax_are_read() {
        let t = tokenize("<p class=a id='x&amp;y'>hi<br>there</p><script>if (a<b) {}</script><!-- c -->ok");
        assert_eq!(t[0], Token::Start { name: "p".into(), attrs: vec![("class".into(), "a".into()), ("id".into(), "x&y".into())], self_closing: false });
        assert!(t.contains(&Token::Text("hi".into())));
        assert!(!t.iter().any(|x| matches!(x, Token::Text(s) if s.contains("a<b"))));
        assert_eq!(t.last(), Some(&Token::Text("ok".into())));
    }
}
