//! A PDF of a document, laid out with Core Text and drawn with Core Graphics.
//!
//! The text stays real text that can be selected and searched. It is set in
//! the editor's font, which is embedded, and Core Text picks other system
//! fonts for the characters that font lacks, such as emoji and other scripts.

use std::ptr;

use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_core_foundation::{
    CFAttributedString, CFMutableAttributedString, CFMutableData, CFRange, CFRetained, CFString, CFType,
    CGAffineTransform, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGColor, CGContext, CGDataConsumer, CGPDFContextBeginPage, CGPDFContextClose, CGPDFContextCreate,
    CGPDFContextEndPage,
};
use objc2_core_text::{kCTFontAttributeName, kCTForegroundColorAttributeName, CTFont, CTLine, CTTypesetter};
use objc2_foundation::NSString;

use super::{blocks, Block, Run};
use crate::fonts::{face_name, heading_scale, Weight, LINE_HEIGHT};
use crate::lists::{self, ListKind};
use crate::tags::Rgb;

/// Space around the text on every side, in points. 72 points are one inch.
const MARGIN: f64 = 72.0;
const BODY_SIZE: f64 = 12.0;
/// The editor's text color in light appearance.
const TEXT_COLOR: Rgb = Rgb(0x1d, 0x1d, 0x1f);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    Letter,
    A4,
}

impl Paper {
    /// Width and height in points.
    pub fn size(self) -> (f64, f64) {
        match self {
            Paper::Letter => (612.0, 792.0),
            Paper::A4 => (595.28, 841.89),
        }
    }

    /// The usual paper in a country, by its two letter code.
    pub fn for_region(region: Option<&str>) -> Paper {
        match region {
            Some("US" | "CA" | "MX" | "BZ" | "CL" | "CO" | "CR" | "GT" | "NI" | "PA" | "PH" | "PR" | "SV" | "VE") => {
                Paper::Letter
            }
            _ => Paper::A4,
        }
    }

    /// The usual paper where the user's locale says they are.
    pub fn current() -> Paper {
        autoreleasepool(|_| {
            let region: Option<Retained<NSString>> = unsafe {
                let locale: Retained<AnyObject> = msg_send![class!(NSLocale), currentLocale];
                msg_send![&locale, countryCode]
            };
            Paper::for_region(region.map(|r| r.to_string()).as_deref())
        })
    }
}

/// One wrapped line and where it goes, measured from the top left of the
/// space inside the margins.
struct Placed {
    line: CFRetained<CTLine>,
    baseline: f64,
    /// Distance from the left margin. Zero for text that is not in a list.
    x: f64,
}

/// The marker of a list item as a line of its own, with its width and the
/// baseline it sits on.
fn marker_line(block: &Block, size: f64) -> Option<(CFRetained<CTLine>, f64, f64)> {
    let text = lists::marker(block.list, block.number)?;
    let marker = Block {
        heading: block.heading,
        runs: vec![Run { text, bold: false, italic: false, color: None }],
        ..Block::default()
    };
    let (line, _, baseline) = wrap(&marker, size, 10_000.0).into_iter().next()?;
    let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
    let width = unsafe { line.typographic_bounds(&mut ascent, &mut descent, &mut leading) };
    Some((line, width, baseline))
}

/// The bytes of a PDF of the document, or None when the system cannot make one.
pub fn pdf(raw: &str, paper: Paper) -> Option<Vec<u8>> {
    autoreleasepool(|_| draw(&paginate(&blocks(raw), paper), paper))
}

fn font(size: f64, bold: bool, italic: bool) -> CFRetained<CTFont> {
    let weight = if bold { Weight::Bold } else { Weight::Regular };
    let name = CFString::from_str(face_name(weight, italic));
    unsafe { CTFont::with_name(&name, size, ptr::null()) }
}

fn attributed(block: &Block, size: f64) -> CFRetained<CFMutableAttributedString> {
    let text = CFMutableAttributedString::new(None, 0).expect("an empty attributed string can be made");
    let whole: &CFAttributedString = &text;
    for run in &block.runs {
        let start = whole.length();
        let font = font(size, run.bold || block.heading > 0, run.italic);
        let Rgb(r, g, b) = run.color.unwrap_or(TEXT_COLOR);
        let color = CGColor::new_srgb(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0, 1.0);
        let font: &CFType = font.as_ref();
        let color: &CFType = color.as_ref();
        unsafe {
            CFMutableAttributedString::replace_string(
                Some(&text),
                CFRange { location: start, length: 0 },
                Some(&CFString::from_str(&run.text)),
            );
            let range = CFRange { location: start, length: whole.length() - start };
            CFMutableAttributedString::set_attribute(Some(&text), range, Some(kCTFontAttributeName), Some(font));
            CFMutableAttributedString::set_attribute(
                Some(&text),
                range,
                Some(kCTForegroundColorAttributeName),
                Some(color),
            );
        }
    }
    text
}

