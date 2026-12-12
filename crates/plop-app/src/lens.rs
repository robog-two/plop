//! The glass lens, as pure maps from where a pixel is drawn to where its
//! colour comes from in the flat, undistorted text.
//!
//! Positions are normalised: a bubble is the unit circle, so x and y run from
//! minus one to one and the rim is at radius one.

/// How much the middle of the bubble is magnified. 2.2 means text looks 2.2
/// times as large at the centre as it would without the lens.
pub const MAGNIFICATION: f32 = 2.2;

/// Where, as a radius in the flat text, the colour at radius `r` of the bubble
/// comes from. It is 1 / MAGNIFICATION times `r` at the centre, grows
/// steadily, and reaches the rim of the flat text exactly at the rim of the
/// bubble, so the text curves and is squeezed toward the edge.
pub fn source_radius(r: f32) -> f32 {
    let k = 1.0 / MAGNIFICATION;
    r * (k + (1.0 - k) * r * r)
}

/// The flat position behind a bubble position, or None outside the circle.
pub fn bubble_source(x: f32, y: f32) -> Option<(f32, f32)> {
    let r = x.hypot(y);
    if r > 1.0 {
        return None;
    }
    if r == 0.0 {
        return Some((0.0, 0.0));
    }
    let scale = source_radius(r) / r;
    Some((x * scale, y * scale))
}

/// A one dimensional map for the open card: the middle `core` of the card is
/// untouched, so text there reads normally, and toward the edge the source
/// moves faster than the picture so the edge text is squeezed. `t` runs from
/// minus one to one across the card and the result is the source position on
/// the same scale, reaching `1 + squeeze` at the edge, where the flat text
/// holds blank margin.
pub fn card_source(t: f32, core: f32, squeeze: f32) -> f32 {
    let a = t.abs();
    if a <= core {
        return t;
    }
    let u = ((a - core) / (1.0 - core)).clamp(0.0, 1.0);
    let s = core + (1.0 - core) * (u + squeeze * u * u);
    s.copysign(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_centre_is_magnified() {
        // A step of 0.01 at the centre comes from a step of 0.01 / 2.2 in the flat text.
        let step = source_radius(0.01) / 0.01;
        assert!((step - 1.0 / MAGNIFICATION).abs() < 1e-3);
        assert!(step < 1.0);
    }

    #[test]
    fn the_map_is_monotonic_toward_the_rim() {
        let mut last = -1.0;
        for i in 0..=1000 {
            let r = i as f32 / 1000.0;
            let s = source_radius(r);
            assert!(s >= last, "not monotonic at {r}");
            last = s;
        }
    }

    #[test]
    fn the_rim_maps_to_the_rim_and_the_centre_to_the_centre() {
        assert_eq!(source_radius(0.0), 0.0);
        assert!((source_radius(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn text_is_compressed_toward_the_rim() {
        // The local magnification, picture step over flat step, falls steadily
        // and is below one near the rim, so the text is squeezed.
        let local = |r: f32| 0.001 / (source_radius(r + 0.001) - source_radius(r));
        let mut last = f32::MAX;
        for i in 0..99 {
            let m = local(i as f32 / 100.0);
            assert!(m < last + 1e-3, "magnification rose at {i}");
            last = m;
        }
        assert!(local(0.0) > 2.0);
        assert!(local(0.99) < 0.9);
    }

    #[test]
    fn nothing_outside_the_circle_is_drawn() {
        assert_eq!(bubble_source(1.01, 0.0), None);
        assert_eq!(bubble_source(0.8, 0.8), None);
        assert_eq!(bubble_source(-0.75, -0.75), None);
        assert!(bubble_source(0.7, 0.7).is_some());
    }

    #[test]
    fn every_point_inside_the_circle_reads_from_inside_the_flat_text() {
        for i in -20..=20 {
            for j in -20..=20 {
                let (x, y) = (i as f32 / 20.0, j as f32 / 20.0);
                if let Some((sx, sy)) = bubble_source(x, y) {
                    assert!(sx.hypot(sy) <= 1.0 + 1e-5, "({x},{y})");
                }
            }
        }
    }

    #[test]
    fn the_map_keeps_the_direction_from_the_centre() {
        let (sx, sy) = bubble_source(0.3, -0.4).unwrap();
        assert!(sx > 0.0 && sy < 0.0);
        assert!((sx / sy - 0.3 / -0.4).abs() < 1e-5);
    }

    #[test]
    fn the_card_core_is_not_distorted() {
        for i in -8..=8 {
            let t = i as f32 / 10.0;
            assert_eq!(card_source(t, 0.8, 0.5), t);
        }
    }

    #[test]
    fn the_card_edge_is_squeezed_and_the_map_is_monotonic() {
        let mut last = -1.0;
        for i in 0..=100 {
            let t = i as f32 / 100.0;
            let s = card_source(t, 0.8, 0.5);
            assert!(s >= last);
            if t > 0.8 {
                assert!(s >= t, "edge source should run ahead of the picture at {t}");
            }
            last = s;
        }
        assert!((card_source(1.0, 0.8, 0.5) - 1.1).abs() < 1e-6);
    }

    #[test]
    fn the_card_map_is_symmetric() {
        assert_eq!(card_source(-0.95, 0.8, 0.5), -card_source(0.95, 0.8, 0.5));
    }
}
