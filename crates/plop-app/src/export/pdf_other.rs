//! PDF export needs Core Text and Core Graphics, so other platforms only get
//! the paper sizes, and `pdf` makes nothing. It exists so the app builds
//! elsewhere, for previews of its windows.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    Letter,
    A4,
}

impl Paper {
    /// Width and height in points.
    pub fn size(self) -> (f64, f64) {
        match self {
            Paper::Letter => (612.0, 792.0),
            Paper::A4 => (595.28, 841.89),
        }
    }

    /// The usual paper in a country, by its two letter code.
    pub fn for_region(region: Option<&str>) -> Paper {
        match region {
            Some("US" | "CA" | "MX" | "BZ" | "CL" | "CO" | "CR" | "GT" | "NI" | "PA" | "PH" | "PR" | "SV" | "VE") => {
                Paper::Letter
            }
            _ => Paper::A4,
        }
    }

    pub fn current() -> Paper {
        Paper::A4
    }
}

pub fn pdf(_raw: &str, _paper: Paper) -> Option<Vec<u8>> {
    None
}
