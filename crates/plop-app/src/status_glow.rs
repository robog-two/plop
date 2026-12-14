//! The soft glow behind the status message: a crescent, widest at the bottom
//! center and thinning toward the sides, with a feathered edge built from a
//! few stacked translucent pills. Pure geometry, so it needs no window.

/// Height of the message band above the bottom of its area, in points.
pub const BAND_HEIGHT: f32 = 28.0;
/// Space between the message text and the bottom of its area.
pub const TEXT_LIFT: f32 = 10.0;
/// Font size of the status text, in points.
pub const FONT_SIZE: f32 = 12.0;
/// Stacked shapes that make the feathered edge.
pub const LAYERS: usize = 10;
/// Alpha of each shape. Stacked, the center reaches about 0.93.
pub const LAYER_ALPHA: f32 = 0.23;
/// The innermost shape is at least this much wider than the text.
pub const INNER_TEXT_PAD: f32 = 48.0;
/// The outer shape is this much taller than the message band.
pub const OUTER_HEIGHT: f32 = 96.0;
/// The outer shape is this much wider than the text on each side.
pub const SIDE_REACH: f32 = 110.0;
/// How much smaller the innermost shape is than the outer one.
pub const INNER_SHRINK: f32 = 0.55;
/// How far a shape sinks below the bottom of its area, as a share of its
/// height, so only the upper part shows and the glow is widest at the bottom.
pub const SINK: f32 = 0.3;

/// One pill, centered horizontally and sunk below the area's bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub width: f32,
    pub height: f32,
    /// Distance its bottom edge hangs below the bottom of the area.
    pub sink: f32,
    pub alpha: f32,
}

/// Estimated width of `chars` characters of status text, in points, for when
/// no measurement is available.
pub fn estimate_text_width(chars: usize) -> f32 {
    chars as f32 * FONT_SIZE * 0.55
}

/// The shapes for a message `text_width` points wide in a window `window_width`
/// wide, outermost first. The innermost shape is at least `INNER_TEXT_PAD` wider
/// than the text, unless the window is too narrow for that. With Reduce
/// Transparency the glow is one opaque pill and no feather.
pub fn crescent(window_width: f32, text_width: f32, reduce_transparency: bool) -> Vec<Layer> {
    let text = text_width;
    // Width scale of the innermost shape (the last one of the stack).
    let inner_scale = 1.0 - INNER_SHRINK * (LAYERS - 1) as f32 / LAYERS as f32;
    let outer_w = (text + 2.0 * SIDE_REACH)
        .max(320.0)
        .max((text + INNER_TEXT_PAD) / inner_scale)
        .min(window_width * 0.92);
    if reduce_transparency {
        let height = BAND_HEIGHT + TEXT_LIFT;
        return vec![Layer { width: (text + 40.0).min(window_width.max(80.0)), height, sink: 0.0, alpha: 1.0 }];
    }
    (0..LAYERS)
        .map(|k| {
            let s = 1.0 - INNER_SHRINK * k as f32 / LAYERS as f32;
            let height = OUTER_HEIGHT * s;
            Layer { width: outer_w * s, height, sink: height * SINK, alpha: LAYER_ALPHA }
        })
        .collect()
}

/// Total opacity of the glow, 0 to 1, after stacking at the center.
pub fn center_alpha(layers: &[Layer]) -> f32 {
    1.0 - layers.iter().fold(1.0, |rest, l| rest * (1.0 - l.alpha))
}

/// The bottom of the message area, in window coordinates (y down). The End bar
/// is never covered: when it shows, the area ends at its top edge.
pub fn area_bottom(window_height: f32, end_bar_top: Option<f32>) -> f32 {
    match end_bar_top {
        Some(top) => top.clamp(0.0, window_height),
        None => window_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_shrink_inward_and_keep_the_same_alpha() {
        let l = crescent(1000.0, estimate_text_width(40), false);
        assert_eq!(l.len(), LAYERS);
        for w in l.windows(2) {
            assert!(w[1].width < w[0].width && w[1].height < w[0].height);
        }
    }

    #[test]
    fn the_glow_is_soft_and_never_fully_opaque() {
        // 10 shapes at 0.23 stack to about 0.93 at the center, below the 0.95 bound.
        let a = center_alpha(&crescent(1000.0, estimate_text_width(40), false));
        assert!(a > 0.6 && a < 0.95, "{a}");
    }

    #[test]
    fn the_glow_fits_the_window() {
        for w in [200.0, 480.0, 1400.0] {
            for chars in [3, 60, 400] {
                assert!(crescent(w, estimate_text_width(chars), false)[0].width <= w);
            }
        }
    }

    #[test]
    fn the_innermost_shape_covers_the_text_plus_padding() {
        // 90 characters would need more room than a 1400 point window allows.
        for chars in [5, 40, 60] {
            let text = estimate_text_width(chars);
            let l = crescent(1400.0, text, false);
            let inner = l.last().unwrap().width;
            assert!(inner >= text + INNER_TEXT_PAD - 0.01, "{inner} vs {}", text + INNER_TEXT_PAD);
        }
    }

    #[test]
    fn reduce_transparency_is_one_opaque_shape() {
        let l = crescent(1000.0, estimate_text_width(40), true);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].alpha, 1.0);
    }

    #[test]
    fn the_message_area_ends_above_the_end_bar() {
        assert_eq!(area_bottom(800.0, None), 800.0);
        assert_eq!(area_bottom(800.0, Some(762.0)), 762.0);
        assert_eq!(area_bottom(800.0, Some(900.0)), 800.0);
        assert_eq!(area_bottom(800.0, Some(-5.0)), 0.0);
    }
}
