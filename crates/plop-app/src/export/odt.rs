//! OpenDocument Text from a document, written as a zip package with small
//! hand-written XML. Headings use the Heading 1 to 3 styles, bold, italic and
//! color are character styles on spans, and each list is its own `text:list`
//! so that a numbered list starts again at 1.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{blocks, xml_escape as esc, Block, Run, PAGE_BODY_SIZE};
use crate::fonts::heading_scale;
use crate::lists::ListKind;

const MIME: &str = "application/vnd.oasis.opendocument.text";

const NS: &str = "xmlns:office=\"urn:oasis:names:tc:opendocument:xmlns:office:1.0\" \
xmlns:style=\"urn:oasis:names:tc:opendocument:xmlns:style:1.0\" \
xmlns:text=\"urn:oasis:names:tc:opendocument:xmlns:text:1.0\" \
xmlns:fo=\"urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0\" \
xmlns:meta=\"urn:oasis:names:tc:opendocument:xmlns:meta:1.0\"";

pub fn odt(raw: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut part = |name: &str, options: SimpleFileOptions, body: &str| {
        zip.start_file(name, options).expect("writing to memory");
        zip.write_all(body.as_bytes()).expect("writing to memory");
    };
    part("mimetype", stored, MIME);
    part("META-INF/manifest.xml", packed, &manifest());
    part("content.xml", packed, &content(raw));
    part("styles.xml", packed, &styles());
    part("meta.xml", packed, &meta());
    zip.finish().expect("writing to memory").into_inner()
}

fn manifest() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<manifest:manifest xmlns:manifest=\"urn:oasis:names:tc:opendocument:xmlns:manifest:1.0\" manifest:version=\"1.2\">\
<manifest:file-entry manifest:full-path=\"/\" manifest:version=\"1.2\" manifest:media-type=\"{MIME}\"/>\
<manifest:file-entry manifest:full-path=\"content.xml\" manifest:media-type=\"text/xml\"/>\
<manifest:file-entry manifest:full-path=\"styles.xml\" manifest:media-type=\"text/xml\"/>\
<manifest:file-entry manifest:full-path=\"meta.xml\" manifest:media-type=\"text/xml\"/>\
</manifest:manifest>"
    )
}

fn meta() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<office:document-meta {NS} office:version=\"1.2\"><office:meta>\
<meta:generator>Plop</meta:generator></office:meta></office:document-meta>"
    )
}

fn styles() -> String {
    let heading = |level: u8| {
        let size = PAGE_BODY_SIZE * f64::from(heading_scale(level));
        format!(
            "<style:style style:name=\"Heading_20_{level}\" style:display-name=\"Heading {level}\" \
style:family=\"paragraph\" style:parent-style-name=\"Standard\" style:next-style-name=\"Standard\" \
style:default-outline-level=\"{level}\"><style:text-properties fo:font-size=\"{size:.1}pt\" \
fo:font-weight=\"bold\"/></style:style>"
        )
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<office:document-styles {NS} office:version=\"1.2\"><office:styles>\
<style:default-style style:family=\"paragraph\"><style:text-properties fo:font-size=\"{PAGE_BODY_SIZE}pt\"/>\
</style:default-style>\
<style:style style:name=\"Standard\" style:family=\"paragraph\" style:class=\"text\"/>\
{}{}{}</office:styles>\
<office:automatic-styles><style:page-layout style:name=\"Layout\">\
<style:page-layout-properties fo:margin-top=\"1in\" fo:margin-bottom=\"1in\" fo:margin-left=\"1in\" \
fo:margin-right=\"1in\"/></style:page-layout></office:automatic-styles>\
<office:master-styles><style:master-page style:name=\"Standard\" style:page-layout-name=\"Layout\"/>\
</office:master-styles></office:document-styles>",
        heading(1),
        heading(2),
        heading(3)
    )
}

/// The character styles used by the spans of a document, by the order they
/// were first needed.
#[derive(Default)]
struct Spans(Vec<(bool, bool, Option<String>)>);

