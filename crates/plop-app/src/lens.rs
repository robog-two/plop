//! The glass lens, as pure maps from where a pixel is drawn to where its
//! colour comes from in the flat, undistorted text.
//!
//! Positions are normalised: a bubble is the unit circle, so x and y run from
//! minus one to one and the rim is at radius one.

use crate::bubble_shape::{Outline, Pinch};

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

/// The flat position behind a position in a bubble of the given outline, or
/// None outside it. The lens profile depends on how far toward the edge the
/// position is along its own direction, so a pinched tail is covered by the
/// same glass with no seam. For the circle it is `bubble_source`.
pub fn outline_source(outline: &Outline, x: f32, y: f32) -> Option<(f32, f32)> {
    if outline.is_circle() {
        return bubble_source(x, y);
    }
    if outline.sd(x, y) > 0.0 {
        return None;
    }
    let d = x.hypot(y);
    if d < 1e-6 {
        return Some((0.0, 0.0));
    }
    let rho = outline.rho(x, y).min(1.0);
    let scale = source_radius(rho) / d;
    Some((x * scale, y * scale))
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

/// What a cached bent image was made for. When any part changes the image is
/// built again, and otherwise it is reused as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassKey {
    /// Which bottom corner is pinched into a tail, for a comment bubble.
    pub pinch: Pinch,
    pub dark: bool,
    /// Reduce Transparency is on, so the glass is drawn solid.
    pub solid: bool,
    /// The window scale factor in thousandths, so 2.0 is 2000.
    pub scale_milli: u32,
}

impl GlassKey {
    pub fn new(dark: bool, solid: bool, scale: f32) -> GlassKey {
        GlassKey { pinch: Pinch::None, dark, solid, scale_milli: (scale * 1000.0).round().max(1.0) as u32 }
    }

    pub fn pinched(self, pinch: Pinch) -> GlassKey {
        GlassKey { pinch, ..self }
    }

    pub fn scale(&self) -> f32 {
        self.scale_milli as f32 / 1000.0
    }
}

/// How much of the text colour is kept at radius `r` of the bubble. Text
/// fades a little toward the rim so the ball seems to turn away from the eye.
pub fn rim_fade(r: f32) -> f32 {
    1.0 - 0.45 * r.clamp(0.0, 1.0).powi(4)
}

/// Flat text: premultiplied RGBA, top row first.
pub struct Flat {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

impl Flat {
    /// Premultiplied colour at a position given in pixels, blended between
    /// the four nearest pixels. Outside the canvas it is transparent.
    pub fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let mut out = [0.0; 4];
        for (dx, dy, weight) in
            [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)]
        {
            let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
            if px < 0 || py < 0 || px >= self.w as i64 || py >= self.h as i64 {
                continue;
            }
            let at = (py as usize * self.w + px as usize) * 4;
            for (c, o) in out.iter_mut().enumerate() {
                *o += self.rgba[at + c] as f32 * weight;
            }
        }
        out
    }
}

/// Writes premultiplied RGBA floats as the BGRA bytes GPUI expects.
fn put(bgra: &mut [u8], at: usize, rgba: [f32; 4], coverage: f32) {
    let byte = |v: f32| (v * coverage).round().clamp(0.0, 255.0) as u8;
    bgra[at] = byte(rgba[2]);
    bgra[at + 1] = byte(rgba[1]);
    bgra[at + 2] = byte(rgba[0]);
    bgra[at + 3] = byte(rgba[3]);
}

/// Turns drawn text, premultiplied RGBA, into the straight alpha BGRA bytes
/// GPUI takes for pictures.
pub fn premultiplied_rgba_to_straight_bgra(flat: &Flat) -> Vec<u8> {
    let mut out = vec![0u8; flat.rgba.len()];
    for at in (0..flat.rgba.len()).step_by(4) {
        let src = &flat.rgba[at..at + 4];
        let a = src[3] as f32 / 255.0;
        if a > 0.0 {
            let straight = |v: u8| (v as f32 / a).round().min(255.0) as u8;
            out[at..at + 4].copy_from_slice(&[straight(src[2]), straight(src[1]), straight(src[0]), src[3]]);
        }
    }
    out
}

/// Bends flat text into a round lens of `out` by `out` pixels. The flat text
/// is a square canvas; the lens reads from the circle inside it.
pub fn lens_bubble(flat: &Flat, out: usize) -> Vec<u8> {
    let mut bgra = vec![0u8; out * out * 4];
    let half = out as f32 / 2.0;
    for oy in 0..out {
        for ox in 0..out {
            let (x, y) = ((ox as f32 + 0.5 - half) / half, (oy as f32 + 0.5 - half) / half);
            let Some((sx, sy)) = bubble_source(x, y) else { continue };
            let r = x.hypot(y);
            // Fade over the last pixel so the rim is smooth.
            let coverage = ((1.0 - r) * half).clamp(0.0, 1.0) * rim_fade(r);
            let px = (sx * 0.5 + 0.5) * flat.w as f32;
            let py = (sy * 0.5 + 0.5) * flat.h as f32;
            put(&mut bgra, (oy * out + ox) * 4, flat.sample(px, py), coverage);
        }
    }
    bgra
}

