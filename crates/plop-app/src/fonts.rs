//! The default font, defined once per platform. Menus stay in the system font.

/// The family used for the document and for everything the app draws itself.
#[cfg(target_os = "macos")]
pub const DEFAULT_FAMILY: &str = "Avenir";
/// Other platforms use their system font until they get a choice of their own.
#[cfg(not(target_os = "macos"))]
pub const DEFAULT_FAMILY: &str = ".SystemUIFont";

/// The font that characters missing from the default family fall back to.
pub const FALLBACK_FAMILY: &str = ".SystemUIFont";

/// The height of a line of text, as a multiple of its size.
pub const LINE_HEIGHT: f32 = 1.45;

/// How much larger than body text a line with this heading level is, in the
/// editor and in exports. Headings are bold as well.
pub fn heading_scale(level: u8) -> f32 {
    match level {
        1 => 1.7,
        2 => 1.35,
        3 => 1.15,
        _ => 1.0,
    }
}

/// The faces of the default family that text drawn without GPUI uses, by
/// PostScript name. Avenir names its weights Book, Medium and Heavy, so
/// "bold" is Heavy, and "semibold" is Medium.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Weight {
    Regular,
    Semibold,
    Bold,
}

/// The default font as GPUI wants it, with the system font behind it for
/// characters the default family lacks.
pub fn default_font() -> gpui::Font {
    gpui::Font {
        fallbacks: Some(gpui::FontFallbacks::from_fonts(vec![FALLBACK_FAMILY.to_string()])),
        ..gpui::font(DEFAULT_FAMILY)
    }
}

#[cfg(target_os = "macos")]
pub fn face_name(weight: Weight, italic: bool) -> &'static str {
    match (weight, italic) {
        (Weight::Regular, false) => "Avenir-Book",
        (Weight::Regular, true) => "Avenir-BookOblique",
        (Weight::Semibold, false) => "Avenir-Medium",
        (Weight::Semibold, true) => "Avenir-MediumOblique",
        (Weight::Bold, false) => "Avenir-Heavy",
        (Weight::Bold, true) => "Avenir-HeavyOblique",
    }
}

#[cfg(not(target_os = "macos"))]
pub fn face_name(_weight: Weight, _italic: bool) -> &'static str {
    ".AppleSystemUIFont"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_weight_and_slant_has_its_own_face() {
        let mut names = Vec::new();
        for w in [Weight::Regular, Weight::Semibold, Weight::Bold] {
            for italic in [false, true] {
                names.push(face_name(w, italic));
            }
        }
        let mut unique = names.clone();
        unique.sort();
        unique.dedup();
        #[cfg(target_os = "macos")]
        assert_eq!(unique.len(), names.len());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_default_family_is_avenir_and_not_avenir_next() {
        assert_eq!(DEFAULT_FAMILY, "Avenir");
        assert!(face_name(Weight::Regular, false).starts_with("Avenir-"));
    }
}
