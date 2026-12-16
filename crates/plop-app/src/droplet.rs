//! The look of a resting bubble: a droplet of glass in the mid 2000s manner.
//! Every pixel is worked out here from where it sits in the droplet, with no
//! outline. The edge comes from shading alone: a deeper color near the rim, a
//! soft curved highlight across the top, a gather of light near the bottom,
//! and a faint shadow underneath. The fisheye text goes between the body and
//! the highlight, so it looks set inside the glass.
//!
//! Positions are normalised to the droplet: its centre is (0, 0), its rim is
//! at radius 1, and y grows downward. Colors are premultiplied RGBA in 0..1.

use crate::bubble_shape::Outline;
use crate::transition::ramp;

pub type Rgba = [f32; 4];

/// All the colors and strengths for one appearance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Color and opacity at the centre of the body.
    pub body: [f32; 3],
    pub body_alpha: f32,
    /// Color and opacity at the rim, deeper than the centre.
    pub edge: [f32; 3],
    pub edge_alpha: f32,
    /// Light gathered near the bottom.
    pub glow: [f32; 3],
    pub glow_alpha: f32,
    /// The curved highlight near the top.
    pub highlight: [f32; 3],
    pub highlight_alpha: f32,
    pub shadow: [f32; 3],
    pub shadow_alpha: f32,
    /// The color the text is drawn in, for checking contrast.
    pub text: [f32; 3],
}

pub const LIGHT: Palette = Palette {
    body: [0.74, 0.89, 1.0],
    body_alpha: 0.72,
    edge: [0.40, 0.68, 0.97],
    edge_alpha: 0.85,
    glow: [0.70, 0.97, 0.98],
    glow_alpha: 0.60,
    highlight: [1.0, 1.0, 1.0],
    highlight_alpha: 0.62,
    shadow: [0.06, 0.16, 0.42],
    shadow_alpha: 0.26,
    text: [0.114, 0.114, 0.122],
};

pub const DARK: Palette = Palette {
    body: [0.08, 0.18, 0.42],
    body_alpha: 0.90,
    edge: [0.12, 0.09, 0.60],
    edge_alpha: 0.94,
    glow: [0.35, 0.80, 0.95],
    glow_alpha: 0.36,
    highlight: [0.85, 0.94, 1.0],
    highlight_alpha: 0.34,
    shadow: [0.0, 0.0, 0.0],
    shadow_alpha: 0.42,
    text: [0.91, 0.91, 0.91],
};

/// Yellow glass for a comment.
pub const YELLOW_LIGHT: Palette = Palette {
    body: [1.0, 0.93, 0.58],
    edge: [0.88, 0.66, 0.0],
    glow: [1.0, 0.95, 0.66],
    ..LIGHT
};

pub const YELLOW_DARK: Palette = Palette {
    body: [0.26, 0.20, 0.02],
    edge: [0.66, 0.52, 0.06],
    glow: [0.85, 0.70, 0.22],
    text: [1.0, 0.96, 0.80],
    ..DARK
};

/// Violet glass for an extracted bubble.
pub const VIOLET_LIGHT: Palette = Palette {
    body: [0.89, 0.77, 1.0],
    edge: [0.66, 0.42, 0.88],
    glow: [0.95, 0.88, 1.0],
    ..LIGHT
};

pub const VIOLET_DARK: Palette = Palette {
    body: [0.22, 0.11, 0.38],
    edge: [0.50, 0.30, 0.80],
    glow: [0.71, 0.55, 0.94],
    text: [0.95, 0.91, 1.0],
    ..DARK
};

/// The color of the glass: blue for related text, yellow for a comment and
/// violet for an extracted bubble.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Blue,
    Yellow,
    Violet,
}

pub fn palette(dark: bool, reduce_transparency: bool) -> Palette {
    tinted(Tint::Blue, dark, reduce_transparency)
}

pub fn tinted(tint: Tint, dark: bool, reduce_transparency: bool) -> Palette {
    let mut p = match (tint, dark) {
        (Tint::Blue, false) => LIGHT,
        (Tint::Blue, true) => DARK,
        (Tint::Yellow, false) => YELLOW_LIGHT,
        (Tint::Yellow, true) => YELLOW_DARK,
        (Tint::Violet, false) => VIOLET_LIGHT,
        (Tint::Violet, true) => VIOLET_DARK,
    };
    if reduce_transparency {
        p.body_alpha = 1.0;
        p.edge_alpha = 1.0;
    }
    p
}

