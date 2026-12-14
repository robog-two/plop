//! The Beginning and End bars: where they sit, given the content height,
//! the window height and the scroll position. Pure, so it needs no window.

/// Height of each bar, about a regular macOS title bar.
pub const BAR_HEIGHT: f32 = 30.0;
/// Space between a bar and the text next to it.
pub const BAR_GAP: f32 = 12.0;

/// A bar's top edge and height, in document coordinates (unscrolled).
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

/// Where the text starts, below the Beginning bar.
pub fn text_top() -> f32 {
    BAR_HEIGHT + BAR_GAP
}

/// `content_height` is the bottom of the last paragraph plus its gap, measured
/// from the text top. A short document puts the End bar at the window bottom.
pub fn edges(content_height: f32, view_height: f32) -> Edges {
    let begin = Bar { top: 0.0, height: BAR_HEIGHT };
    let end_top = (text_top() + content_height).max(view_height - BAR_HEIGHT);
    let end = Bar { top: end_top, height: BAR_HEIGHT };
    let max_scroll = (end_top + BAR_HEIGHT - view_height).max(0.0);
    Edges { begin, end, max_scroll }
}

/// A bar's top in the window for a scroll position, or None when it is
/// entirely out of view.
pub fn on_screen(bar: Bar, scroll: f32, view_height: f32) -> Option<f32> {
    let top = bar.top - scroll;
    (top + bar.height > 0.0 && top < view_height).then_some(top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_document_pins_bars_to_top_and_bottom() {
        let e = edges(100.0, 800.0);
        assert_eq!(e.begin.top, 0.0);
        assert_eq!(e.end.top + e.end.height, 800.0);
        assert_eq!(e.max_scroll, 0.0);
    }

    #[test]
    fn tall_document_puts_end_bar_after_the_text() {
        let e = edges(2000.0, 800.0);
        assert_eq!(e.end.top, text_top() + 2000.0);
        assert_eq!(e.max_scroll, text_top() + 2000.0 + BAR_HEIGHT - 800.0);
    }

    #[test]
    fn scrolled_to_the_top_shows_begin_only() {
        let e = edges(2000.0, 800.0);
        assert_eq!(on_screen(e.begin, 0.0, 800.0), Some(0.0));
        assert_eq!(on_screen(e.end, 0.0, 800.0), None);
    }

    #[test]
    fn scrolled_to_the_bottom_shows_end_flush_with_the_window() {
        let e = edges(2000.0, 800.0);
        assert_eq!(on_screen(e.begin, e.max_scroll, 800.0), None);
        let top = on_screen(e.end, e.max_scroll, 800.0).unwrap();
        assert!((top + e.end.height - 800.0).abs() < 1e-3);
    }

    #[test]
    fn a_document_just_over_the_window_scrolls_a_little() {
        let e = edges(760.0, 800.0);
        assert!(e.max_scroll > 0.0);
        assert!(on_screen(e.begin, 0.0, 800.0).is_some());
        assert!(on_screen(e.end, e.max_scroll, 800.0).is_some());
    }
}
