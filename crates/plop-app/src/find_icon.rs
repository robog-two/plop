//! Shapes for the Find panel's buttons. The chevrons are plain numbers in
//! points, stroked as paths. The Replace letters are finished SVG artwork in
//! assets/, filled black and tinted with the text colour when drawn.

/// One step of a path.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Control point 1, control point 2, end point.
    Cubic((f32, f32), (f32, f32), (f32, f32)),
}

/// The Replace artwork ("Rp", "Fi"): both are drawn in this box, in points.
pub const LETTERS_WIDTH: f32 = 8.0;
pub const LETTERS_HEIGHT: f32 = 12.0;
/// "Rp", for the buttons that open Replace and replace the current match.
pub const REPLACE_SVG: &[u8] = include_bytes!("../assets/find-replace.svg");
/// "Fi", for the button that closes Replace and returns to Find only.
pub const RETURN_SVG: &[u8] = include_bytes!("../assets/find-return.svg");
/// The pen width of every stroke.
pub const STROKE: f32 = 1.4;

/// A chevron pointing left or right, in a box 5 wide and 9 high.
pub fn chevron(right: bool) -> Vec<Seg> {
    if right {
        vec![Seg::Move(0.0, 0.0), Seg::Line(4.5, 4.5), Seg::Line(0.0, 9.0)]
    } else {
        vec![Seg::Move(4.5, 0.0), Seg::Line(0.0, 4.5), Seg::Line(4.5, 9.0)]
    }
}

fn points(path: &[Seg]) -> Vec<(f32, f32)> {
    path.iter()
        .flat_map(|s| match *s {
            Seg::Move(x, y) | Seg::Line(x, y) => vec![(x, y)],
            Seg::Cubic(a, b, c) => vec![a, b, c],
        })
        .collect()
}

/// The smallest box around a path's points: (left, top, right, bottom).
pub fn extent(path: &[Seg]) -> (f32, f32, f32, f32) {
    let pts = points(path);
    let min = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::INFINITY, f32::min);
    let max = |f: fn(&(f32, f32)) -> f32| pts.iter().map(f).fold(f32::NEG_INFINITY, f32::max);
    (min(|p| p.0), min(|p| p.1), max(|p| p.0), max(|p| p.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(svg: &[u8]) -> &str {
        std::str::from_utf8(svg).unwrap()
    }

    #[test]
    fn the_artwork_is_clean_filled_outlines_in_the_icon_box() {
        for svg in [REPLACE_SVG, RETURN_SVG] {
            let s = text(svg);
            assert!(s.contains(&format!("width=\"{LETTERS_WIDTH}\" height=\"{LETTERS_HEIGHT}\" viewBox=\"0 0 8 12\"")));
            assert!(s.contains("fill=\"#000000\"") && s.contains("stroke=\"none\""));
            for banned in ["<text", "font", "inkscape", "sodipodi", "stroke-width", "<defs"] {
                assert!(!s.contains(banned), "{banned}");
            }
        }
        assert_eq!(text(REPLACE_SVG).matches("<path").count(), 2, "R and p");
        assert_eq!(text(RETURN_SVG).matches("<path").count(), 2, "F and i");
        assert!(text(REPLACE_SVG).contains("transform=\"scale(0.9989704,1.0010307)\""));
    }

    #[test]
    fn chevrons_mirror_each_other() {
        assert_eq!(extent(&chevron(true)), (0.0, 0.0, 4.5, 9.0));
        assert_eq!(extent(&chevron(false)), (0.0, 0.0, 4.5, 9.0));
        assert_ne!(chevron(true), chevron(false));
    }
}
