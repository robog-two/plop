//! EPUB books: the zip is read in memory (nothing is written to disk), the
//! spine gives the reading order, and each XHTML file becomes paragraphs.

use crate::import::{Extracted, ExtractedParagraph, Importer};
use crate::markup::{tokenize, Token};
use crate::{IndexError, Result};
use percent_encoding::percent_decode_str;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::atomic::{AtomicBool, Ordering};

/// Most bytes read from one archive entry.
const MAX_ENTRY: u64 = 64 * 1024 * 1024;
/// Most bytes read from the whole archive, however it is packed.
const MAX_TOTAL: u64 = 256 * 1024 * 1024;

/// Algorithms that only scramble embedded fonts. The text stays readable.
const FONT_OBFUSCATION: &[&str] = &["http://www.idpf.org/2008/embedding", "http://ns.adobe.com/pdf/enc#RC"];

pub struct EpubImporter;

impl Importer for EpubImporter {
    fn extensions(&self) -> &[&str] {
        &["epub"]
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, bytes: &[u8], file_name: &str) -> Result<Extracted> {
        self.extract_stoppable(bytes, file_name, &AtomicBool::new(false))
    }
    fn extract_stoppable(&self, bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<Extracted> {
        extract_epub(bytes, file_name, stop)
    }
}

struct Archive<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    budget: u64,
}

impl Archive<'_> {
    /// Reads one entry into memory, within the size limits. None when it is
    /// missing or unreadable.
    fn read(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let Ok(entry) = self.zip.by_name(name) else { return Ok(None) };
        if entry.size() > MAX_ENTRY.min(self.budget) {
            return Err(IndexError::Malformed("an entry is too large".into()));
        }
        let mut buf = Vec::new();
        let limit = MAX_ENTRY.min(self.budget);
        if entry.take(limit + 1).read_to_end(&mut buf).is_err() {
            return Ok(None);
        }
        if buf.len() as u64 > limit {
            return Err(IndexError::Malformed("an entry is too large".into()));
        }
        self.budget -= buf.len() as u64;
        Ok(Some(buf))
    }

    fn read_text(&mut self, name: &str) -> Result<Option<String>> {
        Ok(self.read(name)?.map(|b| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string()))
    }
}

