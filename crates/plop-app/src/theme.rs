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
    pub button_hover: Hsla,
    pub card: Hsla,
    pub card_border: Hsla,
    pub bubble: Hsla,
    pub bubble_border: Hsla,
    /// A soft light spot on the glass.
    pub glint: Hsla,
}

impl Theme {
    /// A fill that lets a little of what is behind show through, or a solid
    /// one when the user asked for less transparency.
    pub fn glass(&self, color: Hsla, reduce_transparency: bool) -> Hsla {
        Hsla { a: if reduce_transparency { 1.0 } else { 0.86 }, ..color }
    }

    pub fn for_appearance(appearance: WindowAppearance) -> Theme {
        let dark = matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let h = |c: Rgba| -> Hsla { c.into() };
        if dark {
            Theme {
                dark,
                background: h(rgb(0x1e1e1e)),
                text: h(rgb(0xe8e8e8)),
                muted: h(rgb(0x9a9a9a)),
                selection: h(rgba(0x4a7bd466)),
                caret: h(rgb(0x6aa0f0)),
                button_hover: h(rgba(0xffffff1a)),
                card: h(rgb(0x2b2b2d)),
                card_border: h(rgb(0x4a4a4e)),
                bubble: h(rgb(0x3a4a66)),
                bubble_border: h(rgb(0x6a86b8)),
                glint: h(rgba(0xffffff2e)),
            }
        } else {
            Theme {
                dark,
                background: h(rgb(0xffffff)),
                text: h(rgb(0x1d1d1f)),
                muted: h(rgb(0x6e6e73)),
                selection: h(rgba(0x3a78e055)),
                caret: h(rgb(0x1a5fd0)),
                button_hover: h(rgba(0x0000001a)),
                card: h(rgb(0xf7f7f8)),
                card_border: h(rgb(0xc8c8cc)),
                bubble: h(rgb(0xcfe0fb)),
                bubble_border: h(rgb(0x7ea6e8)),
                glint: h(rgba(0xffffff99)),
            }
        }
    }
}
