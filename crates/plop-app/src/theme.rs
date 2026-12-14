//! Colors for light and dark appearance.

use gpui::{rgb, rgba, Hsla, Rgba, WindowAppearance};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub background: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub selection: Hsla,
    pub caret: Hsla,
    /// The popover: opaque white, or the dark system window color.
    pub card: Hsla,
    /// The face of the small buttons in the popover.
    pub button: Hsla,
    /// The Beginning and End bars.
    pub bar: Hsla,
}

impl Theme {
    /// The theme for a window. For development snapshots, PLOP_APPEARANCE
    /// set to dark or light decides instead of the system.
    pub fn current(window: &gpui::Window) -> Theme {
        #[cfg(feature = "snapshot")]
        match std::env::var("PLOP_APPEARANCE").as_deref() {
            Ok("dark") => return Theme::for_appearance(WindowAppearance::Dark),
            Ok("light") => return Theme::for_appearance(WindowAppearance::Light),
            _ => {}
        }
        Theme::for_appearance(window.appearance())
    }

    pub fn for_appearance(appearance: WindowAppearance) -> Theme {
        let dark = matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let h = |c: Rgba| -> Hsla { c.into() };
        // Brand purple from assets/windowdecor.svg, tinted for contrast on dark surfaces.
        if dark {
            Theme {
                dark,
                background: h(rgb(0x1e1e1e)),
                text: h(rgb(0xe8e8e8)),
                muted: h(rgb(0x9a9a9a)),
                selection: h(rgba(0x786df066)),
                caret: h(rgb(0xc7c3ff)),
                card: h(rgb(0x2c2c2e)),
                button: h(rgb(0x4a4a4d)),
                bar: h(rgb(0x786df0)),
            }
        } else {
            Theme {
                dark,
                background: h(rgb(0xffffff)),
                text: h(rgb(0x1d1d1f)),
                muted: h(rgb(0x6e6e73)),
                selection: h(rgba(0x2e22e82b)),
                caret: h(rgb(0x2e22e8)),
                card: h(rgb(0xffffff)),
                button: h(rgb(0xe9e9ec)),
                bar: h(rgb(0x2e22e8)),
            }
        }
    }
}