/// The wrapped lines of one paragraph with the height of each. An empty
/// paragraph has no lines.
fn wrap(block: &Block, size: f64, width: f64) -> Vec<(CFRetained<CTLine>, f64, f64)> {
    let text = attributed(block, size);
    let whole: &CFAttributedString = &text;
    let length = whole.length();
    let mut lines = Vec::new();
    if length == 0 {
        return lines;
    }
    let typesetter = unsafe { CTTypesetter::with_attributed_string(whole) };
    let mut start = 0;
    while start < length {
        let mut count = unsafe { typesetter.suggest_line_break(start, width) };
        if count <= 0 {
            count = length - start;
        }
        let line = unsafe { typesetter.line(CFRange { location: start, length: count }) };
        let (mut ascent, mut descent, mut leading) = (0.0, 0.0, 0.0);
        unsafe { line.typographic_bounds(&mut ascent, &mut descent, &mut leading) };
        let height = (size * f64::from(LINE_HEIGHT)).max(ascent + descent + leading);
        // The text sits in the middle of its line, as it does in the editor.
        let baseline = (height - ascent - descent) / 2.0 + ascent;
        lines.push((line, height, baseline));
        start += count;
    }
    lines
}

/// The space between two paragraphs, in the editor's proportion to its text
/// size (12 of 17). Items of one kind of list sit closer.
fn gap_between(above: ListKind, below: ListKind) -> f64 {
    f64::from(lists::gap_after(above, Some(below), 12.0)) * BODY_SIZE / 17.0
}

/// Puts the wrapped lines on pages. A heading is not left at the foot of a
/// page without the line after it. There is always at least one page.
fn paginate(blocks: &[Block], paper: Paper) -> Vec<Vec<Placed>> {
    let (width, height) = paper.size();
    let (width, height) = (width - MARGIN * 2.0, height - MARGIN * 2.0);
    let size = |b: &Block| BODY_SIZE * f64::from(heading_scale(b.heading));
    let indent = |b: &Block| lists::indent(b.list, size(b) as f32) as f64;
    let wrapped: Vec<_> = blocks
        .iter()
        .map(|b| wrap(b, size(b), f64::from(lists::text_width(width as f32, indent(b) as f32))))
        .collect();
    let mut pages: Vec<Vec<Placed>> = vec![Vec::new()];
    let mut y = 0.0;
    for (i, block) in blocks.iter().enumerate() {
        if i > 0 && y > 0.0 {
            y += gap_between(blocks[i - 1].list, block.list);
        }
        let empty_height = size(block) * f64::from(LINE_HEIGHT);
        if block.heading > 0 && y > 0.0 {
            let own: f64 = wrapped[i].iter().map(|l| l.1).sum();
            let next = wrapped.get(i + 1).and_then(|l| l.first()).map_or(0.0, |l| gap_between(block.list, blocks[i + 1].list) + l.1);
            if y + own + next > height {
                pages.push(Vec::new());
                y = 0.0;
            }
        }
        // The marker hangs left of the text, level with the first line.
        let marker = if block.list == ListKind::None { None } else { marker_line(block, size(block)) };
        let hang = |at: f64, m: &(CFRetained<CTLine>, f64, f64)| Placed {
            line: m.0.clone(),
            baseline: at + m.2,
            x: f64::from(lists::marker_x(indent(block) as f32, m.1 as f32, size(block) as f32)),
        };
        if wrapped[i].is_empty() {
            // Empty lines take up room but never start a page by themselves.
            if let Some(m) = &marker {
                pages.last_mut().expect("there is a page").push(hang(y, m));
            }
            y += empty_height;
        }
        for (n, (line, line_height, baseline)) in wrapped[i].iter().enumerate() {
            if y > 0.0 && y + line_height > height {
                pages.push(Vec::new());
                y = 0.0;
            }
            if let (0, Some(m)) = (n, &marker) {
                pages.last_mut().expect("there is a page").push(hang(y, m));
            }
            pages.last_mut().expect("there is a page").push(Placed { line: line.clone(), baseline: y + baseline, x: indent(block) });
            y += line_height;
        }
    }
    pages
}