impl Spans {
    fn name(&mut self, run: &Run) -> Option<String> {
        if !run.bold && !run.italic && run.color.is_none() {
            return None;
        }
        let key = (run.bold, run.italic, run.color.map(|c| format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)));
        let at = self.0.iter().position(|k| *k == key).unwrap_or_else(|| {
            self.0.push(key);
            self.0.len() - 1
        });
        Some(format!("T{}", at + 1))
    }

    fn xml(&self) -> String {
        let mut out = String::new();
        for (i, (bold, italic, color)) in self.0.iter().enumerate() {
            out.push_str(&format!("<style:style style:name=\"T{}\" style:family=\"text\"><style:text-properties", i + 1));
            if *bold {
                out.push_str(" fo:font-weight=\"bold\"");
            }
            if *italic {
                out.push_str(" fo:font-style=\"italic\"");
            }
            if let Some(color) = color {
                out.push_str(&format!(" fo:color=\"{color}\""));
            }
            out.push_str("/></style:style>");
        }
        out
    }
}

/// The text of one paragraph. A space is written as itself only between two
/// other characters, because readers collapse the rest.
fn paragraph_text(block: &Block, spans: &mut Spans) -> String {
    let chars: Vec<(char, usize)> =
        block.runs.iter().enumerate().flat_map(|(i, r)| r.text.chars().map(move |c| (c, i))).collect();
    let mut out = String::new();
    let mut open: Option<usize> = None;
    let mut buffer = String::new();
    let mut pending = 0;
    let flush = |out: &mut String, buffer: &mut String, pending: &mut usize| {
        out.push_str(&esc(buffer));
        buffer.clear();
        match *pending {
            0 => {}
            1 => out.push_str("<text:s/>"),
            n => out.push_str(&format!("<text:s text:c=\"{n}\"/>")),
        }
        *pending = 0;
    };
    for (at, &(c, run)) in chars.iter().enumerate() {
        if open != Some(run) {
            flush(&mut out, &mut buffer, &mut pending);
            if open.is_some_and(|o| spans.name(&block.runs[o]).is_some()) {
                out.push_str("</text:span>");
            }
            if let Some(name) = spans.name(&block.runs[run]) {
                out.push_str(&format!("<text:span text:style-name=\"{name}\">"));
            }
            open = Some(run);
        }
        let before = at.checked_sub(1).map(|i| chars[i].0);
        let after = chars.get(at + 1).map(|x| x.0);
        match c {
            ' ' => {
                let alone = before.is_some_and(|b| !matches!(b, ' ' | '\t' | '\n')) && after.is_some();
                if alone && pending == 0 {
                    buffer.push(' ');
                } else {
                    flush(&mut out, &mut buffer, &mut 0);
                    pending += 1;
                }
            }
            '\t' | '\n' => {
                flush(&mut out, &mut buffer, &mut pending);
                out.push_str(if c == '\t' { "<text:tab/>" } else { "<text:line-break/>" });
            }
            c => {
                if pending > 0 {
                    flush(&mut out, &mut buffer, &mut pending);
                }
                buffer.push(c);
            }
        }
    }
    flush(&mut out, &mut buffer, &mut pending);
    if open.is_some_and(|o| spans.name(&block.runs[o]).is_some()) {
        out.push_str("</text:span>");
    }
    out
}

fn element(block: &Block, spans: &mut Spans) -> String {
    let text = paragraph_text(block, spans);
    if block.heading > 0 {
        let level = block.heading.min(3);
        format!("<text:h text:style-name=\"Heading_20_{level}\" text:outline-level=\"{level}\">{text}</text:h>")
    } else if text.is_empty() {
        "<text:p text:style-name=\"Standard\"/>".to_string()
    } else {
        format!("<text:p text:style-name=\"Standard\">{text}</text:p>")
    }
}

