//! Word documents from a document, written as a zip package with small
//! hand-written XML. Headings use the Heading 1 to 3 styles, and each numbered
//! list gets its own numbering instance so that it starts again at 1.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::pdf::Paper;
use super::{
    blocks, gap_between, list_indent, marker_gap, xml_escape as esc, Block, FALLBACK_FAMILY, FONT_FAMILY,
    PAGE_BODY_SIZE, PAGE_MARGIN, TEXT_COLOR_HEX,
};
use crate::fonts::{heading_scale, LINE_HEIGHT};
use crate::lists::ListKind;

const W: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"";
const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
/// The numbering instance of bulleted lists. Numbered lists use 2 and up.
const BULLETS: usize = 1;

pub fn docx(raw: &str) -> Result<Vec<u8>, String> {
    docx_on(raw, Paper::current())
}

/// A Word document on this paper.
pub fn docx_on(raw: &str, paper: Paper) -> Result<Vec<u8>, String> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let (document, lists) = document(raw, paper);
    let parts = [
        ("[Content_Types].xml", content_types()),
        ("_rels/.rels", rels("officeDocument", "word/document.xml")),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", document_rels()),
        ("word/styles.xml", styles()),
        ("word/numbering.xml", numbering(lists)),
        ("word/fontTable.xml", font_table()),
    ];
    for (name, body) in parts {
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
    }
    zip.finish().map(|c| c.into_inner()).map_err(|e| e.to_string())
}

fn content_types() -> String {
    let word = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    format!(
        "{DECLARATION}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"{word}.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"{word}.styles+xml\"/>\
<Override PartName=\"/word/numbering.xml\" ContentType=\"{word}.numbering+xml\"/>\
<Override PartName=\"/word/fontTable.xml\" ContentType=\"{word}.fontTable+xml\"/></Types>"
    )
}

fn rels(kind: &str, target: &str) -> String {
    format!(
        "{DECLARATION}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}\" \
Target=\"{target}\"/></Relationships>"
    )
}

fn document_rels() -> String {
    let base = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    format!(
        "{DECLARATION}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{base}/styles\" Target=\"styles.xml\"/>\
<Relationship Id=\"rId2\" Type=\"{base}/numbering\" Target=\"numbering.xml\"/>\
<Relationship Id=\"rId3\" Type=\"{base}/fontTable\" Target=\"fontTable.xml\"/></Relationships>"
    )
}

/// Lengths in Word are in twentieths of a point.
fn twips(points: f64) -> u32 {
    (points * 20.0).round() as u32
}

/// Sizes in Word are in half points.
fn half_points(level: u8) -> u32 {
    (f64::from(PAGE_BODY_SIZE) * f64::from(heading_scale(level)) * 2.0).round() as u32
}

fn styles() -> String {
    let heading = |level: u8| {
        format!(
            "<w:style w:type=\"paragraph\" w:styleId=\"Heading{level}\"><w:name w:val=\"heading {level}\"/>\
<w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr><w:keepNext/>\
<w:outlineLvl w:val=\"{}\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"{}\"/><w:szCs w:val=\"{}\"/></w:rPr></w:style>",
            level - 1,
            half_points(level),
            half_points(level)
        )
    };
    let body = half_points(0);
    let font = format!(
        "<w:rFonts w:ascii=\"{FONT_FAMILY}\" w:hAnsi=\"{FONT_FAMILY}\" w:eastAsia=\"{FONT_FAMILY}\" w:cs=\"{FONT_FAMILY}\"/>"
    );
    // Line spacing is in 240ths of a line, and the space after is the editor's gap.
    let line = (f64::from(LINE_HEIGHT) * 240.0).round() as u32;
    let after = twips(gap_between(ListKind::None, ListKind::None));
    format!(
        "{DECLARATION}<w:styles {W}><w:docDefaults><w:rPrDefault><w:rPr>{font}<w:color w:val=\"{TEXT_COLOR_HEX}\"/>\
<w:sz w:val=\"{body}\"/><w:szCs w:val=\"{body}\"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr>\
<w:spacing w:after=\"{after}\" w:line=\"{line}\" w:lineRule=\"auto\"/></w:pPr>\
</w:pPrDefault></w:docDefaults>\
<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>\
{}{}{}</w:styles>",
        heading(1),
        heading(2),
        heading(3)
    )
}

/// The font table, which gives the fallback for readers without the family.
fn font_table() -> String {
    format!(
        "{DECLARATION}<w:fonts {W}><w:font w:name=\"{FONT_FAMILY}\"><w:altName w:val=\"{FALLBACK_FAMILY}\"/>\
<w:family w:val=\"swiss\"/></w:font></w:fonts>"
    )
}