/// Where the shadow sits below the droplet, and how far it reaches.
const SHADOW_DROP: f32 = 0.14;
const SHADOW_NEAR: f32 = 0.6;
const SHADOW_FAR: f32 = 1.3;
/// The highlight is an ellipse over the upper part.
const HIGHLIGHT_CENTRE_Y: f32 = -0.52;
const HIGHLIGHT_HALF_WIDTH: f32 = 0.74;
const HIGHLIGHT_HALF_HEIGHT: f32 = 0.40;
/// The glow is an ellipse near the bottom.
const GLOW_CENTRE_Y: f32 = 0.70;
const GLOW_HALF_WIDTH: f32 = 0.78;
const GLOW_HALF_HEIGHT: f32 = 0.46;

/// How far the room around the droplet must reach, in droplet radii, for the
/// shadow to fit.
pub const SHADOW_REACH: f32 = SHADOW_FAR - 1.0 + SHADOW_DROP;

fn premul(color: [f32; 3], alpha: f32) -> Rgba {
    [color[0] * alpha, color[1] * alpha, color[2] * alpha, alpha]
}

/// `top` laid over `bottom`.
pub fn over(top: Rgba, bottom: Rgba) -> Rgba {
    let k = 1.0 - top[3];
    [top[0] + bottom[0] * k, top[1] + bottom[1] * k, top[2] + bottom[2] * k, top[3] + bottom[3] * k]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// How much of the pixel at radius `r` lies inside the rim; `aa` is one pixel
/// in droplet radii.
pub fn coverage(r: f32, aa: f32) -> f32 {
    ((1.0 - r) / aa + 0.5).clamp(0.0, 1.0)
}

pub fn shadow(x: f32, y: f32, p: &Palette) -> Rgba {
    shadow_of(&Outline::CIRCLE, x, y, p)
}

/// The shadow of a droplet with the given outline.
pub fn shadow_of(o: &Outline, x: f32, y: f32, p: &Palette) -> Rgba {
    let d = o.rho(x, y - SHADOW_DROP);
    premul(p.shadow, p.shadow_alpha * (1.0 - ramp(d, SHADOW_NEAR, SHADOW_FAR)))
}

/// How much of the pixel at `(x, y)` lies inside the outline; `aa` is one
/// pixel in droplet radii.
pub fn coverage_of(o: &Outline, x: f32, y: f32, aa: f32) -> f32 {
    (-o.sd(x, y) / aa + 0.5).clamp(0.0, 1.0)
}

/// The glass itself with the light gathered at its foot, before any text.
pub fn body(x: f32, y: f32, aa: f32, p: &Palette) -> Rgba {
    body_of(&Outline::CIRCLE, x, y, aa, p)
}

pub fn body_of(o: &Outline, x: f32, y: f32, aa: f32, p: &Palette) -> Rgba {
    let c = coverage_of(o, x, y, aa);
    if c == 0.0 {
        return [0.0; 4];
    }
    let r = o.rho(x, y);
    let depth = ramp(r, 0.5, 1.0);
    let colour = mix(p.body, p.edge, depth);
    let alpha = p.body_alpha + (p.edge_alpha - p.body_alpha) * depth;
    let base = premul(colour, alpha);
    let g = ((x / GLOW_HALF_WIDTH).powi(2) + ((y - GLOW_CENTRE_Y) / GLOW_HALF_HEIGHT).powi(2)).sqrt();
    let glow = premul(p.glow, p.glow_alpha * (1.0 - ramp(g, 0.0, 1.0)));
    let lit = over(glow, base);
    [lit[0] * c, lit[1] * c, lit[2] * c, lit[3] * c]
}

/// The soft curved highlight across the upper part, kept inside the rim.
pub fn highlight(x: f32, y: f32, p: &Palette) -> Rgba {
    highlight_of(&Outline::CIRCLE, x, y, p)
}

pub fn highlight_of(o: &Outline, x: f32, y: f32, p: &Palette) -> Rgba {
    let r = o.rho(x, y);
    let ey = (y - HIGHLIGHT_CENTRE_Y) / HIGHLIGHT_HALF_HEIGHT;
    let e = ((x / HIGHLIGHT_HALF_WIDTH).powi(2) + ey * ey).sqrt();
    let shape = 1.0 - ramp(e, 0.5, 1.0);
    let top_to_bottom = 1.0 - ramp(ey, -0.7, 0.9);
    let inside = 1.0 - ramp(r, 0.84, 0.97);
    premul(p.highlight, p.highlight_alpha * shape * top_to_bottom * inside)
}

/// The finished droplet as BGRA bytes with straight alpha, `side` by `side` pixels. The droplet
/// has diameter `diameter` pixels and sits in the middle, with the rest of
/// the picture left for its shadow. `text` is the bent text as BGRA bytes,
/// `diameter` by `diameter`, or empty for none.
pub fn render(text: &[u8], diameter: usize, side: usize, p: &Palette) -> Vec<u8> {
    render_outlined(text, diameter, side, p, &Outline::CIRCLE)
}

/// Like `render` for a droplet with the given outline, which fills the
/// `diameter` square in the middle of the picture. The shape, its shadow, rim
/// and highlight all follow the outline.
pub fn render_outlined(text: &[u8], diameter: usize, side: usize, p: &Palette, o: &Outline) -> Vec<u8> {
    let mut out = vec![0u8; side * side * 4];
    let radius = diameter as f32 / 2.0;
    let centre = side as f32 / 2.0;
    let aa = 1.0 / radius;
    let offset = (side - diameter) / 2;
    for py in 0..side {
        for px in 0..side {
            let (x, y) = ((px as f32 + 0.5 - centre) / radius, (py as f32 + 0.5 - centre) / radius);
            // The shadow lies outside the glass and does not muddy it.
            let k = 1.0 - coverage_of(o, x, y, aa);
            let sh = shadow_of(o, x, y, p).map(|v| v * k);
            let mut c = over(body_of(o, x, y, aa, p), sh);
            if !text.is_empty() && px >= offset && py >= offset && px < offset + diameter && py < offset + diameter {
                let at = ((py - offset) * diameter + (px - offset)) * 4;
                let t = [text[at + 2], text[at + 1], text[at], text[at + 3]].map(|b| b as f32 / 255.0);
                // The text lies on the glass, so it only shows where there is glass.
                let k = coverage_of(o, x, y, aa);
                c = over([t[0] * k, t[1] * k, t[2] * k, t[3] * k], c);
            }
            c = over(highlight_of(o, x, y, p), c);
            let at = (py * side + px) * 4;
            // GPUI wants straight alpha, so the colors are divided by it.
            let a = c[3].max(1e-6);
            let byte = |v: f32| (v / a * 255.0).round().clamp(0.0, 255.0) as u8;
            out[at] = byte(c[2]);
            out[at + 1] = byte(c[1]);
            out[at + 2] = byte(c[0]);
            out[at + 3] = (c[3] * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const AA: f32 = 0.05;

    fn luminance(c: [f32; 3]) -> f32 {
        let lin = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
    }

    fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// The glass with highlight over a backdrop, as an opaque color.
    fn glass_over(x: f32, y: f32, p: &Palette, backdrop: [f32; 3]) -> [f32; 3] {
        let c = over(highlight(x, y, p), body(x, y, AA, p));
        let back = [backdrop[0], backdrop[1], backdrop[2], 1.0];
        let c = over(c, back);
        [c[0], c[1], c[2]]
    }

    #[test]
    fn text_keeps_its_contrast_in_light_and_dark_over_any_backdrop() {
        // Where the text sits: inside the circle, from the middle to the upper
        // part where the highlight is strongest.
        for (p, name) in [
            (LIGHT, "light"),
            (DARK, "dark"),
            (YELLOW_LIGHT, "yellow light"),
            (YELLOW_DARK, "yellow dark"),
            (VIOLET_LIGHT, "violet light"),
            (VIOLET_DARK, "violet dark"),
        ] {
            for backdrop in [[0.0; 3], [1.0; 3], [0.5; 3]] {
                for (x, y) in [(0.0, 0.0), (0.0, -0.5), (0.3, -0.4), (-0.4, 0.3), (0.0, 0.5), (0.5, 0.0)] {
                    let ratio = contrast(p.text, glass_over(x, y, &p, backdrop));
                    assert!(ratio >= 4.5, "{name} contrast {ratio:.2} at ({x},{y}) over {backdrop:?}");
                }
            }
        }
    }

    #[test]
    fn every_tint_is_solid_with_reduced_transparency_and_see_through_otherwise() {
        for tint in [Tint::Blue, Tint::Yellow, Tint::Violet] {
            for dark in [false, true] {
                assert_eq!(body(0.0, -0.1, AA, &tinted(tint, dark, true))[3], 1.0);
                assert!(body(0.0, -0.1, AA, &tinted(tint, dark, false))[3] < 1.0);
            }
        }
        assert_eq!(tinted(Tint::Blue, false, false), LIGHT);
        assert_ne!(tinted(Tint::Yellow, false, false).body, LIGHT.body);
    }

    #[test]
    fn with_reduced_transparency_the_body_is_solid() {
        let p = palette(false, true);
        for (x, y) in [(0.0, 0.0), (0.6, 0.2), (0.0, 0.9)] {
            assert_eq!(body(x, y, AA, &p)[3], 1.0);
        }
        assert!(body(0.0, 0.0, AA, &palette(false, false))[3] < 1.0);
    }

    #[test]
    fn the_body_is_clear_outside_the_rim_and_has_no_stroke() {
        let p = LIGHT;
        assert_eq!(body(1.2, 0.0, AA, &p), [0.0; 4]);
        // Just inside the rim the colour is the deep edge colour, with no
        // separate line: it changes smoothly with radius.
        let a = body(0.90, 0.0, AA, &p);
        let b = body(0.94, 0.0, AA, &p);
        for i in 0..4 {
            assert!((a[i] - b[i]).abs() < 0.08, "edge jumps at channel {i}");
        }
    }

    #[test]
    fn the_edge_is_deeper_than_the_middle() {
        for p in [LIGHT, DARK] {
            let mid = body(0.0, -0.1, AA, &p);
            let rim = body(0.0, 0.93, AA, &p);
            let straight = |c: Rgba| luminance([c[0] / c[3], c[1] / c[3], c[2] / c[3]]);
            // The foot has the glow, so compare the sides instead.
            let side = body(0.93, 0.0, AA, &p);
            assert!(straight(side) < straight(mid), "edge not deeper");
            assert!(rim[3] > 0.0);
        }
    }

    #[test]
    fn the_highlight_is_in_the_upper_part_and_fades_down() {
        let p = LIGHT;
        let top = highlight(0.0, -0.55, &p)[3];
        assert!(top > 0.2 && top <= p.highlight_alpha);
        assert_eq!(highlight(0.0, 0.5, &p)[3], 0.0);
        assert!(highlight(0.0, -0.3, &p)[3] < top);
        // Soft, never a hard blob: neighbouring points differ little.
        assert!((highlight(0.0, -0.55, &p)[3] - highlight(0.02, -0.55, &p)[3]).abs() < 0.02);
        // Kept inside the rim.
        assert_eq!(highlight(0.0, -0.99, &p)[3], 0.0);
    }

    #[test]
    fn the_glow_gathers_near_the_bottom() {
        let p = LIGHT;
        let foot = body(0.0, 0.7, AA, &p);
        let head = body(0.0, -0.7, AA, &p);
        assert!(foot[1] / foot[3] > head[1] / head[3] - 0.5);
        let plain = Palette { glow_alpha: 0.0, ..p };
        assert!(foot[3] > body(0.0, 0.7, AA, &plain)[3]);
    }

    #[test]
    fn the_shadow_is_below_and_fades_to_nothing() {
        let p = LIGHT;
        let below = shadow(0.0, 1.1, &p)[3];
        let above = shadow(0.0, -1.1, &p)[3];
        assert!(below > above);
        assert_eq!(shadow(0.0, 1.0 + SHADOW_REACH + 0.01, &p)[3], 0.0);
        assert_eq!(shadow(1.5, 0.0, &p)[3], 0.0);
    }

    #[test]
    fn the_rendered_picture_has_glass_in_the_middle_and_nothing_in_the_corners() {
        let side = 60;
        let out = render(&[], 40, side, &LIGHT);
        let alpha = |x: usize, y: usize| out[(y * side + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(side - 1, 0), 0);
        assert!(alpha(30, 30) > 150);
        assert!(alpha(30, 55) > 0, "shadow below the droplet");
    }

    #[test]
    fn text_shows_in_the_picture_where_the_text_is() {
        let d = 40;
        let mut text = vec![0u8; d * d * 4];
        let at = (20 * d + 20) * 4;
        text[at..at + 4].copy_from_slice(&[0, 0, 0, 255]);
        let with = render(&text, d, 60, &LIGHT);
        let without = render(&[], d, 60, &LIGHT);
        let pixel = ((20 + 10) * 60 + (20 + 10)) * 4;
        assert_ne!(with[pixel..pixel + 4], without[pixel..pixel + 4]);
        assert!(with[pixel] < without[pixel]);
    }

    #[test]
    fn alpha_compositing_is_the_usual_over() {
        assert_eq!(over([0.5, 0.0, 0.0, 0.5], [0.0, 0.0, 1.0, 1.0]), [0.5, 0.0, 0.5, 1.0]);
    }

    #[test]
    fn the_circle_outline_renders_exactly_as_before() {
        let text = vec![200u8; 24 * 24 * 4];
        assert_eq!(render(&text, 24, 40, &YELLOW_LIGHT), render_outlined(&text, 24, 40, &YELLOW_LIGHT, &Outline::CIRCLE));
        for (x, y) in [(0.0, 0.0), (0.4, -0.7), (1.1, 0.2)] {
            assert_eq!(body(x, y, AA, &LIGHT), body_of(&Outline::CIRCLE, x, y, AA, &LIGHT));
            assert_eq!(shadow(x, y, &LIGHT), shadow_of(&Outline::CIRCLE, x, y, &LIGHT));
        }
    }

    #[test]
    fn a_pinched_droplet_has_its_glass_and_shadow_in_the_tail() {
        use crate::bubble_shape::Pinch;
        let side = 80;
        let alpha = |o: &Outline, x: usize, y: usize| render_outlined(&[], 60, side, &YELLOW_LIGHT, o)[(y * side + x) * 4 + 3];
        let circle = Outline::CIRCLE;
        let left = Outline::new(Pinch::BottomLeft, 30.0);
        let right = Outline::new(Pinch::BottomRight, 30.0);
        // Pixels inside the tail corner of the 60 pixel droplet at offset 10.
        let (lx, rx, y) = (12, 67, 67);
        assert!(alpha(&left, lx, y) > alpha(&circle, lx, y) + 100, "glass fills the left tail");
        assert!(alpha(&right, rx, y) > alpha(&circle, rx, y) + 100);
        assert!(alpha(&left, rx, y) < 200, "the right corner stays round");
        // The tail is glass: deep rim colour, not shadow.
        assert!(alpha(&left, lx, y) > 200);
    }

    #[test]
    fn the_highlight_stays_inside_a_pinched_rim() {
        use crate::bubble_shape::Pinch;
        let o = Outline::new(Pinch::BottomLeft, 20.0);
        assert_eq!(highlight_of(&o, -0.9, 0.9, &LIGHT)[3], 0.0);
        assert!(highlight_of(&o, 0.0, -0.5, &LIGHT)[3] > 0.1);
    }

    /// FNV-1a of the bytes of a circle droplet, taken from the 0.4.4 renderer.
    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(1469598103934665603u64, |h, &b| (h ^ b as u64).wrapping_mul(1099511628211))
    }

    #[test]
    fn the_circle_droplet_is_byte_for_byte_the_one_of_0_4_4() {
        let text: Vec<u8> = (0..24 * 24 * 4).map(|i| (i * 7 % 251) as u8).collect();
        assert_eq!(fnv(&render(&text, 24, 40, &LIGHT)), 0xb6e0f99fd9729b51);
        assert_eq!(fnv(&render(&text, 24, 40, &YELLOW_LIGHT)), 0xf496b028dc7c3634);
    }
}