/// Bends flat text into a lens of `out` by `out` pixels with the given
/// outline, which fills the square. The circle gives `lens_bubble`.
pub fn lens_outline(flat: &Flat, out: usize, outline: &Outline) -> Vec<u8> {
    if outline.is_circle() {
        return lens_bubble(flat, out);
    }
    let mut bgra = vec![0u8; out * out * 4];
    let half = out as f32 / 2.0;
    for oy in 0..out {
        for ox in 0..out {
            let (x, y) = ((ox as f32 + 0.5 - half) / half, (oy as f32 + 0.5 - half) / half);
            let Some((sx, sy)) = outline_source(outline, x, y) else { continue };
            let coverage = (-outline.sd(x, y) * half).clamp(0.0, 1.0) * rim_fade(outline.rho(x, y));
            let px = (sx * 0.5 + 0.5) * flat.w as f32;
            let py = (sy * 0.5 + 0.5) * flat.h as f32;
            put(&mut bgra, (oy * out + ox) * 4, flat.sample(px, py), coverage);
        }
    }
    bgra
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(w: usize, h: usize, x: usize, y: usize) -> Flat {
        let mut rgba = vec![0u8; w * h * 4];
        rgba[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[255, 255, 255, 255]);
        Flat { w, h, rgba }
    }

    fn alpha_at(bgra: &[u8], w: usize, x: usize, y: usize) -> u8 {
        bgra[(y * w + x) * 4 + 3]
    }

    #[test]
    fn sampling_a_pixel_centre_returns_that_pixel() {
        let flat = dot(4, 4, 2, 1);
        assert_eq!(flat.sample(2.5, 1.5), [255.0; 4]);
        assert_eq!(flat.sample(1.5, 1.5), [0.0; 4]);
    }

    #[test]
    fn sampling_between_pixels_blends_them() {
        let flat = dot(4, 4, 2, 1);
        let half = flat.sample(2.0, 1.5);
        assert!((half[3] - 127.5).abs() < 1e-3);
    }

    #[test]
    fn sampling_outside_the_canvas_is_transparent() {
        let flat = dot(4, 4, 0, 0);
        assert_eq!(flat.sample(-3.0, 2.0), [0.0; 4]);
        assert_eq!(flat.sample(2.0, 9.0), [0.0; 4]);
    }

    #[test]
    fn the_bubble_is_empty_outside_its_circle_and_drawn_inside() {
        let flat = Flat { w: 8, h: 8, rgba: vec![255; 8 * 8 * 4] };
        let out = lens_bubble(&flat, 20);
        assert_eq!(alpha_at(&out, 20, 0, 0), 0);
        assert_eq!(alpha_at(&out, 20, 19, 0), 0);
        assert_eq!(alpha_at(&out, 20, 10, 10), 255);
    }

    #[test]
    fn a_dot_off_centre_lands_farther_out_in_the_bubble_by_the_magnification() {
        // A dot just off the centre of the flat text shows about 2.2 times
        // as far out in the bubble.
        let flat = dot(400, 400, 210, 200);
        let out = lens_bubble(&flat, 100);
        let (mut best, mut at) = (0u8, 0);
        for x in 50..100 {
            let a = alpha_at(&out, 100, x, 50);
            if a > best {
                (best, at) = (a, x);
            }
        }
        let shown = (at as f32 + 0.5 - 50.0) / 50.0;
        assert!(best > 0);
        let flat_at = 10.5 / 200.0;
        assert!((source_radius(shown) - flat_at).abs() < 0.012, "shown at {shown}");
        assert!(shown > flat_at * 2.0);
    }

    #[test]
    fn text_fades_toward_the_rim_but_never_vanishes() {
        assert_eq!(rim_fade(0.0), 1.0);
        assert!(rim_fade(0.5) > 0.95);
        assert!(rim_fade(1.0) > 0.5 && rim_fade(1.0) < rim_fade(0.9));
        assert_eq!(rim_fade(2.0), rim_fade(1.0));
    }

    #[test]
    fn premultiplied_rgba_becomes_straight_bgra() {
        let flat = Flat { w: 2, h: 1, rgba: vec![100, 50, 20, 200, 0, 0, 0, 0] };
        let out = premultiplied_rgba_to_straight_bgra(&flat);
        assert_eq!(out[3], 200);
        assert_eq!(out[0], (20.0_f32 / (200.0 / 255.0)).round() as u8);
        assert_eq!(out[2], (100.0_f32 / (200.0 / 255.0)).round() as u8);
        assert_eq!(&out[4..], &[0, 0, 0, 0]);
    }

    #[test]
    fn the_cache_key_changes_with_appearance_transparency_and_scale() {
        let base = GlassKey::new(false, false, 2.0);
        assert_eq!(base, GlassKey::new(false, false, 2.0));
        assert_eq!(base, GlassKey::new(false, false, 2.0001));
        assert_ne!(base, GlassKey::new(true, false, 2.0));
        assert_ne!(base, GlassKey::new(false, true, 2.0));
        assert_ne!(base, GlassKey::new(false, false, 1.0));
        assert_eq!(base.scale(), 2.0);
    }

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


    fn pinched() -> Outline {
        Outline::new(Pinch::BottomLeft, 20.0)
    }

    #[test]
    fn the_circle_outline_is_the_old_lens() {
        let c = Outline::CIRCLE;
        for (x, y) in [(0.0, 0.0), (0.3, -0.2), (-0.6, 0.7), (0.9, 0.1), (1.1, 0.0)] {
            assert_eq!(outline_source(&c, x, y), bubble_source(x, y));
        }
        let mut rgba = vec![0u8; 16 * 16 * 4];
        for (i, v) in rgba.iter_mut().enumerate() {
            *v = (i * 7 % 251) as u8;
        }
        let flat = Flat { w: 16, h: 16, rgba };
        assert_eq!(lens_outline(&flat, 24, &c), lens_bubble(&flat, 24));
    }

    #[test]
    fn the_pinched_lens_covers_the_tail_and_maps_inside_the_flat_canvas() {
        let o = pinched();
        assert!(outline_source(&o, -0.9, 0.9).is_some());
        assert!(outline_source(&o, 0.9, 0.9).is_none());
        for iy in -50..=50 {
            for ix in -50..=50 {
                let (x, y) = (ix as f32 / 50.0, iy as f32 / 50.0);
                if let Some((sx, sy)) = outline_source(&o, x, y) {
                    assert!(sx.hypot(sy) <= 1.0 + 1e-4, "({x},{y}) maps outside to ({sx},{sy})");
                }
            }
        }
    }

    #[test]
    fn the_pinched_lens_magnifies_the_middle_like_the_circle() {
        let o = pinched();
        let (sx, sy) = outline_source(&o, 0.0, 0.01).unwrap();
        assert!((sx.hypot(sy) - 0.01 / MAGNIFICATION).abs() < 1e-3);
        // Away from the tail the same as the circle.
        let a = outline_source(&o, 0.5, -0.5).unwrap();
        let b = bubble_source(0.5, -0.5).unwrap();
        assert!((a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3);
    }

    #[test]
    fn the_pinched_lens_map_is_continuous_across_the_tail() {
        let o = pinched();
        let step = 0.004;
        for iy in -240..=240 {
            for ix in -240..=240 {
                let (x, y) = (ix as f32 * step, iy as f32 * step);
                let (Some(a), Some(b)) = (outline_source(&o, x, y), outline_source(&o, x + step, y)) else { continue };
                assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.05, "seam at ({x},{y})");
                let (Some(a), Some(b)) = (outline_source(&o, x, y), outline_source(&o, x, y + step)) else { continue };
                assert!((a.0 - b.0).hypot(a.1 - b.1) < 0.05, "seam at ({x},{y})");
            }
        }
    }

    #[test]
    fn the_pinched_bitmap_has_glass_in_the_tail_only_on_its_side() {
        let flat = Flat { w: 8, h: 8, rgba: vec![255; 8 * 8 * 4] };
        let n = 40;
        let alpha = |o: &Outline, x: usize, y: usize| alpha_at(&lens_outline(&flat, n, o), n, x, y);
        let left = Outline::new(Pinch::BottomLeft, 20.0);
        let right = Outline::new(Pinch::BottomRight, 20.0);
        assert!(alpha(&left, 1, n - 2) > 0 && alpha(&left, n - 2, n - 2) == 0);
        assert!(alpha(&right, n - 2, n - 2) > 0 && alpha(&right, 1, n - 2) == 0);
    }

    #[test]
    fn the_glass_key_tells_the_sides_apart() {
        let key = GlassKey::new(false, false, 2.0);
        assert_ne!(key.pinched(Pinch::BottomLeft), key.pinched(Pinch::BottomRight));
        assert_ne!(key, key.pinched(Pinch::BottomLeft));
        assert_eq!(key, key.pinched(Pinch::None));
    }
}
