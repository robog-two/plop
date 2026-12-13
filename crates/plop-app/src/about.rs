//! What the About screen says, and which parts of it are links. The words
//! come from strings/en.toml.

use crate::strings::{t, tf};

/// A clickable part of the credits, counted in UTF-16 units as AppKit does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub start: usize,
    pub len: usize,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credits {
    /// Three lines: author and licence, web address, email address.
    pub text: String,
    pub links: Vec<Link>,
}

/// The link over the first place `shown` appears in `text`.
fn link_to(text: &str, shown: &str, url: String) -> Option<Link> {
    let at = text.find(shown)?;
    let units = |s: &str| s.encode_utf16().count();
    Some(Link { start: units(&text[..at]), len: units(shown), url })
}

pub fn credits() -> Credits {
    let website = t("about.website");
    let email = t("about.email");
    let contact = tf("about.contact", &[("email", &email)]);
    let text = [t("about.author"), website.clone(), contact].join("\n");
    let links = [link_to(&text, &website, website.clone()), link_to(&text, &email, format!("mailto:{email}"))]
        .into_iter()
        .flatten()
        .collect();
    Credits { text, links }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_credits_are_the_three_lines_asked_for() {
        assert_eq!(
            credits().text,
            "By Sam Knight, Public Domain (CC0 1.0 Universal).\nhttps://robog.net/\nContact: sam@robog.net"
        );
    }

    #[test]
    fn the_web_and_email_addresses_are_links() {
        let c = credits();
        let shown: Vec<_> = c
            .links
            .iter()
            .map(|l| (c.text.chars().skip(l.start).take(l.len).collect::<String>(), l.url.as_str()))
            .collect();
        assert_eq!(
            shown,
            vec![
                ("https://robog.net/".to_string(), "https://robog.net/"),
                ("sam@robog.net".to_string(), "mailto:sam@robog.net"),
            ]
        );
    }

    #[test]
    fn link_places_are_counted_in_utf16_units() {
        let link = link_to("\u{1D11E}é x", "x", String::new()).unwrap();
        assert_eq!((link.start, link.len), (4, 1));
    }
}
