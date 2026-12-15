//! The Beginning and End bars: where they sit, given the content height,
//! the editor's height, its insets from the window edges and the scroll
//! position. The bars carry no text and sit flush with the window edges, so
//! they reach under the title bar and past the editor's side margins. Pure,
//! so it needs no window.

/// Height of each bar, about a regular macOS title bar.
pub const BAR_HEIGHT: f32 = 38.0;
/// Space between a bar and the text next to it.
pub const BAR_GAP: f32 = 24.0;

/// A bar's top edge and height, in editor coordinates (unscrolled). The top
/// is negative for the Beginning bar when the editor starts below the window top.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub top: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edges {
    pub begin: Bar,
    pub end: Bar,
    /// The furthest the document can scroll so the End bar is fully in view.
    pub max_scroll: f32,
}

/// Where the text starts (editor coordinates). The Beginning bar starts
/// `top_inset` above the editor's top, so the visible gap is `BAR_GAP`.
pub fn text_top(top_inset: f32) -> f32 {
    BAR_HEIGHT + BAR_GAP - top_inset
}

/// `content_height` is the bottom of the last paragraph plus its gap, measured
/// from `text_top(top_inset)`. `top_inset` and `bottom_inset` are how far the editor is
/// from the window's top and bottom edges. A short document puts the End bar
/// at the window bottom.
pub fn edges(content_height: f32, view_height: f32, top_inset: f32, bottom_inset: f32) -> Edges {
    let begin = Bar { top: -top_inset, height: BAR_HEIGHT };
    let window_bottom = view_height + bottom_inset;
    let end_top = (text_top(top_inset) + content_height).max(window_bottom - BAR_HEIGHT);
    let end = Bar { top: end_top, height: BAR_HEIGHT };
    let max_scroll = (end_top + BAR_HEIGHT - window_bottom).max(0.0);
    Edges { begin, end, max_scroll }
}

/// A bar's top (editor coordinates) for a scroll position, or None when it is
/// entirely outside the window.
pub fn on_screen(bar: Bar, scroll: f32, view_height: f32, top_inset: f32, bottom_inset: f32) -> Option<f32> {
    let top = bar.top - scroll;
    (top + bar.height > -top_inset && top < view_height + bottom_inset).then_some(top)
}

#[cfg(test)]
mod tests {
    use super::*;

    const V: f32 = 800.0;
    const TOP: f32 = 28.0;
    const BOTTOM: f32 = 0.0;

    #[test]
    fn short_document_pins_bars_to_top_and_bottom() {
        let e = edges(100.0, V, TOP, BOTTOM);
        assert_eq!(on_screen(e.begin, 0.0, V, TOP, BOTTOM).unwrap() + TOP, 0.0);
        assert_eq!(e.end.top + e.end.height, V + BOTTOM);
        assert_eq!(e.max_scroll, 0.0);
    }

    #[test]
    fn tall_document_puts_end_bar_after_the_text() {
        let e = edges(2000.0, V, TOP, BOTTOM);
        assert_eq!(e.end.top, text_top(TOP) + 2000.0);
        assert_eq!(e.max_scroll, text_top(TOP) + 2000.0 + BAR_HEIGHT - V);
    }

    #[test]
    fn gap_below_the_begin_bar_is_bar_gap_at_any_top_inset() {
        for inset in [0.0, TOP] {
            let visible_bottom = -inset + BAR_HEIGHT;
            let gap = text_top(inset) - visible_bottom;
            assert!((gap - BAR_GAP).abs() < 1e-3, "inset {inset}: gap {gap}");
        }
    }

    #[test]
    fn end_bar_sits_flush_with_the_window_bottom_for_a_short_document() {
        for inset in [0.0, TOP] {
            for bottom in [0.0, 10.0] {
                let e = edges(50.0, V, inset, bottom);
                assert_eq!(e.end.top + e.end.height, V + bottom);
                assert_eq!(e.max_scroll, 0.0);
            }
        }
    }

    #[test]
    fn scrolled_to_the_top_shows_begin_only() {
        let e = edges(2000.0, V, TOP, BOTTOM);
        assert!(on_screen(e.begin, 0.0, V, TOP, BOTTOM).is_some());
        assert_eq!(on_screen(e.end, 0.0, V, TOP, BOTTOM), None);
    }

    #[test]
    fn scrolled_to_the_bottom_shows_end_flush_with_the_window() {
        let e = edges(2000.0, V, TOP, 10.0);
        assert_eq!(on_screen(e.begin, e.max_scroll, V, TOP, 10.0), None);
        let top = on_screen(e.end, e.max_scroll, V, TOP, 10.0).unwrap();
        assert!((top + e.end.height - (V + 10.0)).abs() < 1e-3);
    }

    #[test]
    fn a_document_just_over_the_window_scrolls_a_little() {
        let e = edges(760.0, V, TOP, BOTTOM);
        assert!(e.max_scroll > 0.0);
        assert!(on_screen(e.begin, 0.0, V, TOP, BOTTOM).is_some());
        assert!(on_screen(e.end, e.max_scroll, V, TOP, BOTTOM).is_some());
    }

    #[test]
    fn bars_touch_the_window_edges_with_no_gap() {
        for inset in [0.0, TOP] {
            for bottom in [0.0, 28.0] {
                // Window y is editor y plus the top inset.
                let e = edges(2000.0, V, inset, bottom);
                let top = on_screen(e.begin, 0.0, V, inset, bottom).unwrap();
                assert_eq!(top + inset, 0.0);
                let top = on_screen(e.end, e.max_scroll, V, inset, bottom).unwrap();
                assert!((top + BAR_HEIGHT + inset - (V + inset + bottom)).abs() < 1e-3);
                let e = edges(50.0, V, inset, bottom);
                assert_eq!(e.end.top + e.end.height + inset, V + inset + bottom);
            }
        }
    }

    #[test]
    fn begin_bar_scrolls_away_smoothly_and_goes_only_when_fully_offscreen() {
        let e = edges(2000.0, V, TOP, BOTTOM);
        for scroll in [1.0, 10.0, 20.0, BAR_HEIGHT - 0.5] {
            let top = on_screen(e.begin, scroll, V, TOP, BOTTOM).expect("still partly in the window");
            // Window y is editor y plus the top inset: the bar moves up with the text.
            assert!((top + TOP + scroll).abs() < 1e-3, "scroll {scroll}: top {top}");
        }
        assert_eq!(on_screen(e.begin, BAR_HEIGHT, V, TOP, BOTTOM), None);
    }

    #[test]
    fn end_bar_scrolls_in_and_out_with_the_document() {
        let e = edges(2000.0, V, TOP, BOTTOM);
        let window_bottom = V + BOTTOM;
        // One point of the bar in view, then just out of view.
        assert!(on_screen(e.end, e.end.top - window_bottom + 1.0, V, TOP, BOTTOM).is_some());
        assert_eq!(on_screen(e.end, e.end.top - window_bottom, V, TOP, BOTTOM), None);
    }
}
