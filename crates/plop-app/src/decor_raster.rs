//! How the window decor is rasterised: the artwork is drawn large, given a soft
//! white outline that stops at the document window's edge, and averaged down to
//! the display's own pixels, so its edges are smooth at any scale. Pixels are
//! premultiplied BGRA bytes, as GPUI's images are. All of it is pure.

use crate::decor::{OVERHANG_RIGHT, OVERHANG_TOP};

/// How far the outline reaches past the artwork, in points.
pub const OUTLINE_WIDTH: f32 = 1.25;
/// The outline's opacity right next to the artwork. It fades to nothing outward.
pub const OUTLINE_ALPHA: f32 = 0.4;
/// The outline is worked out at this many times the display's pixels.
const WORK: usize = 2;

/// A premultiplied BGRA picture with float channels.
struct Plane {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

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

/// The offsets within `radius` pixels of a pixel, each with a weight that is 1
/// at the pixel itself and falls to 0 at the radius, which is what makes the
/// outline soft.
pub fn outline_kernel(radius: f32) -> Vec<(i32, i32, f32)> {
    let r = radius.ceil() as i32;
    let mut out = Vec::new();
    for dy in -r..=r {
        for dx in -r..=r {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if d < radius {
                out.push((dx, dy, 1.0 - d / radius));
            }
        }
    }
    out
}

/// Averages `block` by `block` source pixels into each of `dw` by `dh` pixels.
/// The source is placed with its top left corner at (`ox`, `oy`) in the grid
/// being averaged and anything outside it counts as clear.
fn box_down(src: &Plane, ox: usize, oy: usize, block: usize, dw: usize, dh: usize) -> Plane {
    let mut px = vec![[0.0f32; 4]; dw * dh];
    let norm = 1.0 / (block * block) as f32;
    for dy in 0..dh {
        for dx in 0..dw {
            let mut sum = [0.0f32; 4];
            for by in 0..block {
                let y = dy * block + by;
                if y < oy || y - oy >= src.h {
                    continue;
                }
                for bx in 0..block {
                    let x = dx * block + bx;
                    if x < ox || x - ox >= src.w {
                        continue;
                    }
                    let p = src.px[(y - oy) * src.w + (x - ox)];
                    for k in 0..4 {
                        sum[k] += p[k];
                    }
                }
            }
            px[dy * dw + dx] = sum.map(|v| v * norm);
        }
    }
    Plane { w: dw, h: dh, px }
}

/// The artwork's pixels, `art_w` by `art_h` premultiplied BGRA, drawn `factor`
/// times larger than the display's pixels (`factor` is at least 2 and even),
/// placed against the top right of a handle of `w_pt` by `h_pt` points on a
/// display with `scale` pixels to the point, with a soft white outline around
/// it inside the document window only. Returns the pixel size and the bytes.
pub fn compose(art: &[u8], art_w: usize, art_h: usize, factor: usize, w_pt: f32, h_pt: f32, scale: f32) -> (usize, usize, Vec<u8>) {
    let dw = (w_pt * scale).round() as usize;
    let dh = (h_pt * scale).round() as usize;
    let plane = Plane {
        w: art_w,
        h: art_h,
        px: art.chunks_exact(4).map(|p| [p[0], p[1], p[2], p[3]].map(|v| v as f32 / 255.0)).collect(),
    };
    // Right and top aligned in the big grid, like the artwork in its window.
    let ox = (dw * factor).saturating_sub(art_w);
    let mut work = box_down(&plane, ox, 0, factor / WORK, dw * WORK, dh * WORK);

    // The outline: how near each pixel is to the artwork, where the artwork is not.
    let kernel = outline_kernel(OUTLINE_WIDTH * scale * WORK as f32);
    let (left, top, right, bottom) = window_bounds(w_pt, h_pt);
    let step = 1.0 / (scale * WORK as f32);
    let alpha: Vec<f32> = work.px.iter().map(|p| p[3]).collect();
    for y in 0..work.h {
        let cover_y = span_coverage(y as f32 * step, step, top, bottom);
        for x in 0..work.w {
            let cover = cover_y * span_coverage(x as f32 * step, step, left, right);
            let own = alpha[y * work.w + x];
            if cover == 0.0 || own >= 1.0 {
                continue;
            }
            let mut near = 0.0f32;
            for &(kx, ky, weight) in &kernel {
                let (sx, sy) = (x as i32 + kx, y as i32 + ky);
                if sx < 0 || sy < 0 || sx >= work.w as i32 || sy >= work.h as i32 {
                    continue;
                }
                near = near.max(alpha[sy as usize * work.w + sx as usize] * weight);
            }
            let ring = OUTLINE_ALPHA * near * cover;
            // White under the artwork, so only what the artwork leaves shows.
            let p = &mut work.px[y * work.w + x];
            for v in p.iter_mut() {
                *v += (1.0 - own) * ring;
            }
        }
    }

    let done = box_down(&work, 0, 0, WORK, dw, dh);
    let mut bytes = Vec::with_capacity(dw * dh * 4);
    for p in &done.px {
        bytes.extend(p.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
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

    /// A solid square of opaque purple, `n` pixels a side, as BGRA.
    fn square(n: usize) -> Vec<u8> {
        std::iter::repeat([200u8, 40, 120, 255]).take(n * n).flatten().collect()
    }

    fn at(bytes: &[u8], w: usize, x: usize, y: usize) -> [u8; 4] {
        let i = (y * w + x) * 4;
        [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]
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
    fn kernel_is_round_and_fades_out() {
        let k = outline_kernel(2.5);
        assert!(k.iter().any(|&(x, y, w)| (x, y) == (0, 0) && w == 1.0));
        assert!(k.iter().all(|&(x, y, w)| ((x * x + y * y) as f32).sqrt() < 2.5 && w > 0.0 && w <= 1.0));
        assert!(!k.iter().any(|&(x, y, _)| x.abs() == 2 && y.abs() == 2));
    }

    #[test]
    fn factor_is_even_and_at_least_two() {
        assert_eq!(supersample_factor(1197, 74.8, 2.0), 8);
        assert_eq!(supersample_factor(300, 74.8, 2.0), 2);
        assert_eq!(supersample_factor(100, 74.8, 1.0), 2);
    }

    #[test]
    fn edges_are_antialiased() {
        // 11 art pixels at factor 4 is 2.75 display pixels: the last one is partly covered.
        let (w, _, bytes) = compose(&square(11), 11, 11, 4, 4.0, 4.0, 1.0);
        assert_eq!(w, 4);
        // The art is right aligned, so its left edge falls inside pixel 1.
        let edge = at(&bytes, w, 1, 0);
        assert!(edge[3] > 0 && edge[3] < 255, "{edge:?}");
        assert_eq!(at(&bytes, w, 2, 0)[3], 255);
    }

    #[test]
    fn outline_shows_inside_the_window_only() {
        // Artwork 8 by 8 pixels at the top right of a 20 by 20 handle: x 12..20, y 0..8.
        // The window is x < 16 and y >= 4.
        let (w_pt, h_pt) = (20.0, 20.0);
        let factor = 2;
        let (w, _, bytes) = compose(&square(8 * factor), 8 * factor, 8 * factor, factor, w_pt, h_pt, 1.0);
        // Left of the artwork, level with it and below the top overhang: a soft white.
        let ring = at(&bytes, w, 11, 5);
        assert!(ring[3] > 0 && ring[3] < 120, "{ring:?}");
        assert!(ring[0] == ring[1] && ring[1] == ring[2], "white, not tinted: {ring:?}");
        // Below the art, inside the window, there is a ring; below it, outside, none.
        assert!(at(&bytes, w, 14, 8)[3] > 0);
        assert_eq!(at(&bytes, w, 17, 8), [0, 0, 0, 0]);
        // Left of the art but above the window's top: none.
        assert_eq!(at(&bytes, w, 11, 2), [0, 0, 0, 0]);
    }

    #[test]
    fn artwork_itself_is_untouched_by_the_outline() {
        let (w, _, bytes) = compose(&square(16), 16, 16, 2, 20.0, 20.0, 1.0);
        assert_eq!(at(&bytes, w, 15, 3), [200, 40, 120, 255]);
    }

    #[test]
    fn no_outline_above_the_window_top() {
        // A short artwork well clear of the top overhang's reach: nothing above y = 0 exists,
        // so check the overhang rows next to the artwork's top instead.
        let (w, _, bytes) = compose(&square(8), 8, 8, 2, 12.0, 12.0, 1.0);
        // Artwork covers x 8..12, y 0..4 (the whole top overhang). Left of it, rows 0..4
        // are above the window: no ring. Row 5 is inside: ring.
        assert_eq!(at(&bytes, w, 6, 2)[3], 0);
        assert!(at(&bytes, w, 7, 4)[3] > 0);
    }
}
