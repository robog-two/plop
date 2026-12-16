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
    /// The deeper color at the rim of each glass face, and the pale light
    /// gathered along its bottom.
    pub comment_edge: Hsla,
    pub comment_glow: Hsla,
    pub idea_edge: Hsla,
    pub idea_glow: Hsla,
    /// The squiggle under any problem that is not a misspelling: the blue of
    /// the related-text bubbles (their rim in light, their glow in dark).
    pub grammar: Hsla,
}

/// A bubble palette color, which is kept as three numbers, as a color.
fn bubble_blue(c: &[f32; 3]) -> Hsla {
    Rgba { r: c[0], g: c[1], b: c[2], a: 1.0 }.into()
}

impl Theme {
    /// The squiggle color for a problem: the brand purple of the logo for a
    /// misspelling, the bubble blue for anything else.
    pub fn squiggle(&self, spelling: bool) -> Hsla {
        if spelling { self.bar } else { self.grammar }
    }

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
                comment_top: h(rgb(0x5a4810)),
                comment_bottom: h(rgb(0x4a3b0c)),
                idea: h(rgb(0x4c2a7a)),
                idea_text: h(rgb(0xf3e8ff)),
                idea_top: h(rgb(0x56318a)),
                idea_bottom: h(rgb(0x3f2266)),
                comment_edge: h(rgb(0xa88a14)),
                comment_glow: h(rgb(0xd9b43a)),
                idea_edge: h(rgb(0x8a56d6)),
                idea_glow: h(rgb(0xb48cf0)),
                grammar: bubble_blue(&plop_app::droplet::DARK.glow),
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
                comment_edge: h(rgb(0xe0a800)),
                comment_glow: h(rgb(0xfff3a0)),
                idea_edge: h(rgb(0xa86be0)),
                idea_glow: h(rgb(0xf0dcff)),
                grammar: bubble_blue(&plop_app::droplet::LIGHT.edge),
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
    fn squiggles_are_visible_on_the_page_and_tell_spelling_from_grammar() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let theme = Theme::for_appearance(appearance);
            for spelling in [true, false] {
                let ratio = contrast(theme.squiggle(spelling), theme.background);
                assert!(ratio >= 2.0, "{appearance:?} spelling={spelling}: squiggle contrast {ratio:.2} is below 2.0");
            }
            assert_eq!(theme.squiggle(true), theme.bar);
            assert_ne!(theme.squiggle(true), theme.squiggle(false));
            // Blue (0.55 to 0.62 in turns) apart from the brand purple.
            assert!((0.5..=0.65).contains(&theme.grammar.h), "{appearance:?}: hue {:.3} is not blue", theme.grammar.h);
        }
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

    /// The text over the see-through face, with the glow at the bottom and the
    /// gloss at the top, over a backdrop that is black, white or grey: the
    /// page or whatever else lies behind the bubble.
    fn assert_readable_through_glass(text: Hsla, top: Hsla, bottom: Hsla, glow: Hsla, dark: bool, name: &str) {
        let (a_top, a_bottom) = plop_app::bubble_shape::face_alphas(dark);
        let gloss = plop_app::bubble_shape::max_gloss_alpha(dark);
        let white: Hsla = rgb(0xffffff).into();
        for backdrop in [0x000000, 0xffffff, 0x808080] {
            let back: Hsla = rgb(backdrop).into();
            let at_top = composite(top, a_top, back);
            let at_bottom = composite(bottom, a_bottom, back);
            let lit = composite(glow, plop_app::bubble_shape::glow_alpha(dark), at_bottom);
            for (what, seen) in [
                ("top", at_top),
                ("bottom", at_bottom),
                ("glow", lit),
                ("gloss", composite(white, gloss, at_top)),
                ("gloss on the bottom", composite(white, gloss, at_bottom)),
            ] {
                let ratio = contrast(text, seen);
                assert!(ratio >= 4.5, "{name} {what} over {backdrop:#08x}: contrast {ratio:.2} is below 4.5");
            }
        }
    }

    #[test]
    fn the_gloss_band_and_the_glow_never_meet() {
        assert!(plop_app::bubble_shape::GLOSS_REACH + plop_app::bubble_shape::GLOW_REACH <= 1.0);
    }

    #[test]
    fn comment_text_is_readable_through_the_glass_over_any_backdrop() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::for_appearance(appearance);
            assert_readable_through_glass(t.comment_text, t.comment_top, t.comment_bottom, t.comment_glow, t.dark, &format!("{appearance:?} comment"));
        }
    }

    #[test]
    fn idea_text_is_readable_through_the_glass_over_any_backdrop() {
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::for_appearance(appearance);
            assert_readable_through_glass(t.idea_text, t.idea_top, t.idea_bottom, t.idea_glow, t.dark, &format!("{appearance:?} idea"));
        }
    }

    #[test]
    fn the_glass_face_is_see_through_but_the_rim_is_deeper_than_the_face() {
        for dark in [false, true] {
            let (top, bottom) = plop_app::bubble_shape::face_alphas(dark);
            assert!(top < 1.0 && bottom < 1.0 && top > 0.5);
        }
        for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::for_appearance(appearance);
            for (edge, face) in [(t.comment_edge, t.comment), (t.idea_edge, t.idea)] {
                assert!((luminance(edge) - luminance(face)).abs() > 0.05 || edge.s > face.s, "{appearance:?}: the rim is not set apart from the face");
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