fn content(raw: &str) -> String {
    let mut spans = Spans::default();
    let mut body = String::new();
    // The list being written, if any.
    let mut list = ListKind::None;
    for block in blocks(raw) {
        // A new list starts at a different kind, or where numbering returns to 1.
        let continues = block.list == list && !(block.list == ListKind::Number && block.number == 1);
        if !continues && list != ListKind::None {
            body.push_str("</text:list>");
            list = ListKind::None;
        }
        if block.list != ListKind::None {
            if list == ListKind::None {
                let style = if block.list == ListKind::Bullet { "Bullets" } else { "Numbers" };
                body.push_str(&format!("<text:list text:style-name=\"{style}\">"));
                list = block.list;
            }
            body.push_str(&format!("<text:list-item>{}</text:list-item>", element(&block, &mut spans)));
        } else {
            body.push_str(&element(&block, &mut spans));
        }
    }
    if list != ListKind::None {
        body.push_str("</text:list>");
    }
    let levels = |kind: &str| {
        (1..=1)
            .map(|level| {
                let indent = "0.25in";
                let properties = format!(
                    "<style:list-level-properties text:list-level-position-and-space-mode=\"label-alignment\">\
<style:list-level-label-alignment text:label-followed-by=\"listtab\" text:list-tab-stop-position=\"{indent}\" \
fo:text-indent=\"-{indent}\" fo:margin-left=\"{indent}\"/></style:list-level-properties>"
                );
                if kind == "bullet" {
                    format!(
                        "<text:list-level-style-bullet text:level=\"{level}\" text:bullet-char=\"\u{2022}\">{properties}\
</text:list-level-style-bullet>"
                    )
                } else {
                    format!(
                        "<text:list-level-style-number text:level=\"{level}\" style:num-suffix=\".\" style:num-format=\"1\">\
{properties}</text:list-level-style-number>"
                    )
                }
            })
            .collect::<String>()
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<office:document-content {NS} office:version=\"1.2\"><office:automatic-styles>{}\
<text:list-style style:name=\"Bullets\">{}</text:list-style>\
<text:list-style style:name=\"Numbers\">{}</text:list-style>\
</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document-content>",
        spans.xml(),
        levels("bullet"),
        levels("number")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn part(bytes: &[u8], name: &str) -> String {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        zip.by_name(name).unwrap().read_to_string(&mut text).unwrap();
        text
    }

    fn well_formed(xml: &str) {
        let mut reader = quick_xml::Reader::from_str(xml);
        loop {
            match reader.read_event().unwrap() {
                quick_xml::events::Event::Eof => break,
                _ => {}
            }
        }
    }

    fn body(raw: &str) -> String {
        part(&odt(raw), "content.xml")
    }

    #[test]
    fn the_package_has_its_parts_with_the_type_first_and_stored() {
        let bytes = odt("x");
        let mut zip = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
        let names: Vec<_> = zip.file_names().map(|n| n.unwrap().to_string()).collect();
        assert_eq!(names, ["mimetype", "META-INF/manifest.xml", "content.xml", "styles.xml", "meta.xml"]);
        let first = zip.by_index(0).unwrap();
        assert_eq!(first.compression(), CompressionMethod::Stored);
        drop(first);
        assert_eq!(part(&bytes, "mimetype"), MIME);
        for name in &names[1..] {
            well_formed(&part(&bytes, name));
        }
    }

    #[test]
    fn special_characters_are_escaped() {
        let xml = body("a &amp; b &lt;c> \"d\" 'e'");
        well_formed(&xml);
        assert!(xml.contains("a &amp; b &lt;c&gt; &quot;d&quot; &apos;e&apos;"), "{xml}");
    }

    #[test]
    fn styles_headings_and_color_are_written() {
        let xml = body("<H2>T</H2>\n<Bold>b</Bold><Italic>i</Italic><Color value=\"#ff0000\">r</Color>");
        well_formed(&xml);
        assert!(xml.contains("<text:h text:style-name=\"Heading_20_2\" text:outline-level=\"2\">T</text:h>"));
        assert!(xml.contains("style:name=\"T1\" style:family=\"text\"><style:text-properties fo:font-weight=\"bold\"/>"));
        assert!(xml.contains("fo:font-style=\"italic\"/>"));
        assert!(xml.contains("fo:color=\"#ff0000\"/>"));
        assert!(xml.contains("<text:span text:style-name=\"T1\">b</text:span>"));
        assert!(part(&odt("x"), "styles.xml").contains("fo:font-size=\"16.2pt\""));
    }

    #[test]
    fn spaces_tabs_and_empty_lines_are_kept() {
        let xml = body(" a  b \t c\n\nd");
        well_formed(&xml);
        assert!(xml.contains("<text:s/>a <text:s/>b <text:tab/><text:s/>c</text:p>"), "{xml}");
        assert!(xml.contains("<text:p text:style-name=\"Standard\"/>"));
        assert!(xml.contains(">d</text:p>"));
        let trailing = body("a ");
        assert!(trailing.contains("a<text:s/></text:p>"), "{trailing}");
    }

    #[test]
    fn numbered_lists_restart_and_bullets_are_separate() {
        let xml = body("<Number>a</Number>\n<Number>b</Number>\n<Bullet>c</Bullet>\n<Number>d</Number>\nx");
        well_formed(&xml);
        assert_eq!(xml.matches("<text:list text:style-name=\"Numbers\">").count(), 2);
        assert_eq!(xml.matches("<text:list text:style-name=\"Bullets\">").count(), 1);
        assert_eq!(xml.matches("<text:list-item>").count(), 4);
        assert_eq!(xml.matches("</text:list>").count(), 3);
    }
}
