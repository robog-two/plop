//! Extracted bubbles: text the writer took out of the document to keep at
//! the side as a guiding idea. Pure logic with no window or platform code.
//! Each one remembers the spot in the text where it was taken from, which
//! follows edits the way a comment's anchor does. They are kept in a text file
//! inside the document package, next to the comments. A dismissed bubble
//! only stops showing in the margin: it stays in the package.

use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::comments::{adjust, escape, unescape};

/// Name of the file inside a document package.
pub const FILE: &str = "bubbles.txt";
const HEADER: &str = "plop-bubbles 1";

pub fn bubbles_file(package: &Path) -> PathBuf {
    package.join(FILE)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bubbled {
    pub id: u64,
    /// Where the text was taken out of the visible text: an empty range at
    /// that spot, kept there as the text around it is edited.
    pub anchor: Range<usize>,
    pub text: String,
    /// Unix seconds.
    pub created: i64,
    pub dismissed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BubbledSet {
    items: Vec<Bubbled>,
    /// The next id to hand out. Never reused.
    next_id: u64,
}

impl BubbledSet {
    pub fn new() -> Self {
        Self { items: Vec::new(), next_id: 1 }
    }

    pub fn add(&mut self, anchor: Range<usize>, text: &str, now: i64) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.items.push(Bubbled { id, anchor, text: text.to_string(), created: now, dismissed: false });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Bubbled> {
        self.items.iter().find(|b| b.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Bubbled> {
        self.items.iter_mut().find(|b| b.id == id)
    }

    /// Stops a bubble showing. It is kept. Returns false when there is no such bubble.
    pub fn dismiss(&mut self, id: u64) -> bool {
        match self.get_mut(id) {
            Some(b) => {
                b.dismissed = true;
                true
            }
            None => false,
        }
    }

    /// Shows a dismissed bubble again. Returns false when there is no such bubble.
    pub fn restore(&mut self, id: u64) -> bool {
        match self.get_mut(id) {
            Some(b) => {
                b.dismissed = false;
                true
            }
            None => false,
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The bubbles that show, in the order they were made.
    pub fn active(&self) -> Vec<&Bubbled> {
        self.items.iter().filter(|b| !b.dismissed).collect()
    }

    /// The dismissed bubbles, in the order they were made.
    pub fn dismissed(&self) -> Vec<&Bubbled> {
        self.items.iter().filter(|b| b.dismissed).collect()
    }

    /// Every bubble, shown or dismissed, the newest first. Bubbles made in the
    /// same second come latest id first.
    pub fn newest_first(&self) -> Vec<&Bubbled> {
        let mut all: Vec<&Bubbled> = self.items.iter().collect();
        all.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
        all
    }

    /// Keeps every spot in place after an edit that replaced `removed_len`
    /// bytes at `start` with `inserted_len` new bytes, as comments do.
    pub fn apply_edit(&mut self, start: usize, removed_len: usize, inserted_len: usize) {
        for b in &mut self.items {
            b.anchor = adjust(&b.anchor, start, removed_len, inserted_len);
        }
    }

    /// Keeps every spot on its text after the text in `src` moved to `to`.
    pub fn move_range(&mut self, src: &std::ops::Range<usize>, to: usize) {
        for b in &mut self.items {
            b.anchor = crate::comments::move_anchor(&b.anchor, src, to);
        }
    }
}

/// One line per bubble:
///   b <id> <start> <end> <dismissed 0|1> <created> <text>
pub fn serialize(set: &BubbledSet) -> String {
    let mut out = format!("{HEADER}\nnext {}\n", set.next_id.max(1));
    for b in &set.items {
        out.push_str(&format!(
            "b {} {} {} {} {} {}\n",
            b.id,
            b.anchor.start,
            b.anchor.end,
            u8::from(b.dismissed),
            b.created,
            escape(&b.text)
        ));
    }
    out
}

/// Reads what `serialize` wrote. Unknown or damaged lines are skipped so one
/// bad line never loses the other bubbles. Returns None when the header is missing.
pub fn parse(text: &str) -> Option<BubbledSet> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut set = BubbledSet::new();
    let mut next = 1;
    for line in lines {
        if let Some(rest) = line.strip_prefix("next ") {
            next = rest.trim().parse().unwrap_or(next);
        } else if let Some(rest) = line.strip_prefix("b ") {
            let mut parts = rest.splitn(6, ' ');
            let id = parts.next().and_then(|p| p.parse::<u64>().ok());
            let start = parts.next().and_then(|p| p.parse::<usize>().ok());
            let end = parts.next().and_then(|p| p.parse::<usize>().ok());
            let dismissed = parts.next().map(|p| p == "1");
            let created = parts.next().and_then(|p| p.parse::<i64>().ok());
            let body = parts.next().map(unescape);
            if let (Some(id), Some(start), Some(end), Some(dismissed), Some(created), Some(text)) =
                (id, start, end, dismissed, created, body)
            {
                set.items.push(Bubbled { id, anchor: start..end.max(start), text, created, dismissed });
            }
        }
    }
    // Never hand out an id that is already in use.
    let highest = set.items.iter().map(|b| b.id).max().unwrap_or(0);
    set.next_id = next.max(highest + 1);
    Some(set)
}

/// Loads the bubbles of a package. A missing or unreadable file is an empty set.
pub fn load(package: &Path) -> BubbledSet {
    fs::read_to_string(bubbles_file(package))
        .ok()
        .and_then(|text| parse(&text))
        .unwrap_or_else(BubbledSet::new)
}

/// Writes the bubbles next to the document, replacing the file in one step.
pub fn save(package: &Path, set: &BubbledSet) -> io::Result<()> {
    let target = bubbles_file(package);
    let temp = package.join(format!("{FILE}.{}.new", std::process::id()));
    {
        use io::Write;
        let mut f = fs::File::create(&temp)?;
        f.write_all(serialize(set).as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(&temp, target).inspect_err(|_| {
        // A failed save leaves no temporary file in the package.
        fs::remove_file(&temp).ok();
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_gives_each_bubble_its_own_id_and_keeps_the_order() {
        let mut set = BubbledSet::new();
        assert!(set.is_empty());
        let a = set.add(3..3, "first", 10);
        let b = set.add(9..9, "second", 11);
        assert_ne!(a, b);
        assert_eq!(set.len(), 2);
        assert_eq!(set.get(a).unwrap().text, "first");
        assert_eq!(set.active().iter().map(|x| x.id).collect::<Vec<_>>(), vec![a, b]);
        assert!(!set.get(a).unwrap().dismissed);
    }

    #[test]
    fn a_dismissed_bubble_is_kept_but_not_active_and_can_be_restored() {
        let mut set = BubbledSet::new();
        let a = set.add(0..0, "a", 1);
        let b = set.add(5..5, "b", 2);
        assert!(set.dismiss(a));
        assert_eq!(set.len(), 2);
        assert_eq!(set.active().iter().map(|x| x.id).collect::<Vec<_>>(), vec![b]);
        assert_eq!(set.dismissed().iter().map(|x| x.id).collect::<Vec<_>>(), vec![a]);
        assert!(set.restore(a));
        assert_eq!(set.active().len(), 2);
        assert!(!set.dismiss(99) && !set.restore(99));
    }

    #[test]
    fn the_whole_list_is_newest_first_with_dismissed_ones_in_place() {
        let mut set = BubbledSet::new();
        let a = set.add(0..0, "a", 10);
        let b = set.add(1..1, "b", 30);
        let c = set.add(2..2, "c", 30);
        let d = set.add(3..3, "d", 20);
        set.dismiss(b);
        set.dismiss(d);
        let ids: Vec<_> = set.newest_first().iter().map(|x| x.id).collect();
        assert_eq!(ids, vec![c, b, d, a]);
        assert!(BubbledSet::new().newest_first().is_empty());
    }

    #[test]
    fn ids_are_not_reused_after_a_round_trip() {
        let mut set = BubbledSet::new();
        set.add(0..0, "a", 1);
        let loaded = parse(&serialize(&set)).unwrap();
        let mut again = loaded;
        let id = again.add(1..1, "b", 2);
        assert_eq!(id, 2);
    }

    #[test]
    fn spots_after_an_edit_move_and_spots_before_it_stay() {
        let mut set = BubbledSet::new();
        let before = set.add(2..2, "before", 1);
        let after = set.add(10..10, "after", 1);
        set.apply_edit(5, 0, 4);
        assert_eq!(set.get(before).unwrap().anchor, 2..2);
        assert_eq!(set.get(after).unwrap().anchor, 14..14);
        set.apply_edit(0, 3, 0);
        assert_eq!(set.get(before).unwrap().anchor, 0..0);
        assert_eq!(set.get(after).unwrap().anchor, 11..11);
    }

    #[test]
    fn a_spot_inside_deleted_text_collapses_to_the_edit_point() {
        let mut set = BubbledSet::new();
        let id = set.add(6..6, "x", 1);
        set.apply_edit(4, 5, 0);
        assert_eq!(set.get(id).unwrap().anchor, 4..4);
    }

    #[test]
    fn text_typed_at_the_spot_pushes_it_along_like_a_comment_start() {
        let mut set = BubbledSet::new();
        let id = set.add(7..7, "x", 1);
        set.apply_edit(7, 0, 3);
        assert_eq!(set.get(id).unwrap().anchor, 10..10);
    }

    #[test]
    fn a_round_trip_keeps_everything_including_dismissed_ones() {
        let mut set = BubbledSet::new();
        set.add(4..4, "keep it short", 100);
        let b = set.add(9..12, "second", 200);
        set.dismiss(b);
        let loaded = parse(&serialize(&set)).unwrap();
        assert_eq!(loaded, set);
    }

    #[test]
    fn awkward_characters_survive_a_round_trip() {
        let mut set = BubbledSet::new();
        for text in ["two\nlines\r\nhere", "back\\slash and \\n literal", "tabs\tand  double  spaces", "caf\u{e9} \u{1f600} \u{4e2d}\u{6587}", "b 1 2 3 0 4 not a line", "", " leading and trailing "] {
            set.add(1..1, text, 5);
        }
        let text = serialize(&set);
        // Every bubble is one line, whatever it holds.
        assert_eq!(text.lines().count(), 2 + 7);
        assert_eq!(parse(&text).unwrap(), set);
    }

    #[test]
    fn a_missing_header_is_not_a_file_of_ours() {
        assert!(parse("b 1 0 0 0 5 hello\n").is_none());
        assert!(parse("").is_none());
    }

    #[test]
    fn damaged_lines_are_skipped_and_the_rest_is_kept() {
        let text = format!("{HEADER}\nnext 2\nb 1 3 3 0 7 good\nb x y\nnonsense\nb 5 4 4 1 8 also good\n");
        let set = parse(&text).unwrap();
        assert_eq!(set.len(), 2);
        assert_eq!(set.get(5).unwrap().text, "also good");
        assert!(set.get(5).unwrap().dismissed);
        // The next id is past every id in use, whatever "next" said.
        let mut set = set;
        assert_eq!(set.add(0..0, "n", 1), 6);
    }

    #[test]
    fn an_inverted_anchor_is_repaired() {
        let set = parse(&format!("{HEADER}\nnext 2\nb 1 9 3 0 1 x\n")).unwrap();
        assert_eq!(set.get(1).unwrap().anchor, 9..9);
    }

    #[test]
    fn saving_and_loading_use_the_package_folder() {
        let dir = std::env::temp_dir().join(format!("plop-bubbled-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).is_empty(), "a missing file is an empty set");
        let mut set = BubbledSet::new();
        let id = set.add(2..2, "kept", 3);
        set.dismiss(id);
        save(&dir, &set).unwrap();
        assert!(bubbles_file(&dir).ends_with("bubbles.txt"));
        assert_eq!(load(&dir), set);
        // Saving again replaces the file and leaves no temporary file behind.
        set.restore(id);
        save(&dir, &set).unwrap();
        assert_eq!(load(&dir), set);
        let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["bubbles.txt".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_save_leaves_no_temporary_file_behind() {
        let dir = std::env::temp_dir().join(format!("plop-bubbled-fail-{}", std::process::id()));
        fs::create_dir_all(bubbles_file(&dir)).unwrap();
        let mut set = BubbledSet::new();
        set.add(0..0, "x", 1);
        assert!(save(&dir, &set).is_err());
        let names: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["bubbles.txt".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_damaged_file_loads_as_an_empty_set() {
        let dir = std::env::temp_dir().join(format!("plop-bubbled-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(bubbles_file(&dir), "garbage").unwrap();
        assert!(load(&dir).is_empty());
        fs::remove_dir_all(&dir).ok();
    }
}
