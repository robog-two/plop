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
    /// The face of a comment bubble, and the text on it.
    pub comment: Hsla,
    pub comment_text: Hsla,
    /// The glossy gradient of a comment bubble, from its top to its bottom.
    pub comment_top: Hsla,
    pub comment_bottom: Hsla,
    /// The same for an extracted bubble, which is a clear violet.
    pub idea: Hsla,
    pub idea_text: Hsla,
    pub idea_top: Hsla,
    pub idea_bottom: Hsla,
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
                comment: h(rgb(0x5c4c0e)),
                comment_text: h(rgb(0xfff4cc)),
                comment_top: h(rgb(0x624f12)),
                comment_bottom: h(rgb(0x4a3b0c)),
                idea: h(rgb(0x4c2a7a)),
                idea_text: h(rgb(0xf3e8ff)),
                idea_top: h(rgb(0x56318a)),
                idea_bottom: h(rgb(0x3f2266)),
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
                comment: h(rgb(0xffe680)),
                comment_text: h(rgb(0x1d1d1f)),
                comment_top: h(rgb(0xfff5bd)),
                comment_bottom: h(rgb(0xffd94f)),
                idea: h(rgb(0xe0c0ff)),
                idea_text: h(rgb(0x1d1d1f)),
                idea_top: h(rgb(0xefdcff)),
                idea_bottom: h(rgb(0xd2a8ff)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance of a color.
    fn luminance(color: Hsla) -> f32 {
        let c = color.to_rgb();
        let linear = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
    }

    /// WCAG contrast ratio, from 1.0 to 21.0.
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn bar_contrasts_with_background_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            let ratio = contrast(theme.bar, theme.background);
            assert!(ratio >= 3.0, "{appearance:?}: bar contrast {ratio:.2} is below 3.0");
        }
    }

    #[test]
    fn comment_text_is_readable_on_the_comment_face_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            let ratio = contrast(theme.comment_text, theme.comment);
            assert!(ratio >= 4.5, "{appearance:?}: comment text contrast {ratio:.2} is below 4.5");
            for end in [theme.comment_top, theme.comment_bottom] {
                let ratio = contrast(theme.comment_text, end);
                assert!(ratio >= 4.5, "{appearance:?}: comment text contrast {ratio:.2} on the gradient is below 4.5");
            }
        }
    }

    /// `over` laid over `under` with the given alpha, as the gloss band is.
    fn composite(over: Hsla, alpha: f32, under: Hsla) -> Hsla {
        let (o, u) = (over.to_rgb(), under.to_rgb());
        let mix = |a: f32, b: f32| a * alpha + b * (1.0 - alpha);
        Rgba { r: mix(o.r, u.r), g: mix(o.g, u.g), b: mix(o.b, u.b), a: 1.0 }.into()
    }

    #[test]
    fn comment_text_is_readable_under_the_gloss_band_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            let alpha = plop_app::bubble_shape::max_gloss_alpha(theme.dark);
            let white: Hsla = rgb(0xffffff).into();
            for stop in [theme.comment_top, theme.comment_bottom, theme.comment] {
                let ratio = contrast(theme.comment_text, composite(white, alpha, stop));
                assert!(ratio >= 4.5, "{appearance:?}: comment text contrast {ratio:.2} under the gloss is below 4.5");
            }
        }
    }

    #[test]
    fn idea_text_is_readable_on_the_idea_face_and_gradient_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            for face in [theme.idea, theme.idea_top, theme.idea_bottom] {
                let ratio = contrast(theme.idea_text, face);
                assert!(ratio >= 4.5, "{appearance:?}: idea text contrast {ratio:.2} is below 4.5");
            }
        }
    }

    #[test]
    fn idea_text_is_readable_under_the_gloss_band_in_both_themes() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            let alpha = plop_app::bubble_shape::max_gloss_alpha(theme.dark);
            let white: Hsla = rgb(0xffffff).into();
            for stop in [theme.idea_top, theme.idea_bottom, theme.idea] {
                let ratio = contrast(theme.idea_text, composite(white, alpha, stop));
                assert!(ratio >= 4.5, "{appearance:?}: idea text contrast {ratio:.2} under the gloss is below 4.5");
            }
        }
    }

    #[test]
    fn the_idea_color_is_a_violet_apart_from_the_blue_selection_and_the_yellow_comment() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            // Hue in turns: blue is about 0.65 to 0.70, violet about 0.75 to 0.80.
            for face in [theme.idea, theme.idea_top, theme.idea_bottom] {
                assert!((0.72..=0.83).contains(&face.h), "{appearance:?}: hue {:.3} is not violet", face.h);
            }
            assert!((theme.idea.h - theme.selection.h).abs() > 0.03, "{appearance:?}: too close to the selection blue");
            assert!((theme.idea.h - theme.comment.h).abs() > 0.3, "{appearance:?}: too close to the comment yellow");
        }
    }

    #[test]
    fn status_message_is_readable_on_the_glow_in_both_themes() {
        // The glow is the theme background, so the message sits on it.
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            let ratio = contrast(theme.muted, theme.background);
            assert!(ratio >= 4.5, "{appearance:?}: status text contrast {ratio:.2} is below 4.5");
        }
    }
}
