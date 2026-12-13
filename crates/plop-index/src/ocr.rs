//! Reading a PDF page from its picture, with Apple's Vision framework, on this
//! Mac. A page is drawn into one gray bitmap of bounded size, recognised, and
//! let go of before the next.
//!
//! Vision cannot be told how many threads to use. Its own threads take the
//! priority of the calling thread, which should be a lowered one, and on a
//! Mac with a Neural Engine most of the work happens there.

use crate::ocr_layout::{self, OcrLine};
use crate::{IndexError, Result};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::AnyObject;
use objc2::{AnyThread, ClassType};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGBitmapContextGetData, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{ns_string, NSArray, NSDictionary};
use objc2_pdf_kit::{PDFDisplayBox, PDFPage};
use objc2_vision::{
    VNImageOption, VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizeTextRequestRevision3, VNRequest,
    VNRequestTextRecognitionLevel,
};

/// Dots per inch a page is drawn at. Enough for footnotes.
const DPI: f64 = 200.0;
/// The longest side of the picture in pixels, whatever the size of the page, so
/// that one picture is at most 9 MB.
const MAX_SIDE: f64 = 3000.0;
/// Guesses less sure than this are noise from pictures and specks.
const MIN_CONFIDENCE: f32 = 0.3;

/// The picture's size for a page of this size in points, and pixels per point.
fn picture_size(width: f64, height: f64, dpi: f64) -> (usize, usize, f64) {
    let scale = (dpi / 72.0).min(MAX_SIDE / width.max(height).max(1.0));
    (((width * scale) as usize).max(1), ((height * scale) as usize).max(1), scale)
}

/// Dots per inch for only looking whether there is anything on a page.
const GLANCE_DPI: f64 = 36.0;

/// Whether nothing at all is drawn on the page. A scan of an empty sheet has
/// specks and shadows, so it does not count.
pub(crate) fn is_blank(page: &PDFPage) -> bool {
    autoreleasepool(|_| {
        let Some((context, w, h)) = draw_at(page, GLANCE_DPI) else { return false };
        let data = CGBitmapContextGetData(Some(&context)) as *const u8;
        if data.is_null() {
            return false;
        }
        // The context holds `w` bytes for each of its `h` rows.
        unsafe { std::slice::from_raw_parts(data, w * h) }.iter().all(|&gray| gray > 250)
    })
}

/// The page as it is shown, turned as the file says, in gray on white.
pub(crate) fn draw(page: &PDFPage) -> Option<(CFRetained<CGContext>, usize, usize)> {
    draw_at(page, DPI)
}

fn draw_at(page: &PDFPage, dpi: f64) -> Option<(CFRetained<CGContext>, usize, usize)> {
    let bounds = unsafe { page.boundsForBox(PDFDisplayBox::CropBox) };
    let (mut width, mut height) = (bounds.size.width, bounds.size.height);
    if unsafe { page.rotation() } % 180 != 0 {
        std::mem::swap(&mut width, &mut height);
    }
    let (w, h, scale) = picture_size(width, height, dpi);
    let gray = CGColorSpace::new_device_gray()?;
    // With no buffer given, the context makes and frees its own.
    let context =
        unsafe { CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, w, Some(&gray), CGImageAlphaInfo::None.0) }?;
    CGContext::set_gray_fill_color(Some(&context), 1.0, 1.0);
    let all = CGRect { origin: CGPoint { x: 0.0, y: 0.0 }, size: CGSize { width: w as f64, height: h as f64 } };
    CGContext::fill_rect(Some(&context), all);
    CGContext::scale_ctm(Some(&context), scale, scale);
    unsafe { page.drawWithBox_toContext(PDFDisplayBox::CropBox, &context) };
    Some((context, w, h))
}

