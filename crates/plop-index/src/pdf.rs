//! PDF files through Apple's PDFKit. PDFKit only gives the text of each page,
//! so paragraphs are rebuilt from lines by `pdftext`. Scanned pages have no
//! text and are not read (no OCR).

use crate::import::{Extracted, Importer};
use crate::{IndexError, Result};
use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_foundation::{ns_string, NSData, NSString};
use objc2_pdf_kit::PDFDocument;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct PdfImporter;

impl Importer for PdfImporter {
    fn extensions(&self) -> &[&str] {
        &["pdf"]
    }
    fn version(&self) -> u32 {
        1
    }
    fn extract(&self, bytes: &[u8], file_name: &str) -> Result<Extracted> {
        self.extract_stoppable(bytes, file_name, &AtomicBool::new(false))
    }
    fn extract_stoppable(&self, bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<Extracted> {
        let (title, pages) = read_pages(bytes, stop)?;
        let title = title.filter(|t| sensible_title(t)).unwrap_or_else(|| crate::import::stem(file_name));
        Ok(Extracted { title, paragraphs: crate::pdftext::rebuild(&pages) })
    }
}

/// Metadata titles are often "Microsoft Word - draft.docx" or a bare file name.
fn sensible_title(t: &str) -> bool {
    let t = t.trim();
    let lower = t.to_lowercase();
    t.chars().count() >= 3
        && !lower.starts_with("microsoft word")
        && !lower.starts_with("untitled")
        && !lower.ends_with(".pdf")
        && !lower.ends_with(".doc")
        && !lower.ends_with(".docx")
        && !lower.ends_with(".indd")
        && !lower.ends_with(".tex")
}

fn read_pages(bytes: &[u8], stop: &AtomicBool) -> Result<(Option<String>, Vec<String>)> {
    // Every Objective-C object lives and dies inside these pools, so the
    // indexer thread never keeps anything PDFKit handed out.
    autoreleasepool(|_| {
        let data = NSData::with_bytes(bytes);
        let doc = unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) }
            .ok_or_else(|| IndexError::Malformed("not a readable PDF".into()))?;
        if unsafe { doc.isLocked() } && !unsafe { doc.unlockWithPassword(ns_string!("")) } {
            return Err(IndexError::Locked);
        }
        let title = unsafe { doc.documentAttributes() }
            .and_then(|d| d.objectForKey(ns_string!("Title")))
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string());
        let count = unsafe { doc.pageCount() };
        let mut pages = Vec::with_capacity(count);
        for i in 0..count {
            if stop.load(Ordering::Relaxed) {
                return Err(IndexError::Stopped);
            }
            let text = autoreleasepool(|_| {
                unsafe { doc.pageAtIndex(i) }.and_then(|p| unsafe { p.string() }).map(|s| s.to_string()).unwrap_or_default()
            });
            pages.push(text);
        }
        Ok((title, pages))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_is_malformed_and_titles_are_judged() {
        assert!(PdfImporter.extract(b"not a pdf at all", "a.pdf").is_err());
        assert!(!sensible_title("Microsoft Word - notes.docx"));
        assert!(sensible_title("A Study of Moss"));
    }
}
