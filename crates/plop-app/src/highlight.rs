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
/// `right_edge`, the lines between are full, and the last ends at `to`.
/// Bands with no width are left out.
pub fn line_spans(from: (f32, f32), to: (f32, f32), line_height: f32, right_edge: f32) -> Vec<Span> {
    let mut out = Vec::new();
    let mut push = |x0: f32, y: f32, x1: f32| {
        if x1 > x0 {
            out.push(Span { x0, y, x1 });
        }
    };
    // Lines are a whole line height apart, so half a line tells them apart.
    if (to.1 - from.1).abs() < line_height / 2. {
        push(from.0, from.1, to.0);
    } else {
        push(from.0, from.1, right_edge);
        let mut y = from.1 + line_height;
        while y + line_height / 2. < to.1 {
            push(0., y, right_edge);
            y += line_height;
        }
        push(0., to.1, to.0);
    }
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
}