/// The lines of English text Vision finds in the picture.
fn recognise(image: &CGImage) -> Result<Vec<OcrLine>> {
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setRecognitionLanguages(&NSArray::from_slice(&[ns_string!("en-US")]));
    request.setUsesLanguageCorrection(true);
    request.setAutomaticallyDetectsLanguage(false);
    unsafe {
        request.setRevision(VNRecognizeTextRequestRevision3);
        request.setPreferBackgroundProcessing(true);
    }
    let options: Retained<NSDictionary<VNImageOption, AnyObject>> = NSDictionary::new();
    let handler =
        unsafe { VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), image, &options) };
    let base: &VNRequest = request.as_super().as_super();
    handler
        .performRequests_error(&NSArray::from_slice(&[base]))
        .map_err(|e| IndexError::Recognition(e.localizedDescription().to_string()))?;
    let (width, height) = (CGImage::width(Some(image)) as f64, CGImage::height(Some(image)) as f64);
    // Vision measures from the bottom left, in parts of the picture's size.
    let pixel = |p: CGPoint| (p.x * width, (1.0 - p.y) * height);
    let mut lines = Vec::new();
    for found in request.results().into_iter().flat_map(|all| all.to_vec()) {
        let Some(best) = found.topCandidates(1).firstObject() else { continue };
        if best.confidence() < MIN_CONFIDENCE {
            continue;
        }
        let (top_left, top_right, bottom_left) = unsafe { (found.topLeft(), found.topRight(), found.bottomLeft()) };
        lines.push(OcrLine {
            text: best.string().to_string(),
            top_left: pixel(top_left),
            top_right: pixel(top_right),
            bottom_left: pixel(bottom_left),
        });
    }
    Ok(lines)
}

/// The text of a page, read from its picture. Lines are separated by newlines
/// and paragraphs by blank lines. Empty for a page with nothing to read.
pub(crate) fn page_text(page: &PDFPage) -> Result<String> {
    // The picture and everything Vision made of it goes with this pool.
    autoreleasepool(|_| {
        let image = draw(page)
            .and_then(|(context, _, _)| CGBitmapContextCreateImage(Some(&context)))
            .ok_or_else(|| IndexError::Recognition("the page could not be drawn".into()))?;
        Ok(ocr_layout::page_text(&recognise(&image)?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testpdf::{self, Page};

    const LINES: &[&str] = &[
        "Lichen is a partnership of a fungus and an alga",
        "that lives on bare rock for hundreds of years.",
        "Granite quarries in Vermont supply stone for",
        "buildings and monuments across the country.",
    ];

    #[test]
    fn a_picture_of_a_page_is_read_whichever_way_it_is_turned() {
        for turn in [0, 90, 180, 270] {
            let doc = testpdf::open(&testpdf::pdf(&[Page::turned_scan(LINES, turn)]));
            let page = unsafe { doc.pageAtIndex(0) }.unwrap();
            assert_eq!(unsafe { page.string() }.map(|s| s.to_string()).unwrap_or_default().trim(), "");
            let text = page_text(&page).unwrap();
            // In reading order, with room for the odd misread letter.
            let got: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
            let wanted: Vec<String> = LINES.join(" ").split_whitespace().map(str::to_lowercase).collect();
            assert_eq!(got.len(), wanted.len(), "turned {turn}: {text:?}");
            let same = got.iter().zip(&wanted).filter(|(a, b)| a == b).count();
            assert!(same * 10 >= wanted.len() * 9, "turned {turn}: {text:?}");
        }
    }

    #[test]
    fn a_blank_page_reads_as_nothing() {
        let doc = testpdf::open(&testpdf::pdf(&[Page::scan(&[])]));
        assert_eq!(page_text(&unsafe { doc.pageAtIndex(0) }.unwrap()).unwrap(), "");
    }

    #[test]
    fn the_picture_is_bounded_whatever_the_page_size() {
        assert_eq!(picture_size(612.0, 792.0, DPI).0, 1700);
        let (w, h, _) = picture_size(14400.0, 7200.0, DPI);
        assert_eq!((w, h), (3000, 1500));
    }
}
