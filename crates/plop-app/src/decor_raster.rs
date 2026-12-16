//! How the window decor is rasterised: the artwork and, in a separate picture,
//! a solid white ring around it are drawn large by the same SVG renderer. The
//! ring goes under the artwork, is cut off at the document window's edge by a
//! plain geometric mask, and the result is averaged down to the display's own
//! pixels, so every edge is smooth at any scale. The ring is not feathered: it is
//! fully opaque white, antialiased only at its edge like any vector shape.
//! Pixels are straight (non-premultiplied) BGRA bytes, as GPUI's SVG renderer
//! returns them and its Metal pipeline blends them. Colour is weighted by alpha
//! internally (laying the ring under the art, averaging a block), then divided
//! by the final alpha again. All of it is pure.

use crate::decor::{OVERHANG_RIGHT, OVERHANG_TOP};

/// How far the ring reaches past the artwork, in points. The ring's SVG
/// (assets/windowdecor-ring.svg) strokes the artwork's shapes twice this wide.
pub const OUTLINE_WIDTH: f32 = 3.0;
/// The room the picture keeps clear of artwork on its left and bottom so the
/// whole ring fits, in whole points. The artwork sits at the top right, where
/// the ring is cut off by the window's edges anyway.
pub const OUTLINE_ROOM: f32 = OUTLINE_WIDTH.ceil();

/// The part of a handle `w` by `h` points that lies inside the document window:
/// everything left of the overhang on the right and below the one on top.
/// Returned as (left, top, right, bottom) in points.
pub fn window_bounds(w: f32, h: f32) -> (f32, f32, f32, f32) {
    (0.0, OVERHANG_TOP, w - OVERHANG_RIGHT, h)
}

/// How much of the pixel span `start..start + size` lies in `lo..hi`, 0 to 1.
pub fn span_coverage(start: f32, size: f32, lo: f32, hi: f32) -> f32 {
    ((start + size).min(hi) - start.max(lo)).max(0.0) / size
}

/// A straight-alpha BGRA picture `w` by `h` pixels, drawn `factor` times larger
/// than display pixels, that is placed against the top right of the big grid.
pub struct Raster<'a> {
    pub bytes: &'a [u8],
    pub w: usize,
    pub h: usize,
}

impl Raster<'_> {
    /// The pixel at (`x`, `y`) of a grid `grid_w` wide whose top right corner
    /// this picture shares, as floats 0 to 1. Outside the picture it is clear.
    fn at(&self, grid_w: usize, x: usize, y: usize) -> [f32; 4] {
        let ox = grid_w.saturating_sub(self.w);
        if x < ox || y >= self.h || x - ox >= self.w {
            return [0.0; 4];
        }
        let i = (y * self.w + x - ox) * 4;
        [0, 1, 2, 3].map(|k| self.bytes[i + k] as f32 / 255.0)
    }
}

