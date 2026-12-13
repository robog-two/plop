//! Small PDFs made by hand for tests, including ones whose pages are only
//! pictures, as a scanner makes.

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_core_graphics::CGBitmapContextGetData;
use objc2_foundation::NSData;
use objc2_pdf_kit::PDFDocument;

pub struct Page<'a> {
    lines: &'a [&'a str],
    /// A picture of the lines rather than text.
    scan: bool,
    turn: u32,
    /// Real text laid over a picture, such as a page number.
    stamp: &'a str,
}

impl<'a> Page<'a> {
    pub fn text(lines: &'a [&'a str]) -> Self {
        Page { lines, scan: false, turn: 0, stamp: "" }
    }
    pub fn scan(lines: &'a [&'a str]) -> Self {
        Page { lines, scan: true, turn: 0, stamp: "" }
    }
    /// A scan the file shows turned by this many degrees.
    pub fn turned_scan(lines: &'a [&'a str], turn: u32) -> Self {
        Page { turn, ..Page::scan(lines) }
    }
    pub fn stamped(self, stamp: &'a str) -> Self {
        Page { stamp, ..self }
    }
}

pub fn open(bytes: &[u8]) -> Retained<PDFDocument> {
    unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &NSData::with_bytes(bytes)) }.expect("a readable PDF")
}

fn stream(dictionary: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dictionary} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend(data);
    out.extend(b"\nendstream");
    out
}

fn text_at(lines: &[&str], y: u32) -> String {
    let mut s = format!("BT /F1 12 Tf 16 TL 60 {y} Td\n");
    for l in lines {
        s.push_str(&format!("({l}) Tj T*\n"));
    }
    s + "ET\n"
}

/// The gray pixels of a text page, with their width and height.
fn picture(lines: &[&str]) -> (Vec<u8>, usize, usize) {
    let doc = open(&pdf(&[Page::text(lines)]));
    let page = unsafe { doc.pageAtIndex(0) }.expect("a page");
    let (context, w, h) = crate::ocr::draw(&page).expect("a drawing");
    let data = CGBitmapContextGetData(Some(&context)) as *const u8;
    // The context holds `w` bytes for each of its `h` rows.
    let pixels = unsafe { std::slice::from_raw_parts(data, w * h) }.to_vec();
    (pixels, w, h)
}

pub fn pdf(pages: &[Page]) -> Vec<u8> {
    // Objects 1 to 3 are the catalog, the page list and the font.
    let mut objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        Vec::new(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    let mut kids = String::new();
    for page in pages {
        let number = objects.len() + 1;
        kids.push_str(&format!("{number} 0 R "));
        let mut resources = "/Font << /F1 3 0 R >>".to_string();
        let mut content = String::new();
        let mut image = None;
        if page.scan {
            let (pixels, w, h) = picture(page.lines);
            resources.push_str(&format!(" /XObject << /Im {} 0 R >>", number + 2));
            content.push_str("q 612 0 0 792 0 0 cm /Im Do Q\n");
            let dictionary = format!(
                "/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8"
            );
            image = Some(stream(&dictionary, &pixels));
        } else {
            content.push_str(&text_at(page.lines, 720));
        }
        if !page.stamp.is_empty() {
            content.push_str(&text_at(&[page.stamp], 30));
        }
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Rotate {} /Contents {} 0 R /Resources << {resources} >> >>",
                page.turn,
                number + 1
            )
            .into_bytes(),
        );
        objects.push(stream("", content.as_bytes()));
        objects.extend(image);
    }
    objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()).into_bytes();

    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).into_bytes());
        out.extend(object);
        out.extend(b"\nendobj\n");
    }
    let table = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).into_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").into_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", objects.len() + 1).into_bytes());
    out
}
