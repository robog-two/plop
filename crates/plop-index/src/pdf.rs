//! PDF files through Apple's PDFKit. PDFKit only gives the text of each page,
//! so paragraphs are rebuilt from lines by `pdftext`. A page with no usable
//! text, as in a scan, is read from its picture by `ocr`.

use crate::import::{Extracted, Importer, Pass, Scan};
use crate::{ocr, pdftext, IndexError, Result};
use objc2::rc::{autoreleasepool, Retained};
use objc2::AnyThread;
use objc2_foundation::{ns_string, NSData, NSString, NSURL};
use objc2_pdf_kit::PDFDocument;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct PdfImporter;

impl Importer for PdfImporter {
    fn extensions(&self) -> &[&str] {
        &["pdf"]
    }
    fn version(&self) -> u32 {
        2
    }
    fn extract(&self, bytes: &[u8], file_name: &str) -> Result<Extracted> {
        self.extract_stoppable(bytes, file_name, &AtomicBool::new(false))
    }
    fn extract_stoppable(&self, bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<Extracted> {
        let mut scan = look(bytes, file_name, stop)?;
        autoreleasepool(|_| {
            if scan.total() > 0 {
                let doc = open_data(bytes)?;
                scan.read(&doc, usize::MAX, stop, &mut |_, _, _| {})?;
            }
            Box::new(scan).finish()
        })
    }
    fn first_pass(&self, bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<Pass> {
        let scan = look(bytes, file_name, stop)?;
        Ok(match scan.total() {
            0 => Pass::Done(Box::new(scan).finish()?),
            _ => Pass::Scan(Box::new(scan)),
        })
    }
}

/// A PDF's text so far, and the pages still to be read from their pictures.
struct PdfScan {
    title: String,
    /// The text of every page, replaced where a picture says more.
    pages: Vec<String>,
    todo: VecDeque<usize>,
    total: usize,
    /// Pages that could not be read at all.
    failed: usize,
}

impl PdfScan {
    fn adopt(&mut self, page: usize, recognised: &str) {
        if pdftext::prefer_recognised(&self.pages[page], recognised) {
            self.pages[page] = recognised.to_string();
        }
    }

    fn read(
        &mut self,
        doc: &PDFDocument,
        max: usize,
        stop: &AtomicBool,
        on_page: &mut dyn FnMut(usize, &str, usize),
    ) -> Result<bool> {
        for _ in 0..max {
            let Some(&number) = self.todo.front() else { break };
            if stop.load(Ordering::Relaxed) {
                return Err(IndexError::Stopped);
            }
            let text = autoreleasepool(|_| {
                let page = unsafe { doc.pageAtIndex(number) }
                    .ok_or_else(|| IndexError::Recognition(format!("page {} is missing", number + 1)))?;
                ocr::page_text(&page)
            });
            self.todo.pop_front();
            match text {
                Ok(text) => {
                    self.adopt(number, &text);
                    on_page(number, &text, self.done());
                }
                // One bad page does not lose the others.
                Err(_) => self.failed += 1,
            }
        }
        Ok(self.todo.is_empty())
    }
}

impl Scan for PdfScan {
    fn total(&self) -> usize {
        self.total
    }

    fn done(&self) -> usize {
        self.total - self.todo.len()
    }

    fn restore(&mut self, saved: HashMap<usize, String>) {
        let (have, rest): (VecDeque<usize>, VecDeque<usize>) = self.todo.iter().partition(|p| saved.contains_key(p));
        for page in have {
            self.adopt(page, &saved[&page]);
        }
        self.todo = rest;
    }

    fn turn(
        &mut self,
        path: &Path,
        max: usize,
        stop: &AtomicBool,
        on_page: &mut dyn FnMut(usize, &str, usize),
    ) -> Result<bool> {
        // Opened afresh each time, so what PDFKit caches does not pile up over
        // a long scan.
        autoreleasepool(|_| {
            let doc = open_file(path)?;
            self.read(&doc, max, stop, on_page)
        })
    }

    fn finish(self: Box<Self>) -> Result<Extracted> {
        let paragraphs = pdftext::rebuild(&self.pages);
        if paragraphs.is_empty() && self.failed > 0 {
            return Err(IndexError::Recognition("no page could be read".into()));
        }
        Ok(Extracted { title: self.title, paragraphs })
    }
}

fn unlocked(doc: Option<Retained<PDFDocument>>) -> Result<Retained<PDFDocument>> {
    let doc = doc.ok_or_else(|| IndexError::Malformed("not a readable PDF".into()))?;
    if unsafe { doc.isLocked() } && !unsafe { doc.unlockWithPassword(ns_string!("")) } {
        return Err(IndexError::Locked);
    }
    Ok(doc)
}

fn open_data(bytes: &[u8]) -> Result<Retained<PDFDocument>> {
    let data = NSData::with_bytes(bytes);
    unlocked(unsafe { PDFDocument::initWithData(PDFDocument::alloc(), &data) })
}

/// Reads the file as it goes, so a large one is not held in memory.
fn open_file(path: &Path) -> Result<Retained<PDFDocument>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
    unlocked(unsafe { PDFDocument::initWithURL(PDFDocument::alloc(), &url) })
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

/// Reads the text the file has, and notes the pages that need more than that.
fn look(bytes: &[u8], file_name: &str, stop: &AtomicBool) -> Result<PdfScan> {
    // Every Objective-C object lives and dies inside these pools, so the
    // indexer thread never keeps anything PDFKit handed out.
    autoreleasepool(|_| {
        let doc = open_data(bytes)?;
        let title = unsafe { doc.documentAttributes() }
            .and_then(|d| d.objectForKey(ns_string!("Title")))
            .and_then(|v| v.downcast::<NSString>().ok())
            .map(|s| s.to_string())
            .filter(|t| sensible_title(t))
            .unwrap_or_else(|| crate::import::stem(file_name));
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
        let mut todo: VecDeque<usize> = pdftext::pages_to_recognise(&pages).into();
        // A printed book has empty pages between its chapters, which are not
        // scans. In a file that is mostly pictures the look is not worth it.
        if todo.len() * 2 < count {
            todo.retain(|&i| {
                !stop.load(Ordering::Relaxed)
                    && autoreleasepool(|_| !unsafe { doc.pageAtIndex(i) }.is_some_and(|p| ocr::is_blank(&p)))
            });
            if stop.load(Ordering::Relaxed) {
                return Err(IndexError::Stopped);
            }
        }
        Ok(PdfScan { title, total: todo.len(), todo, pages, failed: 0 })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testpdf::{self, Page};

    const PRINTED: &[&str] = &["Lichen is a partnership of a fungus and an alga that", "lives on bare rock for hundreds of years."];
    const SCANNED: &[&str] = &["Granite quarries in Vermont supply stone for many", "buildings and monuments across the whole country."];
    const LAST: &[&str] = &["Coffee improves alertness in tired adults because the", "caffeine in it blocks the receptors for adenosine."];

    fn go() -> AtomicBool {
        AtomicBool::new(false)
    }

    fn texts(e: &Extracted) -> Vec<(String, String)> {
        e.paragraphs.iter().map(|p| (p.locator.clone(), p.text.to_lowercase())).collect()
    }

    #[test]
    fn printed_and_scanned_pages_come_out_in_page_order() {
        let pdf = testpdf::pdf(&[Page::text(PRINTED), Page::scan(SCANNED).stamped("17"), Page::scan(&[]), Page::text(LAST)]);
        let got = texts(&PdfImporter.extract(&pdf, "mixed.pdf").unwrap());
        let pages: Vec<&str> = got.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(pages, ["1", "2", "4"], "{got:?}");
        assert!(got[0].1.starts_with("lichen is") && got[1].1.contains("quarries in vermont") && got[2].1.starts_with("coffee"), "{got:?}");
    }

    #[test]
    fn a_pdf_with_good_text_is_done_at_the_first_look() {
        let pdf = testpdf::pdf(&[Page::text(PRINTED), Page::text(LAST)]);
        assert!(matches!(PdfImporter.first_pass(&pdf, "a.pdf", &go()).unwrap(), Pass::Done(_)));
    }

    #[test]
    fn empty_pages_in_a_printed_file_are_not_taken_for_scans() {
        let pdf = testpdf::pdf(&[Page::text(PRINTED), Page::text(&[]), Page::text(LAST)]);
        assert!(matches!(PdfImporter.first_pass(&pdf, "a.pdf", &go()).unwrap(), Pass::Done(_)));
        let pdf = testpdf::pdf(&[Page::text(PRINTED), Page::scan(SCANNED), Page::text(LAST)]);
        assert!(matches!(PdfImporter.first_pass(&pdf, "a.pdf", &go()).unwrap(), Pass::Scan(s) if s.total() == 1));
    }

    #[test]
    fn a_scan_is_read_a_page_at_a_time_and_can_stop_and_go_on() {
        let pdf = testpdf::pdf(&[Page::scan(SCANNED), Page::scan(LAST), Page::scan(PRINTED)]);
        let path = std::env::temp_dir().join(format!("plop-pdf-turns-{}.pdf", std::process::id()));
        std::fs::write(&path, &pdf).unwrap();
        let start = || match PdfImporter.first_pass(&pdf, "scan.pdf", &go()).unwrap() {
            Pass::Scan(s) => s,
            Pass::Done(_) => panic!("there are pages to read"),
        };
        let mut scan = start();
        assert_eq!((scan.total(), scan.done()), (3, 0));
        let mut saved = HashMap::new();
        let mut keep = |page: usize, text: &str, _: usize| {
            saved.insert(page, text.to_string());
        };
        assert!(!scan.turn(&path, 1, &go(), &mut keep).unwrap());
        assert_eq!(scan.done(), 1);
        assert!(matches!(scan.turn(&path, 1, &AtomicBool::new(true), &mut keep), Err(IndexError::Stopped)));

        // A later run takes the page already read and reads only the others.
        saved.insert(0, "This saved text stands for page one and is not read from the picture again.".into());
        let mut scan = start();
        scan.restore(saved);
        assert_eq!(scan.done(), 1);
        let mut read = Vec::new();
        assert!(scan.turn(&path, 9, &go(), &mut |page, _, done| read.push((page, done))).unwrap());
        assert_eq!(read, [(1, 2), (2, 3)]);
        let got = texts(&scan.finish().unwrap());
        assert!(got[0].1.starts_with("this saved text") && got[1].1.starts_with("coffee"), "{got:?}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn junk_is_malformed_and_titles_are_judged() {
        assert!(PdfImporter.extract(b"not a pdf at all", "a.pdf").is_err());
        assert!(!sensible_title("Microsoft Word - notes.docx"));
        assert!(sensible_title("A Study of Moss"));
    }
}
