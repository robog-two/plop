//! The wavy underline under a problem found by the spelling and grammar
//! check, as plain numbers. The editor strokes them as paths behind the text.
//! They only draw: nothing here changes how the text is laid out.

use crate::highlight;

/// A wavy line on one line of text: from `x0` to `x1`, centred on height `y`
/// measured from the top left of the paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wave {
    pub x0: f32,
    pub x1: f32,
    pub y: f32,
}

/// How far below the top of a line the centre of the wave sits, as a
/// fraction of the font size. Just under the baseline, above the descenders
/// of most letters, and always inside the line.
const BELOW_TOP: f32 = 1.27;

/// Height of a wave above and below its centre, and the length of one full
/// wave, for a font size.
pub fn amplitude(font_size: f32) -> f32 {
    (font_size * 0.07).max(1.0)
}

pub fn period(font_size: f32) -> f32 {
    (font_size * 0.32).max(4.0)
}

/// The stroke width, in pixels, which stays readable at small sizes.
pub fn thickness(font_size: f32) -> f32 {
    (font_size * 0.085).clamp(1.1, 2.0)
}

/// The waves for a stretch of one wrapped paragraph that starts at the point
/// `from` and ends at the point `to` (both the top left of a character cell).
/// A stretch on one line is one wave. A stretch over a wrap gets one wave on
/// each line it touches, the first running to `right_edge` and the last
/// ending at `to`. Lines the stretch does not reach have no wave.
pub fn waves(from: (f32, f32), to: (f32, f32), line_height: f32, font_size: f32, right_edge: f32) -> Vec<Wave> {
    highlight::line_spans(from, to, line_height, right_edge)
        .into_iter()
        .map(|s| Wave { x0: s.x0, x1: s.x1, y: s.y + font_size * BELOW_TOP })
        .collect()
}

/// The corners of a zigzag along a wave: straight pieces that rise and fall
/// by `amplitude` every half `period`, starting low at `x0` and cut off at
/// `x1`. A stroke with round joins looks wavy at text sizes.
pub fn wave_points(wave: Wave, amplitude: f32, period: f32) -> Vec<(f32, f32)> {
    let width = wave.x1 - wave.x0;
    if width <= 0. || period <= 0. {
        return Vec::new();
    }
    let half = period / 2.;
    let height_at = |step: usize| if step % 2 == 0 { wave.y + amplitude } else { wave.y - amplitude };
    let mut points = vec![(wave.x0, height_at(0))];
    let mut step = 1;
    while (step as f32) * half < width {
        points.push((wave.x0 + step as f32 * half, height_at(step)));
        step += 1;
    }
    // The end falls part of the way along the last piece.
    let last = points[points.len() - 1];
    let from_height = last.1;
    let to_height = height_at(step);
    let t = (width - (step as f32 - 1.) * half) / half;
    points.push((wave.x1, from_height + (to_height - from_height) * t));
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_on_one_line_is_one_wave_under_the_text() {
        let w = waves((10., 0.), (50., 0.), 20., 14., 300.);
        assert_eq!(w.len(), 1);
        assert_eq!((w[0].x0, w[0].x1), (10., 50.));
        assert!(w[0].y > 14. && w[0].y < 20., "the wave is inside the line, below the text: {}", w[0].y);
    }

    #[test]
    fn a_stretch_over_a_wrap_gets_a_wave_on_each_line() {
        let w = waves((100., 0.), (40., 20.), 20., 14., 300.);
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].x0, w[0].x1), (100., 300.));
        assert_eq!((w[1].x0, w[1].x1), (0., 40.));
        assert!((w[1].y - w[0].y - 20.).abs() < 1e-4);
    }

    #[test]
    fn a_stretch_over_three_lines_has_a_full_width_wave_between() {
        let w = waves((100., 0.), (40., 40.), 20., 14., 300.);
        assert_eq!(w.len(), 3);
        assert_eq!((w[1].x0, w[1].x1), (0., 300.));
    }

    #[test]
    fn a_stretch_ending_at_the_start_of_the_next_line_leaves_that_line_clean() {
        let w = waves((100., 0.), (0., 20.), 20., 14., 300.);
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn an_empty_stretch_has_no_wave() {
        assert!(waves((10., 0.), (10., 0.), 20., 14., 300.).is_empty());
    }

    #[test]
    fn the_zigzag_runs_exactly_from_one_end_to_the_other() {
        let wave = Wave { x0: 5., x1: 47., y: 10. };
        let points = wave_points(wave, 1.5, 6.);
        assert_eq!(points.first().unwrap().0, 5.);
        assert_eq!(points.last().unwrap().0, 47.);
        assert!(points.windows(2).all(|p| p[1].0 > p[0].0), "x always moves right");
        assert!(points.iter().all(|p| p.1 >= 8.5 - 1e-4 && p.1 <= 11.5 + 1e-4), "never leaves its band");
    }

    #[test]
    fn the_zigzag_alternates_low_and_high() {
        let points = wave_points(Wave { x0: 0., x1: 12., y: 10. }, 2., 6.);
        let heights: Vec<f32> = points.iter().map(|p| p.1).collect();
        assert_eq!(heights, vec![12., 8., 12., 8., 12.]);
        assert_eq!(points.iter().map(|p| p.0).collect::<Vec<_>>(), vec![0., 3., 6., 9., 12.]);
    }

    #[test]
    fn a_very_short_wave_is_a_single_slanted_piece() {
        let points = wave_points(Wave { x0: 0., x1: 2., y: 10. }, 2., 6.);
        assert_eq!(points.len(), 2);
        assert_eq!(points[1].0, 2.);
    }

    #[test]
    fn no_width_gives_no_points() {
        assert!(wave_points(Wave { x0: 4., x1: 4., y: 0. }, 1., 6.).is_empty());
    }

    #[test]
    fn size_grows_with_the_font_but_stays_readable_when_small() {
        assert!(amplitude(30.) > amplitude(14.));
        assert!(period(30.) > period(14.));
        assert!(thickness(8.) >= 1.1 && thickness(60.) <= 2.0);
    }
}