fn draw(pages: &[Vec<Placed>], paper: Paper) -> Option<Vec<u8>> {
    let (width, height) = paper.size();
    let data = CFMutableData::new(None, 0)?;
    let consumer = CGDataConsumer::with_cf_data(Some(&data))?;
    let media_box = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width, height } };
    let context = unsafe { CGPDFContextCreate(Some(&consumer), &media_box, None) }?;
    for page in pages {
        unsafe { CGPDFContextBeginPage(Some(&context), None) };
        CGContext::set_text_matrix(
            Some(&context),
            CGAffineTransform { a: 1.0, b: 0.0, c: 0.0, d: 1.0, tx: 0.0, ty: 0.0 },
        );
        for placed in page {
            // PDF measures from the bottom of the page.
            CGContext::set_text_position(Some(&context), MARGIN + placed.x, height - MARGIN - placed.baseline);
            unsafe { placed.line.draw(&context) };
        }
        CGPDFContextEndPage(Some(&context));
    }
    CGPDFContextClose(Some(&context));
    Some(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2::AllocAnyThread;
    use objc2_foundation::NSData;
    use objc2_pdf_kit::{PDFDisplayBox, PDFDocument};

    /// The text and size of each page, as PDFKit reads them back.
    fn read(bytes: &[u8]) -> Vec<(String, (f64, f64))> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(bytes);
            let doc = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }.expect("a PDF");
            (0..unsafe { doc.pageCount() })
                .map(|i| unsafe {
                    let page = doc.pageAtIndex(i).unwrap();
                    let text = page.string().map(|s| s.to_string()).unwrap_or_default();
                    let size = page.boundsForBox(PDFDisplayBox::MediaBox).size;
                    (text, (size.width, size.height))
                })
                .collect()
        })
    }

    /// The boxes of every character on every page.
    fn boxes(bytes: &[u8]) -> Vec<(f64, f64, f64, f64)> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(bytes);
            let doc = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }.expect("a PDF");
            let mut out = Vec::new();
            for i in 0..unsafe { doc.pageCount() } {
                unsafe {
                    let page = doc.pageAtIndex(i).unwrap();
                    for at in 0..page.numberOfCharacters() {
                        let r = page.characterBoundsAtIndex(at as isize);
                        if r.size.width > 0.0 {
                            out.push((r.origin.x, r.origin.y, r.size.width, r.size.height));
                        }
                    }
                }
            }
            out
        })
    }

    /// Every character of the first page with its box, for text that is plain ASCII.
    fn glyphs(bytes: &[u8]) -> Vec<(char, (f64, f64, f64, f64))> {
        autoreleasepool(|_| {
            let data = NSData::with_bytes(bytes);
            let doc = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }.expect("a PDF");
            let page = unsafe { doc.pageAtIndex(0) }.unwrap();
            let text = unsafe { page.string() }.map(|s| s.to_string()).unwrap_or_default();
            text.chars()
                .enumerate()
                .map(|(at, c)| {
                    let r = unsafe { page.characterBoundsAtIndex(at as isize) };
                    (c, (r.origin.x, r.origin.y, r.size.width, r.size.height))
                })
                .collect()
        })
    }

    fn holds(bytes: &[u8], needle: &str) -> bool {
        bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
    }

    #[test]
    fn text_is_real_and_the_editor_font_is_embedded() {
        let raw = "<H1>Title here</H1>\nplain <Bold>heavy</Bold> <Italic>slanted</Italic> <Bold><Italic>both</Italic></Bold>";
        let bytes = pdf(raw, Paper::A4).unwrap();
        // A test may leave nothing behind, so the file goes in a temporary folder.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, &bytes).unwrap();
        let pages = read(&std::fs::read(&path).unwrap());
        assert_eq!(pages.len(), 1);
        assert!(pages[0].0.contains("Title here"), "{}", pages[0].0);
        assert!(pages[0].0.contains("plain heavy slanted both"), "{}", pages[0].0);
        for face in ["Avenir-Book", "Avenir-Heavy", "Avenir-BookOblique", "Avenir-HeavyOblique"] {
            assert!(holds(&bytes, face), "{face}");
        }
        assert!(holds(&bytes, "/FontFile"));
    }

    #[test]
    fn other_scripts_and_emoji_are_drawn_and_read_back() {
        let raw = "caf\u{e9} \u{3a9}\u{3bc} \u{43f}\u{440}\u{438} \u{65e5}\u{672c}\u{8a9e} \u{d55c}\u{ae00}\nhi \u{1F600} there";
        let text = read(&pdf(raw, Paper::Letter).unwrap())[0].0.clone();
        for part in ["caf\u{e9}", "\u{3a9}\u{3bc}", "\u{43f}\u{440}\u{438}", "\u{65e5}\u{672c}\u{8a9e}", "\u{d55c}\u{ae00}", "\u{1F600}", "there"] {
            assert!(text.contains(part), "{part} in {text}");
        }
    }

    #[test]
    fn long_text_wraps_inside_the_margins_over_several_pages() {
        let paragraph = "several words that have to wrap ".repeat(40);
        let unbroken = "x".repeat(400);
        let raw = format!("{}{unbroken}\nthe last line", format!("{paragraph}\n").repeat(12));
        for paper in [Paper::Letter, Paper::A4] {
            let bytes = pdf(&raw, paper).unwrap();
            let pages = read(&bytes);
            assert!(pages.len() > 2);
            let (width, height) = paper.size();
            for (_, size) in &pages {
                assert!((size.0 - width).abs() < 0.5 && (size.1 - height).abs() < 0.5, "{size:?}");
            }
            assert!(pages.last().unwrap().0.contains("the last line"));
            let all: String = pages.iter().map(|p| p.0.as_str()).collect();
            assert_eq!(all.matches('x').count(), 400);
            let found = boxes(&bytes);
            assert!(found.len() > 1000);
            for (x, y, w, h) in found {
                // A space at the end of a wrapped line may hang a little over.
                assert!(x >= MARGIN - 1.0 && x + w <= width - MARGIN + 4.0, "across {x} {w}");
                assert!(y >= MARGIN - 6.0 && y + h <= height - MARGIN + 6.0, "down {y} {h}");
            }
        }
    }

    #[test]
    fn an_empty_document_is_one_blank_page_and_trailing_lines_add_none() {
        assert_eq!(read(&pdf("", Paper::A4).unwrap()).len(), 1);
        let raw = format!("a{}", "\n".repeat(200));
        assert_eq!(read(&pdf(&raw, Paper::A4).unwrap()).len(), 1);
    }

    #[test]
    fn a_heading_moves_to_the_next_page_with_the_line_after_it() {
        // Find how many short lines fit, then put a heading at the very end.
        let lines = |n: usize| "a\n".repeat(n);
        let mut fit = 1;
        while paginate(&blocks(&format!("{}a", lines(fit))), Paper::A4).len() == 1 {
            fit += 1;
        }
        let raw = format!("{}<H1>Heading</H1>\nafter", lines(fit - 2));
        let pages = read(&pdf(&raw, Paper::A4).unwrap());
        assert_eq!(pages.len(), 2);
        assert!(!pages[0].0.contains("Heading"));
        assert!(pages[1].0.contains("Heading") && pages[1].0.contains("after"));
    }

    #[test]
    fn paper_follows_the_region() {
        assert_eq!(Paper::for_region(Some("US")), Paper::Letter);
        assert_eq!(Paper::for_region(Some("CA")), Paper::Letter);
        assert_eq!(Paper::for_region(Some("GB")), Paper::A4);
        assert_eq!(Paper::for_region(Some("DE")), Paper::A4);
        assert_eq!(Paper::for_region(None), Paper::A4);
        // Whatever this computer says, it is one of the two.
        Paper::current();
    }

    #[test]
    fn list_markers_are_drawn_and_numbers_count_from_one() {
        let item = "several words that have to wrap ".repeat(12);
        let raw = format!("<Number>{item}</Number>\n<Number>two</Number>\n<Bullet>three</Bullet>\n<Number>four</Number>");
        let bytes = pdf(&raw, Paper::A4).unwrap();
        let text = read(&bytes)[0].0.clone();
        for part in ["1.", "2.", "\u{2022}", "two", "three", "four"] {
            assert!(text.contains(part), "{part} in {text}");
        }
        let (width, _) = Paper::A4.size();
        for (x, _, w, _) in boxes(&bytes) {
            assert!(x >= MARGIN - 1.0 && x + w <= width - MARGIN + 4.0, "across {x} {w}");
        }
    }

    #[test]
    fn the_marker_hangs_left_of_the_text_which_is_indented() {
        let bytes = pdf("<Number>aaaa</Number>", Paper::A4).unwrap();
        let text_left = MARGIN + lists::indent(ListKind::Number, BODY_SIZE as f32) as f64 - 1.0;
        let found = boxes(&bytes);
        let text: Vec<_> = found.iter().filter(|b| b.0 >= text_left).collect();
        let marker: Vec<_> = found.iter().filter(|b| b.0 < text_left).collect();
        assert_eq!(text.len(), 4, "{found:?}");
        assert!(!marker.is_empty(), "{found:?}");
        // PDFKit also reports a box for the space after the marker, so that is
        // left out: the last visible box of the marker must end before the text.
        let glyphs = glyphs(&bytes);
        let visible: Vec<_> = glyphs.iter().filter(|(c, _)| !c.is_whitespace()).collect();
        let marker_right = visible
            .iter()
            .filter(|(_, b)| b.0 < text_left)
            .map(|(_, b)| b.0 + b.2)
            .fold(f64::MIN, f64::max);
        let text_start = visible.iter().map(|(_, b)| b.0).filter(|x| *x >= text_left).fold(f64::MAX, f64::min);
        assert!(marker_right > MARGIN, "{glyphs:?}");
        assert!(marker_right <= text_start, "marker {marker_right} runs into text at {text_start}: {glyphs:?}");
        assert!(marker_right <= MARGIN + lists::indent(ListKind::Number, BODY_SIZE as f32) as f64, "{glyphs:?}");
    }
}
