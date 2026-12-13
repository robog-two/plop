//! Turning the lines that text recognition found, each with its place on the
//! page, into the text of the page for `pdftext`: lines in reading order, one
//! to a row, with a blank line where a paragraph seems to start.
//!
//! The writing may run in any direction, since the corners of each line say
//! which way it goes. Columns are followed when a clear gap separates them.
//! Tables, text set around pictures and notes in the margin are not sorted
//! out. Pure work, so it is easy to test.

/// One recognised line. The corners are of the line as it is read, in pixels,
/// with y growing downwards.
#[derive(Clone, Debug)]
pub struct OcrLine {
    pub text: String,
    pub top_left: (f64, f64),
    pub top_right: (f64, f64),
    pub bottom_left: (f64, f64),
}

/// A line turned upright.
struct Boxed<'a> {
    text: &'a str,
    left: f64,
    right: f64,
    top: f64,
    bottom: f64,
}

impl Boxed<'_> {
    fn middle(&self) -> f64 {
        (self.top + self.bottom) / 2.0
    }
}

/// Columns are split at most this many times over.
const MAX_SPLITS: usize = 2;
/// A column has at least this many lines.
const MIN_COLUMN_LINES: usize = 3;

fn median(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The boxes as they would be with the writing level and left to right.
fn upright(lines: &[OcrLine]) -> Vec<Boxed<'_>> {
    // Longer lines say more about the direction, so their vectors are added.
    let (dx, dy) = lines
        .iter()
        .fold((0.0, 0.0), |(x, y), l| (x + l.top_right.0 - l.top_left.0, y + l.top_right.1 - l.top_left.1));
    let (sin, cos) = (-f64::atan2(dy, dx)).sin_cos();
    let turn = |(x, y): (f64, f64)| (x * cos - y * sin, x * sin + y * cos);
    lines
        .iter()
        .map(|l| {
            let (a, b, c) = (turn(l.top_left), turn(l.top_right), turn(l.bottom_left));
            let d = (b.0 + c.0 - a.0, b.1 + c.1 - a.1);
            let xs = [a.0, b.0, c.0, d.0];
            let ys = [a.1, b.1, c.1, d.1];
            Boxed {
                text: l.text.trim(),
                left: xs.into_iter().fold(f64::MAX, f64::min),
                right: xs.into_iter().fold(f64::MIN, f64::max),
                top: ys.into_iter().fold(f64::MAX, f64::min),
                bottom: ys.into_iter().fold(f64::MIN, f64::max),
            }
        })
        .filter(|b| !b.text.is_empty())
        .collect()
}

/// Where to cut these lines into a left and a right column, if they are two.
fn gutter(lines: &[Boxed]) -> Option<f64> {
    let left = lines.iter().map(|l| l.left).fold(f64::MAX, f64::min);
    let right = lines.iter().map(|l| l.right).fold(f64::MIN, f64::max);
    let width = right - left;
    let height = median(lines.iter().map(|l| l.bottom - l.top).collect());
    // The right edges of lines, between which a gap could open.
    let mut cuts: Vec<f64> =
        lines.iter().map(|l| l.right + 1.0).filter(|&x| x > left + width * 0.25 && x < left + width * 0.75).collect();
    cuts.sort_by(f64::total_cmp);
    let spanning = |x: f64| lines.iter().filter(|l| l.left < x && l.right > x).count();
    let fits = |x: f64| {
        let before: Vec<&Boxed> = lines.iter().filter(|l| l.right <= x).collect();
        let after: Vec<&Boxed> = lines.iter().filter(|l| l.left >= x).collect();
        if before.len() < MIN_COLUMN_LINES || after.len() < MIN_COLUMN_LINES || spanning(x) * 4 > lines.len() {
            return false;
        }
        // Narrow pieces are cells of a table or labels, not columns of text.
        let wide = |side: &[&Boxed]| median(side.iter().map(|l| l.right - l.left).collect()) >= width * 0.25;
        let top = |side: &[&Boxed]| side.iter().map(|l| l.top).fold(f64::MAX, f64::min);
        let bottom = |side: &[&Boxed]| side.iter().map(|l| l.bottom).fold(f64::MIN, f64::max);
        let beside = bottom(&before).min(bottom(&after)) - top(&before).max(top(&after));
        wide(&before) && wide(&after) && beside > height * 2.0
    };
    cuts.into_iter().filter(|&x| fits(x)).min_by_key(|&x| spanning(x))
}

/// Puts the lines in reading order, as rows. Lines on one level are one row.
fn order(mut lines: Vec<Boxed>, splits: usize, out: &mut Vec<Row>) {
    lines.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    let cut = if splits < MAX_SPLITS { gutter(&lines) } else { None };
    let Some(x) = cut else { return rows(lines, out) };
    // A line across both columns, such as a heading, ends what is above it.
    let (mut before, mut after, mut across) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        if line.left < x && line.right > x {
            if !before.is_empty() || !after.is_empty() {
                order(std::mem::take(&mut before), splits + 1, out);
                order(std::mem::take(&mut after), splits + 1, out);
            }
            across.push(line);
        } else {
            if !across.is_empty() {
                rows(std::mem::take(&mut across), out);
            }
            if line.right <= x {
                before.push(line);
            } else {
                after.push(line);
            }
        }
    }
    rows(across, out);
    order(before, splits + 1, out);
    order(after, splits + 1, out);
}

struct Row {
    text: String,
    left: f64,
    top: f64,
    bottom: f64,
    /// Starts a paragraph.
    breaks: bool,
}