/// Definitions of the two kinds of list, and one instance of the numbered
/// kind for each of the `numbered` lists of the document.
fn numbering(numbered: usize) -> String {
    let level = |format: &str, text: &str| {
        format!(
            "<w:lvl w:ilvl=\"0\"><w:start w:val=\"1\"/><w:numFmt w:val=\"{format}\"/><w:lvlText w:val=\"{text}\"/>\
<w:lvlJc w:val=\"right\"/><w:pPr><w:ind w:left=\"{}\" w:hanging=\"{}\"/></w:pPr></w:lvl>",
            twips(list_indent()),
            twips(marker_gap())
        )
    };
    let mut out = format!(
        "{DECLARATION}<w:numbering {W}><w:abstractNum w:abstractNumId=\"0\">{}</w:abstractNum>\
<w:abstractNum w:abstractNumId=\"1\">{}</w:abstractNum><w:num w:numId=\"{BULLETS}\"><w:abstractNumId w:val=\"0\"/></w:num>",
        level("bullet", "\u{2022}"),
        level("decimal", "%1.")
    );
    for n in 0..numbered {
        out.push_str(&format!(
            "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"1\"/><w:lvlOverride w:ilvl=\"0\">\
<w:startOverride w:val=\"1\"/></w:lvlOverride></w:num>",
            BULLETS + 1 + n
        ));
    }
    out.push_str("</w:numbering>");
    out
}

fn runs(block: &Block) -> String {
    let mut out = String::new();
    for run in &block.runs {
        let mut properties = String::new();
        if run.bold {
            properties.push_str("<w:b/>");
        }
        if run.italic {
            properties.push_str("<w:i/>");
        }
        if let Some(c) = run.color {
            properties.push_str(&format!("<w:color w:val=\"{:02X}{:02X}{:02X}\"/>", c.0, c.1, c.2));
        }
        let properties = if properties.is_empty() { String::new() } else { format!("<w:rPr>{properties}</w:rPr>") };
        let mut inner = String::new();
        let mut text = String::new();
        let flush = |inner: &mut String, text: &mut String| {
            if !text.is_empty() {
                inner.push_str(&format!("<w:t xml:space=\"preserve\">{}</w:t>", esc(text)));
                text.clear();
            }
        };
        for c in run.text.chars() {
            match c {
                '\t' => {
                    flush(&mut inner, &mut text);
                    inner.push_str("<w:tab/>");
                }
                '\n' => {
                    flush(&mut inner, &mut text);
                    inner.push_str("<w:br/>");
                }
                c => text.push(c),
            }
        }
        flush(&mut inner, &mut text);
        out.push_str(&format!("<w:r>{properties}{inner}</w:r>"));
    }
    out
}

