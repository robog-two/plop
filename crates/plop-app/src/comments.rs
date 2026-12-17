//! Document comments: the data model, anchor adjustment and storage.
//! Pure logic with no window or platform code. Comments are kept in a text
//! file inside the document package (next to the text database and the
//! sources folder), so they travel with the document when it is moved or
//! saved elsewhere. Resolved comments are kept permanently.

use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Name of the comments file inside a document package.
pub const FILE: &str = "comments.txt";
const HEADER: &str = "plop-comments 1";

pub fn comments_file(package: &Path) -> PathBuf {
    package.join(FILE)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub body: String,
    /// Unix seconds.
    pub created: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    /// Byte range of the document text the comment is about. Empty when
    /// the commented text was deleted.
    pub anchor: Range<usize>,
    pub body: String,
    pub replies: Vec<Reply>,
    pub resolved: bool,
    /// Unix seconds. When it was resolved, if known: comments resolved
    /// before this was stored have none.
    pub resolved_at: Option<i64>,
    /// Unix seconds.
    pub created: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentSet {
    comments: Vec<Comment>,
    /// The next id to hand out. Never reused, even after a delete.
    next_id: u64,
}

impl CommentSet {
    pub fn new() -> Self {
        Self { comments: Vec::new(), next_id: 1 }
    }

    pub fn add(&mut self, anchor: Range<usize>, body: &str, now: i64) -> u64 {
        let id = self.next_id.max(1);
        self.next_id = id + 1;
        self.comments.push(Comment {
            id,
            anchor,
            body: body.to_string(),
            replies: Vec::new(),
            resolved: false,
            resolved_at: None,
            created: now,
        });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Comment> {
        self.comments.iter().find(|c| c.id == id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut Comment> {
        self.comments.iter_mut().find(|c| c.id == id)
    }

    /// Sets the text of a comment, for one that was added empty while its
    /// text was still being typed. Returns false when there is no such comment.
    pub fn set_body(&mut self, id: u64, body: &str) -> bool {
        match self.get_mut(id) {
            Some(c) => {
                c.body = body.to_string();
                true
            }
            None => false,
        }
    }

    /// Returns false when there is no such comment.
    pub fn reply(&mut self, id: u64, body: &str, now: i64) -> bool {
        match self.get_mut(id) {
            Some(c) => {
                c.replies.push(Reply { body: body.to_string(), created: now });
                true
            }
            None => false,
        }
    }

    /// Marks a comment resolved as of `now`. Returns false when there is no such comment.
    pub fn resolve(&mut self, id: u64, now: i64) -> bool {
        match self.get_mut(id) {
            Some(c) => {
                c.resolved = true;
                c.resolved_at = Some(now);
                true
            }
            None => false,
        }
    }

    /// Returns a comment to the open ones. Returns false when there is no such comment.
    pub fn reopen(&mut self, id: u64) -> bool {
        match self.get_mut(id) {
            Some(c) => {
                c.resolved = false;
                c.resolved_at = None;
                true
            }
            None => false,
        }
    }

    pub fn delete(&mut self, id: u64) -> bool {
        let before = self.comments.len();
        self.comments.retain(|c| c.id != id);
        self.comments.len() != before
    }

    pub fn len(&self) -> usize {
        self.comments.len()
    }

    pub fn is_empty(&self) -> bool {
        self.comments.is_empty()
    }

    /// Open comments, in the order they were added.
    pub fn active(&self) -> Vec<&Comment> {
        self.comments.iter().filter(|c| !c.resolved).collect()
    }

    /// Resolved comments, in the order they were added.
    pub fn resolved(&self) -> Vec<&Comment> {
        self.comments.iter().filter(|c| c.resolved).collect()
    }

    /// Resolved comments, the most recently resolved first. Ones with no
    /// stored time come last, the later added first.
    pub fn resolved_newest_first(&self) -> Vec<&Comment> {
        let mut list = self.resolved();
        list.sort_by_key(|c| std::cmp::Reverse((c.resolved_at, c.id)));
        list
    }

    /// The text ranges the open comments are about, for marking them in the
    /// document. Comments whose text is gone have nothing to mark.
    pub fn marks(&self) -> Vec<Range<usize>> {
        self.active().into_iter().filter(|c| !c.anchor.is_empty()).map(|c| c.anchor.clone()).collect()
    }

    /// The open comment the caret or selection `at` lies inside, for the
    /// keyboard commands. With several, the most recently created.
    pub fn at(&self, at: &Range<usize>) -> Option<u64> {
        self.active().into_iter().filter(|c| covers(&c.anchor, at)).max_by_key(|c| (c.created, c.id)).map(|c| c.id)
    }

    /// Resolves the open comments whose whole anchored text an edit (replacing
    /// `removed_len` bytes at `start`) removed or overwrote. Call it before
    /// `apply_edit`, while the anchors still describe the old text.
    pub fn resolve_deleted(&mut self, start: usize, removed_len: usize, now: i64) {
        for c in &mut self.comments {
            if !c.resolved && fully_removed(&c.anchor, start, removed_len) {
                c.resolved = true;
                c.resolved_at = Some(now);
            }
        }
    }

    /// Keeps anchors on their text after an edit that replaced `removed_len`
    /// bytes at `start` with `inserted_len` new bytes. Anchors after the edit
    /// shift, anchors around it grow or shrink, and an anchor whose text was
    /// fully deleted becomes an empty range at the edit point (kept).
    pub fn apply_edit(&mut self, start: usize, removed_len: usize, inserted_len: usize) {
        for c in &mut self.comments {
            c.anchor = adjust(&c.anchor, start, removed_len, inserted_len);
        }
    }
}

impl CommentSet {
    /// Keeps anchors on their text after the text in `src` moved to `to`
    /// (an offset in the text with `src` already cut out, as `drop_offset`
    /// gives). Nothing is resolved by a move.
    pub fn move_range(&mut self, src: &Range<usize>, to: usize) {
        for c in &mut self.comments {
            c.anchor = move_anchor(&c.anchor, src, to);
        }
    }
}

/// Where an anchor lies after the text in `src` moved to `to` (an offset in
/// the text with `src` cut out). An anchor inside the moved text goes with
/// it, text passed over shifts by the moved length, and an anchor that only
/// partly overlaps the source is cut and the rest adjusted, as for an edit.
pub fn move_anchor(anchor: &Range<usize>, src: &Range<usize>, to: usize) -> Range<usize> {
    let len = src.end - src.start;
    if !anchor.is_empty() && anchor.start >= src.start && anchor.end <= src.end {
        let s = to + (anchor.start - src.start);
        return s..s + (anchor.end - anchor.start);
    }
    let cut = adjust(anchor, src.start, len, 0);
    adjust(&cut, to, 0, len)
}

/// Whether an edit replacing `removed` bytes at `start` covers all of a
/// non-empty anchor.
pub fn fully_removed(anchor: &Range<usize>, start: usize, removed: usize) -> bool {
    !anchor.is_empty() && removed > 0 && anchor.start >= start && anchor.end <= start + removed
}

/// Whether a caret or selection lies inside an anchor, its ends included.
/// An anchor with no text holds nothing.
pub fn covers(anchor: &Range<usize>, at: &Range<usize>) -> bool {
    !anchor.is_empty() && anchor.start <= at.start && at.end <= anchor.end
}

/// Where an anchor lies after an edit that replaced `removed` bytes at
/// `start` with `inserted` new ones. Shared with the other things that sit on
/// the text, such as extracted bubbles.
pub fn adjust(anchor: &Range<usize>, start: usize, removed: usize, inserted: usize) -> Range<usize> {
    let end = start + removed;
    // The edit covers the whole anchored text: collapse to the edit point.
    if removed > 0 && anchor.start >= start && anchor.end <= end {
        return start..start;
    }
    // A position at the edit start moves with the new text only for an
    // anchor start (text typed before the anchor pushes it along), not for
    // an anchor end (typing right after the anchor does not extend it).
    let map_start = |p: usize| {
        if p < start {
            p
        } else if p >= end {
            p - removed + inserted
        } else {
            start
        }
    };
    let map_end = |p: usize| {
        if p <= start {
            p
        } else if p >= end {
            p - removed + inserted
        } else {
            start
        }
    };
    // An empty anchor stays empty and moves with the edit like a start.
    if anchor.start == anchor.end {
        let p = map_start(anchor.start);
        return p..p;
    }
    let (s, e) = (map_start(anchor.start), map_end(anchor.end));
    s..e.max(s)
}

/// Makes text safe to keep on one line of a package file.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out
}

/// Undoes `escape`.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// One line per comment or reply; replies follow their comment:
///   c <id> <start> <end> <resolved 0|1> <created> <body>
///   t <resolved at>      (optional, right after the comment it belongs to)
///   r <created> <body>
pub fn serialize(set: &CommentSet) -> String {
    let mut out = format!("{HEADER}\nnext {}\n", set.next_id.max(1));
    for c in &set.comments {
        out.push_str(&format!(
            "c {} {} {} {} {} {}\n",
            c.id,
            c.anchor.start,
            c.anchor.end,
            u8::from(c.resolved),
            c.created,
            escape(&c.body)
        ));
        if let Some(at) = c.resolved_at.filter(|_| c.resolved) {
            out.push_str(&format!("t {at}\n"));
        }
        for r in &c.replies {
            out.push_str(&format!("r {} {}\n", r.created, escape(&r.body)));
        }
    }
    out
}

/// Reads what `serialize` wrote. Unknown or damaged lines are skipped so one
/// bad line never loses the other comments. Returns None when the header is
/// missing.
pub fn parse(text: &str) -> Option<CommentSet> {
    let mut lines = text.lines();
    if lines.next()? != HEADER {
        return None;
    }
    let mut set = CommentSet::new();
    let mut next = 1;
    for line in lines {
        if let Some(rest) = line.strip_prefix("next ") {
            next = rest.trim().parse().unwrap_or(next);
        } else if let Some(rest) = line.strip_prefix("c ") {
            let mut parts = rest.splitn(6, ' ');
            let id = parts.next().and_then(|p| p.parse::<u64>().ok());
            let start = parts.next().and_then(|p| p.parse::<usize>().ok());
            let end = parts.next().and_then(|p| p.parse::<usize>().ok());
            let resolved = parts.next().map(|p| p == "1");
            let created = parts.next().and_then(|p| p.parse::<i64>().ok());
            let body = parts.next().map(unescape);
            if let (Some(id), Some(start), Some(end), Some(resolved), Some(created), Some(body)) =
                (id, start, end, resolved, created, body)
            {
                set.comments.push(Comment {
                    id,
                    anchor: start..end.max(start),
                    body,
                    replies: Vec::new(),
                    resolved,
                    resolved_at: None,
                    created,
                });
            }
        } else if let Some(rest) = line.strip_prefix("t ") {
            if let (Ok(at), Some(last)) = (rest.trim().parse::<i64>(), set.comments.last_mut()) {
                if last.resolved {
                    last.resolved_at = Some(at);
                }
            }
        } else if let Some(rest) = line.strip_prefix("r ") {
            let mut parts = rest.splitn(2, ' ');
            let created = parts.next().and_then(|p| p.parse::<i64>().ok());
            let body = parts.next().map(unescape);
            if let (Some(created), Some(body), Some(last)) = (created, body, set.comments.last_mut()) {
                last.replies.push(Reply { body, created });
            }
        }
    }
    // Never hand out an id that is already in use.
    let highest = set.comments.iter().map(|c| c.id).max().unwrap_or(0);
    set.next_id = next.max(highest + 1);
    Some(set)
}

/// Loads the comments of a package. A missing or unreadable file is an empty set.
pub fn load(package: &Path) -> CommentSet {
    fs::read_to_string(comments_file(package))
        .ok()
        .and_then(|text| parse(&text))
        .unwrap_or_else(CommentSet::new)
}

/// Writes the comments next to the document, replacing the file in one step.
pub fn save(package: &Path, set: &CommentSet) -> io::Result<()> {
    let target = comments_file(package);
    let temp = package.join(format!("{FILE}.{}.new", std::process::id()));
    {
        use io::Write;
        let mut f = fs::File::create(&temp)?;
        f.write_all(serialize(set).as_bytes())?;
        f.sync_all()?;
    }
    fs::rename(temp, target)
}

/// A short quote of the text a comment is about: whitespace runs become one
/// space and the result is cut to `max` characters, with an ellipsis only
/// when something was cut. Empty when the text has no visible characters.
pub fn quote(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    let cut: String = flat.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// The paragraph (line) of `text` that holds byte `offset`.
pub fn row_of(text: &str, offset: usize) -> usize {
    let end = offset.min(text.len());
    text.as_bytes()[..end].iter().filter(|b| **b == b'\n').count()
}

/// The one edit that turns `old` into `new`, as (start, removed bytes,
/// inserted bytes), found from the text both share at the front and the back.
/// Equal texts give no change.
pub fn edit_between(old: &str, new: &str) -> (usize, usize, usize) {
    let front: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
    let room = old.len().min(new.len()) - front;
    let back: usize = old[front..]
        .chars()
        .rev()
        .zip(new[front..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum::<usize>()
        .min(room);
    (front, old.len() - front - back, new.len() - front - back)
}

#[cfg(test)]
mod tests {
    fn set_with(anchors: &[Range<usize>]) -> CommentSet {
        let mut set = CommentSet::new();
        for (i, a) in anchors.iter().enumerate() {
            set.add(a.clone(), "c", i as i64);
        }
        set
    }

    fn anchors(set: &CommentSet) -> Vec<Range<usize>> {
        set.active().into_iter().map(|c| c.anchor.clone()).collect()
    }

    #[test]
    fn moving_text_forward_takes_its_comments_along() {
        // "abc def ghi": move "abc " (0..4) to the end (drop at 11, so 7 once cut).
        let mut set = set_with(&[0..3, 4..7, 8..11, 2..5]);
        set.move_range(&(0..4), 7);
        assert_eq!(anchors(&set), vec![7..10, 0..3, 4..7, 0..1]);
        assert!(set.active().len() == 4);
    }

    #[test]
    fn moving_text_back_shifts_the_passed_over_comments() {
        // Move "ghi" (8..11) to the start.
        let mut set = set_with(&[8..11, 0..3, 4..7, 9..10]);
        set.move_range(&(8..11), 0);
        assert_eq!(anchors(&set), vec![0..3, 3..6, 7..10, 1..2]);
    }

    #[test]
    fn a_comment_beyond_the_move_stays_and_none_is_resolved() {
        let mut set = set_with(&[12..15, 0..2]);
        set.move_range(&(0..4), 7);
        assert_eq!(anchors(&set), vec![12..15, 7..9]);
        assert_eq!(set.active().len(), 2);
    }

    #[test]
    fn a_move_counts_bytes_of_multibyte_text() {
        // "h\u{e9}llo w\u{f6}rld": move "h\u{e9}llo " (0..7) after "w\u{f6}rld".
        let mut set = set_with(&[1..4, 7..13]);
        set.move_range(&(0..7), 6);
        assert_eq!(anchors(&set), vec![7..10, 0..6]);
    }

    #[test]
    fn a_comment_straddling_the_source_is_cut_as_an_edit_would() {
        let mut set = set_with(&[2..6]);
        set.move_range(&(4..8), 0);
        let cut = adjust(&(2..6), 4, 4, 0);
        assert_eq!(anchors(&set), vec![adjust(&cut, 0, 0, 4)]);
        assert_eq!(set.active().len(), 1);
    }

    #[test]
    fn marks_are_the_open_anchors_with_text() {
        let mut set = CommentSet::new();
        set.add(2..5, "a", 1);
        let gone = set.add(6..9, "b", 2);
        set.add(7..7, "c", 3);
        set.add(1..3, "d", 4);
        set.resolve(gone, 9);
        assert_eq!(set.marks(), vec![2..5, 1..3]);
    }

    #[test]
    fn a_caret_is_inside_an_anchor_up_to_both_ends() {
        assert!(covers(&(2..5), &(2..2)));
        assert!(covers(&(2..5), &(5..5)));
        assert!(covers(&(2..5), &(3..4)));
        assert!(covers(&(2..5), &(2..5)));
        assert!(!covers(&(2..5), &(1..1)));
        assert!(!covers(&(2..5), &(6..6)));
        assert!(!covers(&(2..5), &(4..6)));
        assert!(!covers(&(3..3), &(3..3)));
    }

    #[test]
    fn at_picks_the_newest_open_comment_around_the_caret() {
        let mut set = CommentSet::new();
        let old = set.add(0..10, "old", 100);
        let new = set.add(2..6, "new", 200);
        set.add(8..10, "elsewhere", 300);
        assert_eq!(set.at(&(3..3)), Some(new));
        assert_eq!(set.at(&(7..7)), Some(old));
        set.resolve(new, 400);
        assert_eq!(set.at(&(3..3)), Some(old));
        assert_eq!(set.at(&(11..11)), None);
    }

    #[test]
    fn at_breaks_a_tie_in_time_by_the_later_id() {
        let mut set = CommentSet::new();
        set.add(0..4, "a", 5);
        let b = set.add(0..4, "b", 5);
        assert_eq!(set.at(&(1..2)), Some(b));
    }

    use super::*;

    #[test]
    fn add_gives_increasing_ids_that_are_never_reused() {
        let mut s = CommentSet::new();
        let a = s.add(0..3, "one", 10);
        let b = s.add(4..6, "two", 11);
        assert!(b > a);
        assert!(s.delete(b));
        let c = s.add(0..1, "three", 12);
        assert!(c > b);
        assert!(!s.delete(99));
    }

    #[test]
    fn replies_attach_to_their_comment() {
        let mut s = CommentSet::new();
        let a = s.add(0..3, "q", 1);
        assert!(s.reply(a, "answer", 2));
        assert!(!s.reply(77, "lost", 3));
        assert_eq!(s.get(a).unwrap().replies, vec![Reply { body: "answer".into(), created: 2 }]);
    }

    #[test]
    fn the_text_of_a_comment_can_be_set_after_it_was_added() {
        let mut s = CommentSet::new();
        let a = s.add(0..3, "", 1);
        assert!(s.set_body(a, "typed"));
        assert_eq!(s.get(a).unwrap().body, "typed");
        assert!(!s.set_body(9, "lost"));
    }

    #[test]
    fn deleting_or_overwriting_the_whole_anchor_resolves_the_comment() {
        let mut s = CommentSet::new();
        let full = s.add(4..8, "a", 1);
        let part = s.add(10..14, "b", 2);
        let empty = s.add(6..6, "c", 3);
        let done = s.add(4..8, "d", 4);
        s.resolve(done, 5);
        // Delete 3..9 (covers 4..8), or paste over it: same removed range.
        s.resolve_deleted(3, 6, 99);
        assert!(s.get(full).unwrap().resolved);
        assert_eq!(s.get(full).unwrap().resolved_at, Some(99));
        assert!(!s.get(part).unwrap().resolved);
        assert!(!s.get(empty).unwrap().resolved);
        assert_eq!(s.get(done).unwrap().resolved_at, Some(5));
        // Partial removal, and pure insertion, change nothing.
        s.resolve_deleted(12, 5, 99);
        s.resolve_deleted(11, 0, 99);
        assert!(!s.get(part).unwrap().resolved);
        assert!(fully_removed(&(2..5), 2, 3));
        assert!(!fully_removed(&(2..5), 3, 2));
    }

    #[test]
    fn resolve_and_reopen_move_between_views_and_keep_the_comment() {
        let mut s = CommentSet::new();
        let a = s.add(0..3, "q", 1);
        let b = s.add(5..8, "r", 2);
        assert!(s.resolve(a, 5));
        assert_eq!(s.active().iter().map(|c| c.id).collect::<Vec<_>>(), vec![b]);
        assert_eq!(s.resolved().iter().map(|c| c.id).collect::<Vec<_>>(), vec![a]);
        assert!(s.reopen(a));
        assert_eq!(s.active().len(), 2);
        assert!(s.resolved().is_empty());
    }

    #[test]
    fn resolving_stores_when_and_reopening_clears_it() {
        let mut s = CommentSet::new();
        let a = s.add(0..3, "q", 1);
        assert_eq!(s.get(a).unwrap().resolved_at, None);
        assert!(s.resolve(a, 40));
        assert_eq!(s.get(a).unwrap().resolved_at, Some(40));
        assert!(!s.resolve(9, 41));
        assert!(s.reopen(a));
        assert_eq!(s.get(a).unwrap().resolved_at, None);
        assert!(!s.reopen(9));
    }

    #[test]
    fn resolved_comments_come_newest_first_with_untimed_ones_last() {
        let mut s = CommentSet::new();
        let a = s.add(0..1, "a", 1);
        let b = s.add(0..1, "b", 2);
        let c = s.add(0..1, "c", 3);
        let d = s.add(0..1, "d", 4);
        s.resolve(b, 50);
        s.resolve(a, 90);
        s.resolve(c, 70);
        // Resolved in an older version, with no time stored.
        s.comments[3].resolved = true;
        let ids: Vec<_> = s.resolved_newest_first().iter().map(|x| x.id).collect();
        assert_eq!(ids, vec![a, c, b, d]);
    }

    #[test]
    fn the_resolved_time_survives_saving_and_old_files_still_load() {
        let mut s = CommentSet::new();
        let a = s.add(0..3, "q", 1);
        s.reply(a, "r", 2);
        s.resolve(a, 77);
        let text = serialize(&s);
        assert!(text.contains("\nt 77\n"));
        assert_eq!(parse(&text).unwrap(), s);
        // A file written before the time was stored: resolved, no time.
        let old = format!("{HEADER}\nnext 3\nc 1 0 3 1 5 old\nr 6 reply\nc 2 0 1 0 5 open\n");
        let back = parse(&old).unwrap();
        assert!(back.get(1).unwrap().resolved);
        assert_eq!(back.get(1).unwrap().resolved_at, None);
        assert_eq!(back.get(1).unwrap().replies.len(), 1);
        // A time line on an open comment, or with no comment, is ignored.
        let odd = format!("{HEADER}\nt 9\nc 1 0 1 0 5 x\nt 9\n");
        assert_eq!(parse(&odd).unwrap().get(1).unwrap().resolved_at, None);
        // Reopening drops the time from the file too.
        let mut s = back;
        s.resolve(2, 9);
        s.reopen(2);
        assert!(!serialize(&s).contains("t 9"));
    }

    #[test]
    fn a_quote_is_cut_with_an_ellipsis_only_when_needed() {
        assert_eq!(quote("short words", 20), "short words");
        assert_eq!(quote("exactly ten", 11), "exactly ten");
        assert_eq!(quote("  two\n\nlines\there  ", 40), "two lines here");
        assert_eq!(quote("one two three four", 10), "one two t\u{2026}");
        assert_eq!(quote("abcdefghij", 5), "abcd\u{2026}");
        assert_eq!(quote("  \n ", 5), "");
        assert_eq!(quote("\u{e9}\u{e9}\u{e9}\u{e9}", 3), "\u{e9}\u{e9}\u{2026}");
    }

    fn one(range: Range<usize>) -> CommentSet {
        let mut s = CommentSet::new();
        s.add(range, "x", 0);
        s
    }

    fn anchor(s: &CommentSet) -> Range<usize> {
        s.comments[0].anchor.clone()
    }

    #[test]
    fn an_edit_before_the_anchor_shifts_it() {
        let mut s = one(10..15);
        s.apply_edit(2, 0, 4);
        assert_eq!(anchor(&s), 14..19);
        s.apply_edit(0, 3, 0);
        assert_eq!(anchor(&s), 11..16);
        // Typing right at the anchor start pushes it along.
        s.apply_edit(11, 0, 2);
        assert_eq!(anchor(&s), 13..18);
    }

    #[test]
    fn an_edit_after_the_anchor_leaves_it_alone() {
        let mut s = one(10..15);
        s.apply_edit(15, 0, 5);
        assert_eq!(anchor(&s), 10..15);
        s.apply_edit(20, 3, 1);
        assert_eq!(anchor(&s), 10..15);
    }

    #[test]
    fn an_edit_inside_the_anchor_grows_or_shrinks_it() {
        let mut s = one(10..20);
        s.apply_edit(12, 0, 3);
        assert_eq!(anchor(&s), 10..23);
        s.apply_edit(12, 5, 0);
        assert_eq!(anchor(&s), 10..18);
        // Overlapping the start trims the front.
        s.apply_edit(8, 4, 0);
        assert_eq!(anchor(&s), 8..14);
        // Overlapping the end trims the back.
        s.apply_edit(12, 6, 0);
        assert_eq!(anchor(&s), 8..12);
    }

    #[test]
    fn deleting_the_whole_anchor_keeps_an_empty_comment() {
        let mut s = one(10..15);
        s.apply_edit(8, 10, 0);
        assert_eq!(anchor(&s), 8..8);
        assert_eq!(s.len(), 1);
        // Replacing exactly the anchored text also collapses it.
        let mut s = one(10..15);
        s.apply_edit(10, 5, 2);
        assert_eq!(anchor(&s), 10..10);
    }

    #[test]
    fn an_empty_anchor_stays_empty_and_moves_with_an_insertion() {
        let mut s = one(8..8);
        s.apply_edit(8, 0, 3);
        assert_eq!(anchor(&s), 11..11);
        s.apply_edit(20, 0, 3);
        assert_eq!(anchor(&s), 11..11);
        s.apply_edit(0, 0, 1);
        assert_eq!(anchor(&s), 12..12);
    }

    #[test]
    fn no_edit_ever_inverts_an_anchor() {
        for len in 0..6usize {
            for a in 0..=len {
                for b in a..=len {
                    for start in 0..=len {
                        for removed in 0..=(len - start) {
                            for inserted in 0..4 {
                                let mut s = one(a..b);
                                s.apply_edit(start, removed, inserted);
                                let r = anchor(&s);
                                assert!(r.start <= r.end, "{a}..{b} edit({start},{removed},{inserted}) -> {r:?}");
                                if a == b {
                                    assert!(r.start == r.end);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn serialization_round_trips_with_awkward_text() {
        let mut s = CommentSet::new();
        let a = s.add(3..9, "line one\nline two \\ back\r\nslash", 100);
        s.add(0..0, "", 101);
        s.reply(a, "reply\nwith lines", 102);
        s.reply(a, "", 103);
        s.resolve(a, 150);
        let text = serialize(&s);
        let back = parse(&text).unwrap();
        assert_eq!(back, s);
        assert!(parse("nonsense").is_none());
    }

    #[test]
    fn a_damaged_line_is_skipped_and_ids_stay_fresh() {
        let text = format!("{HEADER}\nnext 1\nc 4 0 2 0 5 ok\nc broken\nr 6 reply\n");
        let mut s = parse(&text).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s.get(4).unwrap().replies.len(), 1);
        assert!(s.add(0..1, "n", 0) > 4);
    }

    #[test]
    fn comments_persist_in_the_package_including_after_resolve() {
        let dir = std::env::temp_dir().join(format!("plop-comments-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(load(&dir).is_empty());
        let mut s = CommentSet::new();
        let a = s.add(1..4, "keep me", 7);
        save(&dir, &s).unwrap();
        s.resolve(a, 8);
        save(&dir, &s).unwrap();
        let back = load(&dir);
        assert_eq!(back, s);
        assert_eq!(back.resolved().len(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_position_belongs_to_the_line_it_is_on() {
        let text = "ab\ncd\n\nef";
        assert_eq!(row_of(text, 0), 0);
        assert_eq!(row_of(text, 2), 0);
        assert_eq!(row_of(text, 3), 1);
        assert_eq!(row_of(text, 7), 3);
        assert_eq!(row_of(text, 999), 3);
    }

    #[test]
    fn the_edit_between_two_texts_is_found_from_what_they_share() {
        assert_eq!(edit_between("abc", "abc"), (3, 0, 0));
        assert_eq!(edit_between("abcdef", "abXXdef"), (2, 1, 2));
        assert_eq!(edit_between("abc", "abcd"), (3, 0, 1));
        assert_eq!(edit_between("abcd", "ad"), (1, 2, 0));
        assert_eq!(edit_between("", "xy"), (0, 0, 2));
        // Repeated letters do not make the front and back overlap.
        assert_eq!(edit_between("aa", "aaa"), (2, 0, 1));
        assert_eq!(edit_between("aaa", "aa"), (2, 1, 0));
        // Multi-byte characters stay whole.
        assert_eq!(edit_between("a\u{e9}b", "a\u{e8}b"), (1, 2, 2));
    }

    #[test]
    fn an_edit_found_between_texts_keeps_an_anchor_on_its_words() {
        let (old, new) = ("one two three", "one big two three");
        let mut s = CommentSet::new();
        s.add(4..7, "x", 0);
        let (start, removed, inserted) = edit_between(old, new);
        s.apply_edit(start, removed, inserted);
        let c = &s.active()[0].anchor;
        assert_eq!(&new[c.clone()], "two");
    }
}
