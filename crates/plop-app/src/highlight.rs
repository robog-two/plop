//! The rectangles that mark a stretch of one wrapped paragraph, as plain
//! numbers. The editor turns them into quads behind the text.

/// A horizontal band one line high: from `x0` to `x1` at height `y`, both
/// measured from the top left of the paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub x0: f32,
    pub y: f32,
    pub x1: f32,
}

/// The bands covering the text from the point `from` to the point `to`, which
/// are where the stretch starts and ends inside the paragraph. A stretch on
/// one line is one band. Over several lines, the first line runs to
/// `right_edge`, the lines between are full, and the last ends at `to`. Bands
/// with no width are kept, for a selection that is drawn at least a little wide.
/// The lines are counted by rounding the distance in line heights, so a line
/// height that is not a whole number cannot add or drop a line.
pub fn selection_spans(from: (f32, f32), to: (f32, f32), line_height: f32, right_edge: f32) -> Vec<Span> {
    let lines = if line_height > 0. { ((to.1 - from.1) / line_height).round().max(0.) as usize } else { 0 };
    if lines == 0 {
        return vec![Span { x0: from.0, y: from.1, x1: to.0 }];
    }
    let mut out = vec![Span { x0: from.0, y: from.1, x1: right_edge }];
    for i in 1..lines {
        out.push(Span { x0: 0., y: from.1 + line_height * i as f32, x1: right_edge });
    }
    out.push(Span { x0: 0., y: to.1, x1: to.0 });
    out
}

/// As `selection_spans`, leaving out the bands with no width.
pub fn line_spans(from: (f32, f32), to: (f32, f32), line_height: f32, right_edge: f32) -> Vec<Span> {
    let mut out = selection_spans(from, to, line_height, right_edge);
    out.retain(|s| s.x1 > s.x0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(x0: f32, y: f32, x1: f32) -> Span {
        Span { x0, y, x1 }
    }

    #[test]
    fn one_line_is_one_band() {
        assert_eq!(line_spans((10., 0.), (50., 0.), 20., 300.), vec![span(10., 0., 50.)]);
    }

    #[test]
    fn two_lines_run_to_the_edge_then_start_at_the_left() {
        assert_eq!(
            line_spans((100., 0.), (40., 20.), 20., 300.),
            vec![span(100., 0., 300.), span(0., 20., 40.)]
        );
    }

    #[test]
    fn lines_between_are_full_width() {
        assert_eq!(
            line_spans((100., 20.), (40., 80.), 20., 300.),
            vec![span(100., 20., 300.), span(0., 40., 300.), span(0., 60., 300.), span(0., 80., 40.)]
        );
    }

    #[test]
    fn an_empty_stretch_has_no_bands() {
        assert!(line_spans((10., 0.), (10., 0.), 20., 300.).is_empty());
    }

    #[test]
    fn a_stretch_ending_at_the_start_of_a_line_leaves_that_line_out() {
        assert_eq!(line_spans((100., 0.), (0., 20.), 20., 300.), vec![span(100., 0., 300.)]);
    }

    #[test]
    fn small_float_drift_does_not_add_or_drop_lines() {
        let lh = 21.600002;
        let spans = line_spans((5., 0.), (30., lh * 3.), lh, 300.);
        assert_eq!(spans.len(), 4);
        assert_eq!(spans[3].x1, 30.);
    }

    fn assert_each_line_once(spans: &[Span], lh: f32, lines: usize) {
        assert_eq!(spans.len(), lines);
        for pair in spans.windows(2) {
            let gap = pair[1].y - (pair[0].y + lh);
            assert!(gap > -0.01, "bands overlap by {}", -gap);
            assert!(gap < 0.01, "bands leave a gap of {gap}");
        }
    }

    #[test]
    fn fractional_line_heights_never_stack_bands() {
        for lh in [22.4_f32, 19.6, 1.55 * 14., 1.55 * 15.5, 21.600002, 0.1 * 3.] {
            for lines in 1..60usize {
                for top in [0., lh * 2., 3.7 + lh] {
                    let to_y = top + lh * (lines - 1) as f32;
                    let spans = selection_spans((5., top), (30., to_y), lh, 300.);
                    assert_each_line_once(&spans, lh, lines);
                    assert_eq!(spans.last().unwrap().y, to_y);
                }
            }
        }
    }

    #[test]
    fn a_selection_ending_at_the_start_of_a_line_still_has_that_line() {
        let spans = selection_spans((100., 0.), (0., 22.4), 22.4, 300.);
        assert_eq!(spans, vec![span(100., 0., 300.), span(0., 22.4, 0.)]);
    }

    #[test]
    fn a_last_line_a_little_off_the_grid_is_not_doubled() {
        // The end sits a hair above a whole number of lines.
        let lh = 22.4;
        let spans = selection_spans((0., 0.), (50., lh * 3. - 0.001), lh, 300.);
        assert_each_line_once(&spans, lh, 4);
    }
}