/// `href` as a path inside the archive: percent-decoded, the fragment and
/// query dropped, resolved against the folder of `base` (a path in the archive).
fn resolve(base: &str, href: &str) -> String {
    let href = href.split(['#', '?']).next().unwrap_or("");
    let href = percent_decode_str(href).decode_utf8_lossy().replace('\\', "/");
    let mut parts: Vec<&str> = if href.starts_with('/') { Vec::new() } else { base.split('/').collect() };
    if !href.starts_with('/') {
        parts.pop();
    }
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

struct Item {
    href: String,
    media: String,
    nav: bool,
}

struct Package {
    title: Option<String>,
    items: HashMap<String, Item>,
    spine: Vec<String>,
    ncx_id: Option<String>,
}

fn parse_opf(xml: &str, opf_path: &str) -> Package {
    let mut p = Package { title: None, items: HashMap::new(), spine: Vec::new(), ncx_id: None };
    let toks = tokenize(xml);
    let mut want_title = false;
    for t in &toks {
        match t {
            Token::Start { name, attrs, .. } => match name.as_str() {
                "title" if p.title.is_none() => want_title = true,
                "item" => {
                    if let (Some(id), Some(href)) = (Token::attr(attrs, "id"), Token::attr(attrs, "href")) {
                        let nav = Token::attr(attrs, "properties").is_some_and(|v| v.split_whitespace().any(|w| w == "nav"));
                        let media = Token::attr(attrs, "media-type").unwrap_or("").to_ascii_lowercase();
                        p.items.insert(id.to_string(), Item { href: resolve(opf_path, href), media, nav });
                    }
                }
                "spine" => p.ncx_id = Token::attr(attrs, "toc").map(String::from),
                "itemref" => {
                    if let Some(id) = Token::attr(attrs, "idref") {
                        p.spine.push(id.to_string());
                    }
                }
                _ => {}
            },
            Token::Text(s) if want_title => {
                let s = clean(s);
                if !s.is_empty() {
                    p.title = Some(s);
                }
                want_title = false;
            }
            Token::End { .. } => want_title = false,
            _ => {}
        }
    }
    p
}

/// Maps archive paths to the first chapter title the contents list gives them.
fn parse_toc(xml: &str, toc_path: &str, is_ncx: bool) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let toks = tokenize(xml);
    if is_ncx {
        // navPoint: navLabel > text, then content src.
        let mut label = String::new();
        let mut in_text = false;
        for t in &toks {
            match t {
                Token::Start { name, .. } if name == "navpoint" => label.clear(),
                Token::Start { name, .. } if name == "text" => in_text = true,
                Token::End { name } if name == "text" => in_text = false,
                Token::Text(s) if in_text && label.is_empty() => label = clean(s),
                Token::Start { name, attrs, .. } if name == "content" => {
                    if let Some(src) = Token::attr(attrs, "src") {
                        if !label.is_empty() {
                            map.entry(resolve(toc_path, src)).or_insert_with(|| label.clone());
                        }
                    }
                    label.clear();
                }
                _ => {}
            }
        }
    } else {
        let mut href: Option<String> = None;
        let mut text = String::new();
        for t in &toks {
            match t {
                Token::Start { name, attrs, .. } if name == "a" => {
                    href = Token::attr(attrs, "href").map(|h| resolve(toc_path, h));
                    text.clear();
                }
                Token::Text(s) if href.is_some() => text.push_str(s),
                Token::End { name } if name == "a" => {
                    if let Some(h) = href.take() {
                        let label = clean(&text);
                        if !label.is_empty() {
                            map.entry(h).or_insert(label);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    map
}

fn extract_epub(bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<Extracted> {
    let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| IndexError::Malformed(e.to_string()))?;
    let mut ar = Archive { zip, budget: MAX_TOTAL };

    if let Some(enc) = ar.read_text("META-INF/encryption.xml")? {
        if has_protected_entry(&enc) {
            return Err(IndexError::Protected);
        }
    }
    let container = ar.read_text("META-INF/container.xml")?.ok_or_else(|| IndexError::Malformed("no container".into()))?;
    let opf_path = tokenize(&container)
        .into_iter()
        .find_map(|t| match t {
            Token::Start { name, attrs, .. } if name == "rootfile" => Token::attr(&attrs, "full-path").map(|p| resolve("", p)),
            _ => None,
        })
        .ok_or_else(|| IndexError::Malformed("no package file".into()))?;
    let opf = ar.read_text(&opf_path)?.ok_or_else(|| IndexError::Malformed("no package file".into()))?;
    let pkg = parse_opf(&opf, &opf_path);

    // Chapter titles: the nav document first, then the ncx.
    let mut titles = HashMap::new();
    if let Some(nav) = pkg.items.values().find(|i| i.nav) {
        if let Some(x) = ar.read_text(&nav.href)? {
            titles = parse_toc(&x, &nav.href, false);
        }
    }
    if titles.is_empty() {
        let ncx = pkg.ncx_id.as_ref().and_then(|id| pkg.items.get(id)).or_else(|| pkg.items.values().find(|i| i.media == "application/x-dtbncx+xml"));
        if let Some(n) = ncx {
            if let Some(x) = ar.read_text(&n.href)? {
                titles = parse_toc(&x, &n.href, true);
            }
        }
    }

    let mut paragraphs = Vec::new();
    for id in &pkg.spine {
        if stop.load(Ordering::Relaxed) {
            return Err(IndexError::Stopped);
        }
        let Some(item) = pkg.items.get(id) else { continue };
        if item.nav || !(item.media.contains("html") || (item.media.contains("xml") && !item.media.contains("ncx"))) {
            continue;
        }
        let Some(doc) = ar.read_text(&item.href)? else { continue };
        let (paras, heading) = html_paragraphs(&doc);
        let locator = titles.get(&item.href).cloned().or(heading).unwrap_or_default();
        paragraphs.extend(paras.into_iter().map(|text| ExtractedParagraph { text, locator: locator.clone() }));
    }
    let title = pkg.title.unwrap_or_else(|| crate::import::stem(file_name));
    Ok(Extracted { title, paragraphs })
}

/// True when some entry is encrypted with something other than font obfuscation.
fn has_protected_entry(xml: &str) -> bool {
    tokenize(xml).iter().any(|t| match t {
        Token::Start { name, attrs, .. } if name == "encryptionmethod" => {
            Token::attr(attrs, "algorithm").is_none_or(|a| !FONT_OBFUSCATION.contains(&a))
        }
        _ => false,
    })
}

fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

const SKIP: &[&str] = &["script", "style", "head", "nav", "svg", "title", "noscript", "object", "audio", "video", "canvas", "select", "button", "textarea", "iframe"];
const BLOCK: &[&str] = &[
    "p", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "ul", "ol", "dl", "dt", "dd", "blockquote", "tr", "table", "section",
    "article", "aside", "header", "footer", "figure", "figcaption", "pre", "hr", "body", "main", "address", "caption", "center",
];

/// Paragraphs of one XHTML document, and its first heading.
pub fn html_paragraphs(doc: &str) -> (Vec<String>, Option<String>) {
    let mut paras = Vec::new();
    let mut cur = String::new();
    let mut first_heading: Option<String> = None;
    let mut heading_buf: Option<String> = None;
    let mut skip: Option<String> = None;
    let mut skip_depth = 0usize;

    fn end_paragraph(cur: &mut String, paras: &mut Vec<String>) {
        let t = clean(&cur.replace('\u{a0}', " "));
        if !t.is_empty() {
            paras.push(t);
        }
        cur.clear();
    }

    for t in tokenize(doc) {
        match t {
            Token::Start { name, self_closing, .. } => {
                if let Some(s) = &skip {
                    if name == *s && !self_closing {
                        skip_depth += 1;
                    } else if name == "body" && s == "head" {
                        skip = None;
                    }
                    if skip.is_some() {
                        continue;
                    }
                }
                if SKIP.contains(&name.as_str()) {
                    if !self_closing {
                        skip = Some(name);
                        skip_depth = 1;
                    }
                    continue;
                }
                if name == "br" {
                    cur.push(' ');
                } else if BLOCK.contains(&name.as_str()) {
                    end_paragraph(&mut cur, &mut paras);
                    if name.len() == 2 && name.starts_with('h') && first_heading.is_none() {
                        heading_buf = Some(String::new());
                    }
                }
            }
            Token::End { name } => {
                if let Some(s) = &skip {
                    if name == *s {
                        skip_depth -= 1;
                        if skip_depth == 0 {
                            skip = None;
                        }
                    }
                    continue;
                }
                if BLOCK.contains(&name.as_str()) {
                    if let Some(h) = heading_buf.take() {
                        let h = clean(&h.replace('\u{a0}', " "));
                        if !h.is_empty() {
                            first_heading = Some(h);
                        }
                    }
                    end_paragraph(&mut cur, &mut paras);
                } else if matches!(name.as_str(), "td" | "th") {
                    cur.push(' ');
                }
            }
            Token::Text(s) => {
                if skip.is_some() {
                    continue;
                }
                let s: String = s.chars().filter(|&c| c != '\u{ad}' && c != '\u{200b}').collect();
                cur.push_str(&s);
                if let Some(h) = heading_buf.as_mut() {
                    h.push_str(&s);
                }
            }
        }
    }
    end_paragraph(&mut cur, &mut paras);
    (paras, first_heading)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn xhtml_becomes_clean_paragraphs() {
        let doc = "<?xml version='1.0'?><html><head><title>T</title><style>p{}</style></head><body>\
<h1>Chapter &amp; One</h1><p>He said <em>hello</em>,<br/>then <b>left\n  quietly</b>&nbsp;into the co&shy;ld.</p>\
<script>var x = 1;</script><img src='a.png'><p>Second &#8212; paragraph &unknown; <i>unclosed</p><nav><p>skip me</p></nav><p>Third</body></html>";
        let (p, h) = html_paragraphs(doc);
        assert_eq!(h.as_deref(), Some("Chapter & One"));
        assert_eq!(p, vec!["Chapter & One", "He said hello, then left quietly into the cold.", "Second \u{2014} paragraph &unknown; unclosed", "Third"]);
    }

    #[test]
    fn hrefs_are_decoded_and_resolved() {
        assert_eq!(resolve("OEBPS/content.opf", "text/ch%201.xhtml#a"), "OEBPS/text/ch 1.xhtml");
        assert_eq!(resolve("OEBPS/text/nav.xhtml", "../ch.xhtml"), "OEBPS/ch.xhtml");
    }

    fn build(files: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        for (n, c) in files {
            w.start_file(*n, o).unwrap();
            w.write_all(c.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    fn sample(extra: &[(&str, &str)]) -> Vec<u8> {
        let mut files = vec![
            ("mimetype", "application/epub+zip"),
            ("META-INF/container.xml", "<container><rootfiles><rootfile full-path=\"OEBPS/content.opf\"/></rootfiles></container>"),
            ("OEBPS/content.opf", "<package><metadata><dc:title>Sample Book</dc:title></metadata><manifest>\
<item id=\"c2\" href=\"b%20two.xhtml\" media-type=\"application/xhtml+xml\"/><item id=\"c1\" href=\"one.xhtml\" media-type=\"application/xhtml+xml\"/>\
<item id=\"n\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/></manifest><spine toc=\"n\"><itemref idref=\"c1\"/><itemref idref=\"c2\"/></spine></package>"),
            ("OEBPS/toc.ncx", "<ncx><navMap><navPoint><navLabel><text>The Beginning</text></navLabel><content src=\"one.xhtml\"/></navPoint></navMap></ncx>"),
            ("OEBPS/one.xhtml", "<html><body><p>First chapter has a long enough paragraph of words to keep.</p></body></html>"),
            ("OEBPS/b two.xhtml", "<html><body><h2>Second Heading</h2><p>Second chapter also has a long enough paragraph of words.</p></body></html>"),
        ];
        files.extend_from_slice(extra);
        build(&files)
    }

    #[test]
    fn spine_order_titles_and_locators() {
        let e = EpubImporter.extract(&sample(&[]), "x.epub").unwrap();
        assert_eq!(e.title, "Sample Book");
        let got: Vec<(&str, &str)> = e.paragraphs.iter().map(|p| (p.locator.as_str(), &p.text[..5])).collect();
        assert_eq!(got, vec![("The Beginning", "First"), ("Second Heading", "Secon"), ("Second Heading", "Secon")]);
    }

    #[test]
    fn encrypted_content_is_refused_but_font_obfuscation_is_fine() {
        let drm = "<encryption><EncryptedData><EncryptionMethod Algorithm=\"http://www.w3.org/2001/04/xmlenc#aes128-cbc\"/></EncryptedData></encryption>";
        let fonts = "<encryption><EncryptedData><EncryptionMethod Algorithm=\"http://www.idpf.org/2008/embedding\"/></EncryptedData></encryption>";
        assert!(matches!(EpubImporter.extract(&sample(&[("META-INF/encryption.xml", drm)]), "x.epub"), Err(IndexError::Protected)));
        assert!(EpubImporter.extract(&sample(&[("META-INF/encryption.xml", fonts)]), "x.epub").is_ok());
    }

    #[test]
    fn junk_and_a_stop_request_are_handled() {
        assert!(matches!(EpubImporter.extract(b"not a zip", "x.epub"), Err(IndexError::Malformed(_))));
        let stop = AtomicBool::new(true);
        assert!(matches!(EpubImporter.extract_stoppable(&sample(&[]), "x.epub", &stop), Err(IndexError::Stopped)));
    }
}
