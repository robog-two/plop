//! Writing an export to the file chosen in the save panel. It takes a while for
//! a long document, so the app calls `export` away from the interface thread.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::docx::docx;
use super::markdown::markdown;
use super::odt::odt;
use super::pdf::{pdf, Paper};
use crate::strings::{t, tf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Pdf,
    Docx,
    Odt,
}

impl Kind {
    fn ending(self) -> &'static str {
        match self {
            Kind::Markdown => "md",
            Kind::Pdf => "pdf",
            Kind::Docx => "docx",
            Kind::Odt => "odt",
        }
    }

    fn accepts(self, ending: &str) -> bool {
        ending.eq_ignore_ascii_case(self.ending()) || (self == Kind::Markdown && ending.eq_ignore_ascii_case("markdown"))
    }
}

/// The name the save panel starts with, from the document's title.
pub fn suggested_name(title: &str, kind: Kind) -> String {
    format!("{title}.{}", kind.ending())
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn failed(path: &Path, problem: &str) -> String {
    tf("export.failed", &[("name", &name_of(path)), ("problem", problem)])
}

/// Where to write for the path chosen in the panel. A name without the right
/// ending gets one, unless a file already has that longer name, because the
/// panel never asked about replacing it.
fn target(chosen: &Path, kind: Kind) -> Result<PathBuf, String> {
    if chosen.extension().is_some_and(|e| kind.accepts(&e.to_string_lossy())) {
        return Ok(chosen.to_path_buf());
    }
    let mut name = chosen.as_os_str().to_os_string();
    name.push(".");
    name.push(kind.ending());
    let path = PathBuf::from(name);
    if path.exists() {
        return Err(failed(&path, &tf("problem.exists", &[("name", &name_of(&path))])));
    }
    Ok(path)
}

/// Puts the whole file in place or leaves what was there.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let temp = path.with_file_name(format!(".plop-export-{}-{n}", std::process::id()));
    let written = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if written.is_err() {
        fs::remove_file(&temp).ok();
    }
    written
}

/// Writes the document's text and styling to the chosen file. When it cannot,
/// the answer is a sentence for the status line.
pub fn export(raw: &str, chosen: &Path, kind: Kind) -> Result<(), String> {
    let path = target(chosen, kind)?;
    let bytes = match kind {
        Kind::Markdown => markdown(raw).into_bytes(),
        Kind::Pdf => pdf(raw, Paper::current()).ok_or_else(|| failed(&path, &t("export.no_pdf")))?,
        Kind::Docx => docx(raw).map_err(|problem| failed(&path, &problem))?,
        Kind::Odt => odt(raw),
    };
    replace_file(&path, &bytes)
        .map_err(|error| failed(&path, &tf("problem.disk", &[("detail", &error.to_string())])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| name_of(&e.unwrap().path())).collect();
        names.sort();
        names
    }

    #[test]
    fn the_suggested_name_is_the_title_with_the_ending() {
        assert_eq!(suggested_name("My essay", Kind::Markdown), "My essay.md");
        assert_eq!(suggested_name("Notes v1.2", Kind::Pdf), "Notes v1.2.pdf");
        assert_eq!(suggested_name("My essay", Kind::Docx), "My essay.docx");
        assert_eq!(suggested_name("My essay", Kind::Odt), "My essay.odt");
    }

    #[test]
    fn both_kinds_are_written_and_nothing_else_is_left() {
        let dir = tempfile::tempdir().unwrap();
        export("<H1>T</H1>", &dir.path().join("a.md"), Kind::Markdown).unwrap();
        export("<H1>T</H1>", &dir.path().join("a.pdf"), Kind::Pdf).unwrap();
        assert_eq!(fs::read_to_string(dir.path().join("a.md")).unwrap(), "# T\n");
        assert!(fs::read(dir.path().join("a.pdf")).unwrap().starts_with(b"%PDF"));
        assert_eq!(files(dir.path()), ["a.md", "a.pdf"]);
    }

    #[test]
    fn word_and_opendocument_files_are_written_with_their_endings() {
        let dir = tempfile::tempdir().unwrap();
        export("x", &dir.path().join("a"), Kind::Docx).unwrap();
        export("x", &dir.path().join("b.ODT"), Kind::Odt).unwrap();
        assert_eq!(files(dir.path()), ["a.docx", "b.ODT"]);
        assert!(fs::read(dir.path().join("a.docx")).unwrap().starts_with(b"PK"));
        assert_eq!(target(Path::new("/x/a.docx"), Kind::Docx).unwrap(), Path::new("/x/a.docx"));
        assert_eq!(target(Path::new("/x/a.odt"), Kind::Docx).unwrap(), Path::new("/x/a.odt.docx"));
    }

    #[test]
    fn a_confirmed_name_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.MD");
        fs::write(&path, "old").unwrap();
        export("new", &path, Kind::Markdown).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
    }

    #[test]
    fn a_missing_ending_is_added_but_never_over_another_file() {
        let dir = tempfile::tempdir().unwrap();
        export("x", &dir.path().join("a"), Kind::Markdown).unwrap();
        assert_eq!(files(dir.path()), ["a.md"]);
        let problem = export("y", &dir.path().join("a"), Kind::Markdown).unwrap_err();
        assert_eq!(problem, "Couldn't export a.md. a.md already exists");
        assert_eq!(fs::read_to_string(dir.path().join("a.md")).unwrap(), "x\n");
    }

    #[test]
    fn a_failure_is_a_sentence_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let problem = export("x", &dir.path().join("no/such.pdf"), Kind::Pdf).unwrap_err();
        assert!(problem.starts_with("Couldn't export such.pdf. The disk reported a problem."), "{problem}");
        // A folder stands where the file would go.
        fs::create_dir(dir.path().join("b.md")).unwrap();
        assert!(export("x", &dir.path().join("b.md"), Kind::Markdown).is_err());
        assert_eq!(files(dir.path()), ["b.md"]);
    }
}