/// The body of the document, and how many numbered lists it holds.
fn document(raw: &str, paper: Paper) -> (String, usize) {
    let mut body = String::new();
    let mut numbered = 0;
    let all = blocks(raw);
    for (i, block) in all.iter().enumerate() {
        // A numbered list starts where numbering returns to 1.
        if block.list == ListKind::Number && block.number == 1 {
            numbered += 1;
        }
        let mut properties = String::new();
        if block.heading > 0 {
            properties.push_str(&format!("<w:pStyle w:val=\"Heading{}\"/>", block.heading.min(3)));
        }
        match block.list {
            ListKind::None => {}
            ListKind::Bullet => properties.push_str(&format!("<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{BULLETS}\"/></w:numPr>")),
            ListKind::Number => properties.push_str(&format!(
                "<w:numPr><w:ilvl w:val=\"0\"/><w:numId w:val=\"{}\"/></w:numPr>",
                BULLETS + numbered.max(1)
            )),
        }
        // Items of one kind of list sit closer than other paragraphs.
        if let Some(next) = all.get(i + 1).filter(|n| block.list != ListKind::None && n.list == block.list) {
            properties.push_str(&format!("<w:spacing w:after=\"{}\"/>", twips(gap_between(block.list, next.list))));
        }
        let properties = if properties.is_empty() { String::new() } else { format!("<w:pPr>{properties}</w:pPr>") };
        body.push_str(&format!("<w:p>{properties}{}</w:p>", runs(block)));
    }
    let margin = twips(PAGE_MARGIN);
    let (width, height) = paper.size();
    let document = format!(
        "{DECLARATION}<w:document {W}><w:body>{body}<w:sectPr><w:pgSz w:w=\"{}\" w:h=\"{}\"/><w:pgMar w:top=\"{margin}\" w:right=\"{margin}\" \
w:bottom=\"{margin}\" w:left=\"{margin}\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr>\
</w:body></w:document>",
        twips(width),
        twips(height)
    );
    (document, numbered)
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
        while !matches!(reader.read_event().unwrap(), quick_xml::events::Event::Eof) {}
    }

    fn body(raw: &str) -> String {
        part(&docx(raw).unwrap(), "word/document.xml")
    }

    #[test]
    fn the_package_has_its_parts_and_all_are_well_formed() {
        let bytes = docx("x").unwrap();
        let zip = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
        let names: Vec<_> = zip.file_names().map(|n| n.unwrap().to_string()).collect();
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/numbering.xml",
        ] {
            assert!(names.iter().any(|n| n == name), "{name}");
            well_formed(&part(&bytes, name));
        }
    }

    #[test]
    fn special_characters_are_escaped() {
        let xml = body("a &amp; b &lt;c> \"d\"");
        well_formed(&xml);
        assert!(xml.contains("a &amp; b &lt;c&gt; &quot;d&quot;"), "{xml}");
    }

    #[test]
    fn styles_headings_and_color_are_written() {
        let xml = body("<H1>T</H1>\n<Bold>b</Bold><Italic>i</Italic><Color value=\"#ff0080\">r</Color>");
        well_formed(&xml);
        assert!(xml.contains("<w:pStyle w:val=\"Heading1\"/>"));
        assert!(xml.contains("<w:r><w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">b</w:t></w:r>"));
        assert!(xml.contains("<w:r><w:rPr><w:i/></w:rPr><w:t xml:space=\"preserve\">i</w:t></w:r>"));
        assert!(xml.contains("<w:color w:val=\"FF0080\"/>"));
        let styles = part(&docx("x").unwrap(), "word/styles.xml");
        assert!(styles.contains("<w:sz w:val=\"24\"/>"));
        assert!(styles.contains("w:styleId=\"Heading1\"") && styles.contains("<w:sz w:val=\"41\"/>"));
    }

    #[test]
    fn the_look_of_the_pdf_is_written() {
        let bytes = docx_on("a\n<Bullet>b</Bullet>\n<Bullet>c</Bullet>\nd", Paper::Letter).unwrap();
        let styles = part(&bytes, "word/styles.xml");
        well_formed(&styles);
        assert!(styles.contains("<w:rFonts w:ascii=\"Avenir\" w:hAnsi=\"Avenir\""), "{styles}");
        assert!(styles.contains("<w:color w:val=\"1D1D1F\"/>"));
        assert!(styles.contains("<w:spacing w:after=\"169\" w:line=\"348\" w:lineRule=\"auto\"/>"), "{styles}");
        let fonts = part(&bytes, "word/fontTable.xml");
        well_formed(&fonts);
        assert!(fonts.contains("w:name=\"Avenir\"") && fonts.contains("w:altName"));
        let xml = part(&bytes, "word/document.xml");
        well_formed(&xml);
        assert!(xml.contains("<w:pgSz w:w=\"12240\" w:h=\"15840\"/>"), "{xml}");
        assert!(xml.contains("w:top=\"1440\" w:right=\"1440\""));
        // Only the first of two items is close to the next.
        assert_eq!(xml.matches("<w:spacing w:after=\"56\"/>").count(), 1, "{xml}");
        let a4 = part(&docx_on("x", Paper::A4).unwrap(), "word/document.xml");
        assert!(a4.contains("<w:pgSz w:w=\"11906\" w:h=\"16838\"/>"), "{a4}");
        let numbering = part(&bytes, "word/numbering.xml");
        well_formed(&numbering);
        assert!(numbering.contains("<w:ind w:left=\"528\" w:hanging=\"96\"/>"), "{numbering}");
    }

    #[test]
    fn spaces_tabs_newlines_and_empty_lines_are_kept() {
        let xml = body(" a \t\n\nb");
        well_formed(&xml);
        assert!(xml.contains("<w:t xml:space=\"preserve\"> a </w:t><w:tab/>"), "{xml}");
        assert!(xml.contains("<w:p></w:p>"));
    }

    #[test]
    fn numbered_lists_restart_and_bullets_are_separate() {
        let bytes = docx("<Number>a</Number>\n<Number>b</Number>\n<Bullet>c</Bullet>\n<Number>d</Number>").unwrap();
        let xml = part(&bytes, "word/document.xml");
        well_formed(&xml);
        assert_eq!(xml.matches("<w:numId w:val=\"2\"/>").count(), 2);
        assert_eq!(xml.matches("<w:numId w:val=\"1\"/>").count(), 1);
        assert_eq!(xml.matches("<w:numId w:val=\"3\"/>").count(), 1);
        let numbering = part(&bytes, "word/numbering.xml");
        well_formed(&numbering);
        assert!(numbering.contains("<w:num w:numId=\"3\">") && !numbering.contains("<w:num w:numId=\"4\">"));
        assert_eq!(numbering.matches("<w:startOverride w:val=\"1\"/>").count(), 2);
    }
}
