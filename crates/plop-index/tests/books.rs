use plop_embed::{Embedder, FakeEmbedder};
use plop_index::db::{self, ErrorKind, Status};
use plop_index::{Indexer, Progress, Query, Searcher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("plop-index-books-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("package")).unwrap();
    dir
}

fn db_path(dir: &Path) -> PathBuf {
    dir.join("package").join("plop.db")
}

fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (n, c) in files {
        w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(c.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn an_epub_is_indexed_and_found() {
    let dir = temp("epub");
    let book = zip_of(&[
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path=\"c.opf\"/></rootfiles></container>"),
        ("c.opf", "<package><metadata><dc:title>Moss Book</dc:title></metadata><manifest><item id=\"a\" href=\"a.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"a\"/></spine></package>"),
        ("a.xhtml", "<html><body><h1>On Moss</h1><p>Moss grows on the north side of old stones in damp forests and shade.</p><p>Granite quarries in Vermont supply stone for buildings and monuments.</p></body></html>"),
    ]);
    let file = dir.join("moss.epub");
    std::fs::write(&file, book).unwrap();
    let e = Arc::new(FakeEmbedder::new());
    let (ix, _rx) = Indexer::start(&db_path(&dir), e.clone()).unwrap();
    ix.add_file(&file);
    ix.wait_idle();
    let s = Searcher::open(&db_path(&dir), e).unwrap().with_min_score(0.3);
    let hits = s.search(&[Query::new("moss grows on the north side of old stones")], 5).unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0].source_title, "Moss Book");
    assert!(hits[0].text.contains("Moss grows"));
    assert_eq!(hits[0].locator, "On Moss");
}

/// A one page PDF with two lines of text, written by hand.
#[cfg(target_os = "macos")]
fn tiny_pdf(lines: &[&str]) -> Vec<u8> {
    let mut stream = String::from("BT /F1 12 Tf 14 TL 50 700 Td\n");
    for l in lines {
        stream.push_str(&format!("({l}) Tj T*\n"));
    }
    stream.push_str("ET");
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{}\nendstream", stream.len(), stream),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

#[cfg(target_os = "macos")]
#[test]
fn a_pdf_is_indexed_with_its_page_and_a_pdf_without_text_fails() {
    let dir = temp("pdf");
    let file = dir.join("lichen.pdf");
    std::fs::write(&file, tiny_pdf(&["Lichen is a partnership of a fungus and an alga that", "lives on bare rock for hundreds of years."])).unwrap();
    let blank = dir.join("blank.pdf");
    std::fs::write(&blank, tiny_pdf(&[])).unwrap();
    let e = Arc::new(FakeEmbedder::new());
    let (ix, rx) = Indexer::start(&db_path(&dir), e.clone()).unwrap();
    ix.add_file(&file);
    ix.add_file(&blank);
    ix.wait_idle();
    let s = Searcher::open(&db_path(&dir), e).unwrap().with_min_score(0.3);
    let hits = s.search(&[Query::new("lichen fungus alga lives on bare rock")], 5).unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0].locator, "1");
    assert!(hits[0].text.contains("alga that lives on bare rock"));
    let events: Vec<Progress> = rx.try_iter().collect();
    assert!(events.iter().any(|p| matches!(p, Progress::Failed { error: ErrorKind::NoText, .. })));
}

#[cfg(target_os = "macos")]
#[test]
fn several_pdfs_dropped_together_are_each_read_correctly() {
    let dir = temp("pdfs");
    let e = Arc::new(FakeEmbedder::new());
    let (ix, rx) = Indexer::start(&db_path(&dir), e).unwrap();
    for i in 0..9 {
        let file = dir.join(format!("{i}.pdf"));
        std::fs::write(&file, tiny_pdf(&[&format!("Specimen number {i} was collected from the north shore"), "and pressed flat between two sheets of paper."])).unwrap();
        ix.add_file(&file);
    }
    ix.wait_idle();
    assert_eq!(rx.try_iter().filter(|p| matches!(p, Progress::Extracted { .. })).count(), 9);
    let conn = db::open(&db_path(&dir)).unwrap();
    for i in 0..9 {
        let found: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM passage p JOIN source s ON s.id = p.source_id WHERE p.kind = 'paragraph' AND s.path = ?1 AND p.text LIKE ?2",
                [format!("sources/{i}.pdf"), format!("Specimen number {i} %")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(found, 1);
    }
}

#[test]
fn files_that_failed_as_unsupported_are_read_again_on_open_and_when_dropped_again() {
    let dir = temp("retry");
    let book = zip_of(&[
        ("META-INF/container.xml", "<container><rootfiles><rootfile full-path=\"c.opf\"/></rootfiles></container>"),
        ("c.opf", "<package><manifest><item id=\"a\" href=\"a.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"a\"/></spine></package>"),
        ("a.xhtml", "<html><body><p>Ferns unroll their young leaves slowly in the spring woods.</p></body></html>"),
    ]);
    let file = dir.join("ferns.epub");
    std::fs::write(&file, &book).unwrap();
    let e: Arc<dyn Embedder> = Arc::new(FakeEmbedder::new());

    // Put the book in as if an older version had refused it.
    {
        let (ix, _rx) = Indexer::start(&db_path(&dir), e.clone()).unwrap();
        ix.add_file(&file);
        ix.wait_idle();
    }
    let conn = db::open(&db_path(&dir)).unwrap();
    conn.execute("DELETE FROM passage", []).unwrap();
    conn.execute("UPDATE source SET status = 'failed', error = 'unsupported:epub'", []).unwrap();
    drop(conn);
    {
        let (ix, _rx) = Indexer::start(&db_path(&dir), e.clone()).unwrap();
        ix.wait_idle();
    }
    let conn = db::open(&db_path(&dir)).unwrap();
    assert_eq!(db::list_sources(&conn).unwrap()[0].status, Status::Ready);
    assert!(db::passage_count(&conn).unwrap() > 0);

    // Dropping the file again retries a failed one instead of calling it a duplicate.
    conn.execute("DELETE FROM passage", []).unwrap();
    conn.execute("UPDATE source SET status = 'failed', error = 'unsupported:epub'", []).unwrap();
    drop(conn);
    let (ix, rx) = Indexer::start(&db_path(&dir), e).unwrap();
    // Opening already retried it, so fail it again after the start.
    ix.wait_idle();
    let conn = db::open(&db_path(&dir)).unwrap();
    conn.execute("DELETE FROM passage", []).unwrap();
    conn.execute("UPDATE source SET status = 'failed', error = 'unsupported:epub'", []).unwrap();
    drop(conn);
    let _ = rx.try_iter().count();
    ix.add_file(&file);
    ix.wait_idle();
    let events: Vec<Progress> = rx.try_iter().collect();
    assert!(events.iter().any(|p| matches!(p, Progress::Queued { .. })));
    assert!(!events.iter().any(|p| matches!(p, Progress::Duplicate { .. })));
    let conn = db::open(&db_path(&dir)).unwrap();
    assert_eq!(db::list_sources(&conn).unwrap()[0].status, Status::Ready);
}