/// One column's lines, already sorted from top to bottom, as rows, with the
/// paragraph starts marked.
fn rows(lines: Vec<Boxed>, out: &mut Vec<Row>) {
    if lines.is_empty() {
        return;
    }
    let height = median(lines.iter().map(|l| l.bottom - l.top).collect());
    let mut groups: Vec<Vec<Boxed>> = Vec::new();
    for line in lines {
        match groups.last_mut() {
            Some(g) if (line.middle() - g[0].middle()).abs() < height * 0.6 => g.push(line),
            _ => groups.push(vec![line]),
        }
    }
    let mut new: Vec<Row> = groups
        .into_iter()
        .map(|mut g| {
            g.sort_by(|a, b| a.left.total_cmp(&b.left));
            Row {
                text: g.iter().map(|l| l.text).collect::<Vec<_>>().join(" "),
                left: g[0].left,
                top: g.iter().map(|l| l.top).fold(f64::MAX, f64::min),
                bottom: g.iter().map(|l| l.bottom).fold(f64::MIN, f64::max),
                breaks: false,
            }
        })
        .collect();
    let middle = |r: &Row| (r.top + r.bottom) / 2.0;
    let pitch = median(new.windows(2).map(|w| middle(&w[1]) - middle(&w[0])).collect());
    // Where most lines start, a little to the left of the middle one.
    let mut lefts: Vec<f64> = new.iter().map(|r| r.left).collect();
    lefts.sort_by(f64::total_cmp);
    let margin = lefts[lefts.len() / 5];
    let indented = |r: &Row| r.left - margin > height * 1.2;
    let level = |r: &Row| r.left - margin < height * 0.6;
    for i in 0..new.len() {
        new[i].breaks = match i.checked_sub(1).map(|p| &new[p]) {
            // At the top of a column only an indent says anything.
            None => indented(&new[i]) && new.get(1).is_some_and(level),
            Some(prev) => {
                let gap = middle(&new[i]) - middle(prev);
                (pitch > 0.0 && gap > pitch * 1.5) || (indented(&new[i]) && level(prev))
            }
        };
    }
    out.append(&mut new);
}

/// The text of one page.
pub fn page_text(lines: &[OcrLine]) -> String {
    let mut out = Vec::new();
    order(upright(lines), 0, &mut out);
    let mut text = String::new();
    for row in out {
        if !text.is_empty() {
            text.push('\n');
        }
        if row.breaks {
            text.push('\n');
        }
        text.push_str(&row.text);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A level line 10 high.
    fn line(text: &str, left: f64, top: f64, width: f64) -> OcrLine {
        OcrLine { text: text.into(), top_left: (left, top), top_right: (left + width, top), bottom_left: (left, top + 10.0) }
    }

    #[test]
    fn lines_go_top_to_bottom_and_gaps_and_indents_start_paragraphs() {
        let lines = [
            line("third", 0.0, 30.0, 400.0),
            line("first", 0.0, 0.0, 400.0),
            line("second", 0.0, 15.0, 400.0),
            line("after a gap", 0.0, 70.0, 400.0),
            line("more", 0.0, 85.0, 400.0),
            line("indented", 30.0, 100.0, 370.0),
            line("last", 0.0, 115.0, 400.0),
        ];
        assert_eq!(page_text(&lines), "first\nsecond\nthird\n\nafter a gap\nmore\n\nindented\nlast");
    }

    #[test]
    fn pieces_on_one_level_are_one_row() {
        let lines = [line("right", 300.0, 1.0, 40.0), line("left", 0.0, 0.0, 40.0), line("below", 0.0, 15.0, 400.0)];
        assert_eq!(page_text(&lines), "left right\nbelow");
    }

    #[test]
    fn two_columns_are_read_one_after_the_other_between_full_width_lines() {
        let mut lines = vec![line("title across the page", 40.0, 0.0, 400.0)];
        for i in 0..5 {
            let y = 30.0 + 15.0 * i as f64;
            lines.push(line(&format!("left{i}"), 0.0, y, 220.0));
            lines.push(line(&format!("right{i}"), 260.0, y + 2.0, 220.0));
        }
        lines.push(line("foot across the page", 40.0, 120.0, 400.0));
        let text = page_text(&lines);
        let got: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
        assert_eq!(
            got,
            ["title across the page", "left0", "left1", "left2", "left3", "left4", "right0", "right1", "right2", "right3", "right4", "foot across the page"]
        );
    }

    #[test]
    fn narrow_pieces_side_by_side_are_not_columns() {
        let mut lines = Vec::new();
        for i in 0..4 {
            let y = 15.0 * i as f64;
            lines.push(line(&format!("name{i}"), 0.0, y, 50.0));
            lines.push(line(&format!("{i}00"), 300.0, y, 30.0));
        }
        assert_eq!(page_text(&lines), "name0 000\nname1 100\nname2 200\nname3 300");
    }

    #[test]
    fn writing_in_any_direction_is_read_the_same_way() {
        let level = [line("one", 0.0, 0.0, 300.0), line("two", 0.0, 15.0, 300.0), line("three", 0.0, 30.0, 100.0)];
        for degrees in [90.0_f64, 180.0, 270.0, 3.0] {
            let (sin, cos) = degrees.to_radians().sin_cos();
            let spin = |(x, y): (f64, f64)| (x * cos - y * sin, x * sin + y * cos);
            let turned: Vec<OcrLine> = level
                .iter()
                .map(|l| OcrLine {
                    text: l.text.clone(),
                    top_left: spin(l.top_left),
                    top_right: spin(l.top_right),
                    bottom_left: spin(l.bottom_left),
                })
                .collect();
            assert_eq!(page_text(&turned), "one\ntwo\nthree", "turned {degrees}");
        }
    }
}
