//! Turns a point into a text position. A point outside the text picks the
//! nearest position, as native macOS text views do.

/// A character boundary on one line on screen: its byte offset and its x.
pub type Stop = (usize, f32);

/// Where a height falls in a column of paragraphs.
#[derive(Debug, PartialEq)]
pub enum Row {
    /// Above the first one, which means the start of the document.
    Above,
    At(usize),
    /// Below the last one, which means the end of the document.
    Below,
}

/// Finds the paragraph at `y`, or the nearer one when `y` is in a gap.
/// `span` gives the top and bottom of each, in order down the page.
pub fn row_at<T>(rows: &[T], y: f32, span: impl Fn(&T) -> (f32, f32)) -> Row {
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return Row::Above };
    if y < span(first).0 {
        return Row::Above;
    }
    if y >= span(last).1 {
        return Row::Below;
    }
    let after = rows.partition_point(|row| span(row).1 <= y);
    if after > 0 {
        let (above, below) = (span(&rows[after - 1]).1, span(&rows[after]).0);
        if y < below && y - above < below - y {
            return Row::At(after - 1);
        }
    }
    Row::At(after)
}

/// The stops of each wrapped line of a paragraph, with x measured from the left
/// of that line. `glyphs` are the offsets and x positions before wrapping and
/// `wraps` the offsets where the later lines begin. The offset at a wrap ends
/// one line and also begins the next.
pub fn line_stops(glyphs: impl IntoIterator<Item = Stop>, wraps: &[usize], len: usize, width: f32) -> Vec<Vec<Stop>> {
    let mut lines = vec![Vec::new(); wraps.len() + 1];
    let mut starts = vec![0.0; wraps.len() + 1];
    let mut ends = vec![width; wraps.len() + 1];
    for (at, x) in glyphs {
        let line = wraps.partition_point(|&wrap| wrap <= at);
        if line > 0 && wraps[line - 1] == at {
            starts[line] = x;
            ends[line - 1] = x;
        }
        lines[line].push((at, x));
    }
    for (line, stops) in lines.iter_mut().enumerate() {
        stops.push((wraps.get(line).copied().unwrap_or(len), ends[line]));
        for stop in stops {
            stop.1 -= starts[line];
        }
    }
    lines
}

/// The later line that begins at `at`, if `at` is where a paragraph wraps.
pub fn wrapped_line_at(wraps: &[usize], at: usize) -> Option<usize> {
    wraps.iter().position(|&wrap| wrap == at).map(|i| i + 1)
}

/// The offset whose stop is closest to `x`. Left of a line gives its start and
/// right of it gives its end.
pub fn closest_stop(stops: &[Stop], x: f32) -> usize {
    stops.iter().min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs())).map_or(0, |stop| stop.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(y: f32) -> Row {
        // A paragraph, a gap, a heading, a gap, an empty line.
        row_at(&[(0., 40.), (52., 92.), (104., 124.)], y, |&span| span)
    }

    #[test]
    fn a_height_in_a_gap_goes_to_the_nearer_paragraph() {
        assert_eq!(row(41.), Row::At(0));
        assert_eq!(row(50.), Row::At(1));
        assert_eq!(row(93.), Row::At(1));
        assert_eq!(row(103.), Row::At(2));
    }

    #[test]
    fn above_and_below_the_text_are_told_apart() {
        assert_eq!(row(-1.), Row::Above);
        assert_eq!(row(0.), Row::At(0));
        assert_eq!(row(123.), Row::At(2));
        assert_eq!(row(124.), Row::Below);
        assert_eq!(row_at::<(f32, f32)>(&[], 5., |&span| span), Row::Above);
    }

    /// "ab cd" wrapped before the c, ten pixels a letter.
    fn wrapped() -> Vec<Vec<Stop>> {
        line_stops((0..5).map(|i| (i, i as f32 * 10.)), &[3], 5, 50.)
    }

    #[test]
    fn a_wrap_ends_one_line_and_begins_the_next() {
        assert_eq!(wrapped(), vec![
            vec![(0, 0.), (1, 10.), (2, 20.), (3, 30.)],
            vec![(3, 0.), (4, 10.), (5, 20.)],
        ]);
    }

    #[test]
    fn beside_a_line_gives_its_start_or_end() {
        let lines = wrapped();
        assert_eq!(closest_stop(&lines[0], -80.), 0);
        assert_eq!(closest_stop(&lines[0], 500.), 3);
        assert_eq!(closest_stop(&lines[1], -80.), 3);
        assert_eq!(closest_stop(&lines[1], 500.), 5);
    }

    #[test]
    fn a_point_on_a_letter_picks_the_nearer_side_even_at_the_end() {
        let lines = wrapped();
        assert_eq!(closest_stop(&lines[1], 12.), 4);
        assert_eq!(closest_stop(&lines[1], 16.), 5);
    }

    #[test]
    fn only_a_wrap_begins_a_later_line() {
        assert_eq!(wrapped_line_at(&[3, 7], 3), Some(1));
        assert_eq!(wrapped_line_at(&[3, 7], 7), Some(2));
        assert_eq!(wrapped_line_at(&[3, 7], 0), None);
        assert_eq!(wrapped_line_at(&[3, 7], 4), None);
    }

    #[test]
    fn an_empty_line_has_one_stop() {
        assert_eq!(line_stops([], &[], 0, 0.), vec![vec![(0, 0.)]]);
    }
}