/// The handle's picture in display pixels, as (width, height, straight-alpha
/// BGRA bytes). `art` and `ring` are drawn `factor` times larger than the
/// display's pixels (`factor` is at least 1), both against the top right of a
/// handle of `w_pt` by `h_pt` points on a display with `scale` pixels to the
/// point. The ring is cut off outside the document window, laid under the
/// artwork, and every `factor` by `factor` block is averaged into one pixel.
pub fn compose(art: &Raster, ring: &Raster, factor: usize, w_pt: f32, h_pt: f32, scale: f32) -> (usize, usize, Vec<u8>) {
    let dw = (w_pt * scale).round() as usize;
    let dh = (h_pt * scale).round() as usize;
    let big_w = dw * factor;
    let (left, top, right, bottom) = window_bounds(w_pt, h_pt);
    let step = 1.0 / (scale * factor as f32);
    let cover_x: Vec<f32> = (0..big_w).map(|x| span_coverage(x as f32 * step, step, left, right)).collect();
    let norm = 1.0 / (factor * factor) as f32;
    let mut bytes = Vec::with_capacity(dw * dh * 4);
    for dy in 0..dh {
        for dx in 0..dw {
            // Alpha-weighted colour (b, g, r) and alpha, summed over the block.
            let mut sum = [0.0f32; 4];
            for by in 0..factor {
                let y = dy * factor + by;
                let cover_y = span_coverage(y as f32 * step, step, top, bottom);
                for bx in 0..factor {
                    let x = dx * factor + bx;
                    let a = art.at(big_w, x, y);
                    let cover = cover_y * cover_x[x];
                    let r = if cover > 0.0 { ring.at(big_w, x, y) } else { [0.0; 4] };
                    // The ring under the artwork: only what the artwork leaves shows.
                    let ring_a = r[3] * cover;
                    for k in 0..3 {
                        sum[k] += a[k] * a[3] + (1.0 - a[3]) * r[k] * ring_a;
                    }
                    sum[3] += a[3] + (1.0 - a[3]) * ring_a;
                }
            }
            let alpha = sum[3] * norm;
            for k in 0..3 {
                let c = if alpha > 0.0 { sum[k] * norm / alpha } else { 0.0 };
                bytes.push((c.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            bytes.push((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    (dw, dh, bytes)
}

/// An even factor, at least 2, by which an artwork `art_w` pixels wide is larger
/// than the display pixels it covers at `scale`.
pub fn supersample_factor(art_w: usize, natural_w: f32, scale: f32) -> usize {
    let f = (art_w as f32 / (natural_w * scale)).round() as usize;
    (f.max(2) + 1) / 2 * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: [u8; 4] = [255, 255, 255, 255];

    /// Solid pixels `w` by `h`, all `px`.
    fn solid(w: usize, h: usize, px: [u8; 4]) -> Vec<u8> {
        std::iter::repeat(px).take(w * h).flatten().collect()
    }

    /// A picture `w` by `h` that is clear except for a `bw` by `bh` block of
    /// `px` whose top left is at (`bx`, `by`).
    fn block(w: usize, h: usize, (bx, by, bw, bh): (usize, usize, usize, usize), px: [u8; 4]) -> Vec<u8> {
        let mut out = vec![0u8; w * h * 4];
        for y in by..by + bh {
            for x in bx..bx + bw {
                out[(y * w + x) * 4..][..4].copy_from_slice(&px);
            }
        }
        out
    }

    fn at(bytes: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * w + x) * 4;
        [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
    }

    const PURPLE: [u8; 4] = [200, 40, 120, 255];

    /// A 10 point square of purple art at the top right of a 40 by 30 point
    /// handle (x 30..40, y 0..10) and its ring, a solid white square 3 points
    /// larger on every side (x 27..43 cut to the canvas, y 0..13), drawn at
    /// `factor` times the display's pixels at scale 1.
    fn square_and_ring(factor: usize) -> (usize, usize, Vec<u8>) {
        let f = factor;
        let art = block(10 * f, 10 * f, (0, 0, 10 * f, 10 * f), PURPLE);
        // The ring's canvas is the whole handle, with the art at its top right.
        let ring = block(40 * f, 30 * f, (27 * f, 0, 13 * f, 13 * f), [255; 4]);
        compose(
            &Raster { bytes: &art, w: 10 * f, h: 10 * f },
            &Raster { bytes: &ring, w: 40 * f, h: 30 * f },
            f,
            40.0,
            30.0,
            1.0,
        )
    }

    #[test]
    fn bounds_leave_out_the_overhang() {
        assert_eq!(window_bounds(75.0, 45.0), (0.0, OVERHANG_TOP, 75.0 - OVERHANG_RIGHT, 45.0));
    }

    #[test]
    fn coverage_is_the_overlap_share() {
        assert_eq!(span_coverage(0.0, 1.0, 2.0, 5.0), 0.0);
        assert_eq!(span_coverage(2.0, 1.0, 2.0, 5.0), 1.0);
        assert!((span_coverage(1.5, 1.0, 2.0, 5.0) - 0.5).abs() < 1e-6);
        assert_eq!(span_coverage(6.0, 1.0, 2.0, 5.0), 0.0);
    }

    #[test]
    fn factor_is_even_and_at_least_two() {
        assert_eq!(supersample_factor(1197, 74.8, 2.0), 8);
        assert_eq!(supersample_factor(300, 74.8, 2.0), 2);
        assert_eq!(supersample_factor(100, 74.8, 1.0), 2);
    }

    #[test]
    fn art_edges_are_antialiased() {
        // 11 art pixels at factor 4 is 2.75 display pixels: the last one is partly covered.
        let art = solid(11, 11, PURPLE);
        let (w, _, bytes) = compose(&Raster { bytes: &art, w: 11, h: 11 }, &Raster { bytes: &[], w: 0, h: 0 }, 4, 4.0, 4.0, 1.0);
        assert_eq!(w, 4);
        let edge = at(&bytes, w, 1, 0);
        assert!(edge[3] > 0 && edge[3] < 255, "{edge:?}");
        assert_eq!(at(&bytes, w, 2, 0)[3], 255);
    }

    #[test]
    fn ring_is_exactly_three_points_and_solid() {
        assert_eq!((OUTLINE_WIDTH, OUTLINE_ROOM), (3.0, 3.0));
        let (w, h, bytes) = square_and_ring(2);
        assert_eq!((w, h), (40, 30));
        // Across the left edge at y = 6 (inside the window): clear, then
        // three points of opaque white, then the art.
        let row: Vec<[u8; 4]> = (20..34).map(|x| at(&bytes, w, x, 6)).collect();
        assert!(row[..7].iter().all(|p| *p == [0; 4]), "{row:?}");
        assert!(row[7..10].iter().all(|p| *p == WHITE), "{row:?}");
        assert!(row[10..].iter().all(|p| *p == PURPLE), "{row:?}");
        // Below the art, at x = 34: white rows 10, 11, 12 and clear after.
        let col: Vec<[u8; 4]> = (8..16).map(|y| at(&bytes, w, 34, y)).collect();
        assert_eq!(col[..2], [PURPLE; 2]);
        assert!(col[2..5].iter().all(|p| *p == WHITE), "{col:?}");
        assert!(col[5..].iter().all(|p| *p == [0; 4]), "{col:?}");
    }

    #[test]
    fn ring_has_no_values_between_clear_and_white() {
        let (_, _, bytes) = square_and_ring(2);
        // Everything is clear, white or the art: nothing faded.
        assert!(bytes.chunks_exact(4).all(|p| p == [0; 4] || p == WHITE || p == PURPLE));
        // Every white pixel is fully opaque white, so the band is not feathered.
        assert!(bytes.chunks_exact(4).filter(|p| p[3] == 255 && p[0] == 255).all(|p| p == WHITE));
    }

    #[test]
    fn ring_edge_is_antialiased_in_one_pixel_only() {
        // A ring edge that falls half way through a display pixel: 2.5 points
        // of white left of the art at factor 2 (x 27.5 on).
        let f = 2;
        let art = block(10 * f, 10 * f, (0, 0, 10 * f, 10 * f), PURPLE);
        let ring = block(40 * f, 30 * f, (55, 0, 40 * f - 55, 13 * f), [255; 4]);
        let (w, _, bytes) = compose(
            &Raster { bytes: &art, w: 10 * f, h: 10 * f },
            &Raster { bytes: &ring, w: 40 * f, h: 30 * f },
            f,
            40.0,
            30.0,
            1.0,
        );
        let row: Vec<[u8; 4]> = (24..32).map(|x| at(&bytes, w, x, 6)).collect();
        let partial: Vec<_> = row.iter().filter(|p| p[3] != 0 && p[3] != 255).collect();
        assert_eq!(partial.len(), 1, "{row:?}");
        assert_eq!(partial[0][3], 128);
        // Straight alpha: white at partial alpha, not grey.
        assert_eq!(partial[0][..3], [255; 3]);
    }

    #[test]
    fn ring_edge_pixel_is_white_not_grey() {
        // Same half covered ring edge as above: every partial pixel is pure white.
        let f = 2;
        let art = block(10 * f, 10 * f, (0, 0, 10 * f, 10 * f), PURPLE);
        let ring = block(40 * f, 30 * f, (55, 0, 40 * f - 55, 13 * f), [255; 4]);
        let (w, _, bytes) = compose(
            &Raster { bytes: &art, w: 10 * f, h: 10 * f },
            &Raster { bytes: &ring, w: 40 * f, h: 30 * f },
            f,
            40.0,
            30.0,
            1.0,
        );
        let edge = at(&bytes, w, 27, 6);
        assert!(edge[3] > 0 && edge[3] < 255, "{edge:?}");
        assert_eq!(edge[..3], [255; 3], "{edge:?}");
        // The interior of the ring is exactly opaque white.
        assert_eq!(at(&bytes, w, 29, 6), WHITE);
    }

    #[test]
    fn half_covered_art_keeps_its_colour() {
        // Half the sub-pixels of a block are art, half clear.
        let art = block(4, 4, (0, 0, 2, 4), PURPLE);
        let (w, _, bytes) = compose(&Raster { bytes: &art, w: 4, h: 4 }, &Raster { bytes: &[], w: 0, h: 0 }, 4, 1.0, 1.0, 1.0);
        let p = at(&bytes, w, 0, 0);
        assert_eq!(p, [200, 40, 120, 128]);
    }

    #[test]
    fn averaging_clear_with_opaque_does_not_darken() {
        let art = block(2, 2, (0, 0, 1, 2), [10, 200, 90, 255]);
        let (w, _, bytes) = compose(&Raster { bytes: &art, w: 2, h: 2 }, &Raster { bytes: &[], w: 0, h: 0 }, 2, 1.0, 1.0, 1.0);
        assert_eq!(at(&bytes, w, 0, 0), [10, 200, 90, 128]);
    }

    #[test]
    fn ring_is_cut_off_at_the_window_edges() {
        let (w, _, bytes) = square_and_ring(2);
        // The window reaches x < 36 and y >= 4. The ring to the right of the art
        // (x 40..43) is outside the canvas, but also inside the overhang: x >= 36.
        // Above y = 4, left of the art, there is no ring.
        for y in 0..4 {
            for x in 0..30 {
                assert_eq!(at(&bytes, w, x, y), [0; 4], "({x},{y})");
            }
        }
        assert_eq!(at(&bytes, w, 29, 4), WHITE);
        // Below the art the ring runs to the window's right edge and stops there.
        assert_eq!(at(&bytes, w, 35, 11), WHITE);
        for x in 36..40 {
            assert_eq!(at(&bytes, w, x, 11), [0; 4], "x={x}");
        }
    }

    #[test]
    fn window_cut_is_geometric_at_a_larger_scale() {
        // At scale 2 the window's right edge x = 36 is pixel 72 and the top
        // edge y = 4 is pixel 8: both fall on pixel edges, so nothing is partial.
        let f = 2;
        let ring = solid(160, 120, [255; 4]);
        let (w, _, bytes) = compose(&Raster { bytes: &[], w: 0, h: 0 }, &Raster { bytes: &ring, w: 160, h: 120 }, f, 40.0, 30.0, 2.0);
        assert_eq!(w, 80);
        assert_eq!(at(&bytes, w, 71, 20), WHITE);
        assert_eq!(at(&bytes, w, 72, 20), [0; 4]);
        assert_eq!(at(&bytes, w, 10, 7), [0; 4]);
        assert_eq!(at(&bytes, w, 10, 8), WHITE);
    }

    #[test]
    fn art_is_on_top_and_unchanged() {
        let (w, _, bytes) = square_and_ring(2);
        for y in 0..10 {
            for x in 30..40 {
                assert_eq!(at(&bytes, w, x, y), PURPLE, "({x},{y})");
            }
        }
    }

    #[test]
    fn translucent_art_edge_shows_ring_beneath() {
        // An 8 point square of half transparent art at the top right of a 12
        // point handle: x 4..12, y 0..8. The window is x < 8, y >= 4.
        let half = [100u8, 20, 60, 128];
        let art = solid(16, 16, half);
        let ring = solid(24, 24, [255; 4]);
        let (w, _, bytes) = compose(&Raster { bytes: &art, w: 16, h: 16 }, &Raster { bytes: &ring, w: 24, h: 24 }, 2, 12.0, 12.0, 1.0);
        let inside = at(&bytes, w, 5, 5);
        assert_eq!(inside[3], 255);
        assert!(inside[0] > half[0] && inside[0] < 255, "{inside:?}");
        // In the overhang there is no ring to show through.
        assert_eq!(at(&bytes, w, 9, 2), half);
    }

    /// The real SVGs drawn as GPUI draws them (its renderer doubles the scale
    /// it is given), converted to straight-alpha BGRA exactly like GPUI's
    /// `swap_rgba_pa_to_bgra`: swap red and blue, divide colour by alpha.
    fn render_svg(svg: &[u8], scale: f32) -> (Vec<u8>, usize, usize) {
        let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).unwrap();
        let k = scale * 4.0 * 2.0;
        let (w, h) = ((tree.size().width() * k) as u32, (tree.size().height() * k) as u32);
        let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
        let t = resvg::tiny_skia::Transform::from_scale(w as f32 / tree.size().width(), h as f32 / tree.size().height());
        resvg::render(&tree, t, &mut pixmap.as_mut());
        let mut bytes = pixmap.take();
        for p in bytes.chunks_exact_mut(4) {
            p.swap(0, 2);
            let a = p[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut p[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        (bytes, w as usize, h as usize)
    }

    const ART_SVG: &[u8] = include_bytes!("../assets/windowdecor.svg");
    const RING_SVG: &[u8] = include_bytes!("../assets/windowdecor-ring.svg");

    fn real(scale: f32) -> (usize, usize, Vec<u8>) {
        let (art, aw, ah) = render_svg(ART_SVG, scale);
        let (ring, rw, rh) = render_svg(RING_SVG, scale);
        let factor = supersample_factor(aw, crate::decor::art_size().0, scale);
        let (w, h) = crate::decor::handle_size();
        compose(&Raster { bytes: &art, w: aw, h: ah }, &Raster { bytes: &ring, w: rw, h: rh }, factor, w, h, scale)
    }

    #[test]
    fn ring_svg_canvas_is_the_handle() {
        let (w, h) = crate::decor::handle_size();
        let svg = std::str::from_utf8(RING_SVG).unwrap();
        assert!(svg.contains(&format!("width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\"")));
        assert!(!svg.contains("<filter") && !svg.contains("Gradient>") && !svg.contains("<linearGradient") && !svg.contains("opacity=\"0"));
    }

    #[test]
    fn real_ring_is_solid_white_and_clipped() {
        for scale in [1.0, 2.0] {
            let (w, h, bytes) = real(scale);
            let (_, top, right, _) = window_bounds(w as f32 / scale, h as f32 / scale);
            let mut whites = 0;
            for y in 0..h {
                for x in 0..w {
                    let p = at(&bytes, w, x, y);
                    // The overhang holds art only: never white and never partial white.
                    if x as f32 >= right * scale - 1.0 || (y as f32) < top * scale - 1.0 {
                        continue;
                    }
                    if p == WHITE {
                        whites += 1;
                    }
                }
            }
            // The ring is a band of many fully white pixels, not a faint haze.
            assert!(whites > (w * h) / 40, "scale {scale}: {whites}");
            // Nothing at all is drawn in the overhang beyond the art: the left
            // column of the top overhang row 0 is clear.
            assert_eq!(at(&bytes, w, 0, 0), [0; 4]);
            if let Ok(dir) = std::env::var("PLOP_DECOR_PNG_DIR") {
                for (name, bg) in [("808080", [128u8, 128, 128]), ("202020", [32, 32, 32]), ("f4f0e8", [244, 240, 232])] {
                    let mut pm = resvg::tiny_skia::Pixmap::new(w as u32, h as u32).unwrap();
                    for (i, p) in bytes.chunks_exact(4).enumerate() {
                        let a = p[3] as u32;
                        let c = |k: usize, v: u8| ((v as u32 * a + bg[k] as u32 * (255 - a) + 127) / 255) as u8;
                        pm.data_mut()[i * 4..][..4].copy_from_slice(&[c(0, p[2]), c(1, p[1]), c(2, p[0]), 255]);
                    }
                    pm.save_png(format!("{dir}/ring-{scale}x-{name}.png")).unwrap();
                }
            }
        }
    }
}
