//! The "new version" notice. At launch the app asks GitHub once for the latest
//! release of Plop. This module holds the decisions, which need no network:
//! reading the answer, comparing versions, accepting the link, and
//! remembering which version the person has already been told about. `fetch`
//! is the only part that touches the network, and it is not used by tests.

use std::cmp::Ordering;
use std::fs;
use std::path::Path;
use std::time::Duration;

/// The one request made at launch.
pub const LATEST_URL: &str = "https://api.github.com/repos/robog-two/plop/releases/latest";
/// Release pages must live under this address to be opened.
pub const RELEASE_PREFIX: &str = "https://github.com/robog-two/plop/";
const DISMISSED_FILE: &str = "dismissed-update.txt";
const TIMEOUT: Duration = Duration::from_secs(5);
/// The answer is a few kilobytes. Anything much larger is not a release.
const MAX_BODY: u64 = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u64, pub u64, pub u64);

impl Version {
    /// Reads "0.3.7" or "v0.3.7". A prerelease ("1.0.0-beta.1") or anything
    /// that is not three numbers gives None. Build metadata ("+abc") is ignored.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let text = text.split('+').next()?;
        let mut parts = text.split('.');
        let mut next = || {
            let part = parts.next()?;
            (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())).then(|| part.parse::<u64>().ok()).flatten()
        };
        let version = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// True when `latest` is a later release than `current`. Either one that
/// cannot be read counts as not newer.
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (Version::parse(latest), Version::parse(current)) {
        (Some(a), Some(b)) => a.cmp(&b) == Ordering::Greater,
        _ => false,
    }
}

/// A release worth telling the person about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub url: String,
}

/// Only pages of this project on GitHub, as plain text a browser can open.
pub fn safe_release_url(url: &str) -> bool {
    url.starts_with(RELEASE_PREFIX)
        && url.len() > RELEASE_PREFIX.len()
        && url.len() < 500
        && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        && !url.contains("..")
        && !url.contains('@')
}

/// Reads GitHub's answer for the latest release. Drafts, prereleases, odd
/// tags and links elsewhere give None.
pub fn parse_release(body: &str) -> Option<Release> {
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    if json.get("draft").and_then(|v| v.as_bool()) == Some(true)
        || json.get("prerelease").and_then(|v| v.as_bool()) == Some(true)
    {
        return None;
    }
    let version = Version::parse(json.get("tag_name")?.as_str()?)?;
    let url = json.get("html_url")?.as_str()?;
    safe_release_url(url).then(|| Release { version, url: url.to_string() })
}

/// The notice to show, if any: the release is newer than the running app and
/// the person has not already dismissed it (or a later one).
pub fn decide(body: &str, current: &str, dismissed: Option<&str>) -> Option<Release> {
    let release = parse_release(body)?;
    if !is_newer(&release.version.to_string(), current) {
        return None;
    }
    match dismissed.and_then(Version::parse) {
        Some(seen) if release.version <= seen => None,
        _ => Some(release),
    }
}

pub fn read_dismissed(support: &Path) -> Option<String> {
    let text = fs::read_to_string(support.join(DISMISSED_FILE)).ok()?;
    let line = text.lines().next()?.trim();
    Version::parse(line).map(|v| v.to_string())
}

pub fn write_dismissed(support: &Path, version: Version) -> std::io::Result<()> {
    fs::create_dir_all(support)?;
    let temp = support.join(format!("{DISMISSED_FILE}.new"));
    fs::write(&temp, version.to_string())?;
    fs::rename(temp, support.join(DISMISSED_FILE))
}

/// Asks GitHub for the latest release and returns the answer's text. The TLS
/// provider and root certificates are named outright: ureq's defaults are
/// rustls and bundled roots, neither of which this build includes, so leaving
/// them out would fail every https request (Security.framework on macOS).
pub fn fetch_result(app_version: &str) -> Result<String, ureq::Error> {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .user_agent(format!("Plop/{app_version}"))
        .tls_config(tls)
        .build()
        .into();
    let mut response = agent
        .get(LATEST_URL)
        .header("Accept", "application/vnd.github+json")
        .call()?;
    response.body_mut().with_config().limit(MAX_BODY).read_to_string()
}

/// Like `fetch_result`, but any failure, such as no network, a rate limit or a
/// slow answer, gives None.
pub fn fetch(app_version: &str) -> Option<String> {
    fetch_result(app_version).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = r#"{"tag_name":"v0.4.0","draft":false,"prerelease":false,
        "html_url":"https://github.com/robog-two/plop/releases/tag/v0.4.0","name":"x"}"#;

    /// GitHub's real answer for the latest release (v0.4.2 when saved), minus the
    /// author and uploader account details.
    const REAL: &str = include_str!("../testdata/github-latest-release.json");

    #[test]
    fn reads_githubs_real_answer() {
        let release = parse_release(REAL).expect("the real answer parses");
        assert_eq!(release.version, Version(0, 4, 2));
        assert_eq!(release.url, "https://github.com/robog-two/plop/releases/tag/v0.4.2");
        assert!(REAL.len() < MAX_BODY as usize);
        // Behind the release: the notice shows, unless it was dismissed.
        assert_eq!(decide(REAL, "0.4.1", None), Some(release));
        assert_eq!(decide(REAL, "0.4.1", Some("0.4.2")), None);
        // Up to date, or ahead of the latest release: nothing.
        assert_eq!(decide(REAL, "0.4.2", None), None);
        assert_eq!(decide(REAL, "0.4.3", None), None);
    }

    /// The one live check. It asks GitHub for real, so it only runs on request:
    /// `cargo test -p plop-app --lib update -- --ignored`. With no network it
    /// says so and passes, but a TLS or parsing failure fails it.
    #[test]
    #[ignore = "asks api.github.com"]
    fn live_latest_release_reads() {
        match fetch_result("0.0.0-test") {
            Ok(body) => {
                let release = parse_release(&body).expect("GitHub's answer parses");
                assert!(decide(&body, "0.0.1", None).is_some());
                assert!(release.url.starts_with(RELEASE_PREFIX));
            }
            Err(ureq::Error::HostNotFound | ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) | ureq::Error::Io(_)) => {
                eprintln!("no network, live check skipped");
            }
            Err(ureq::Error::StatusCode(403 | 429)) => eprintln!("rate limited, live check skipped"),
            Err(other) => panic!("the request failed: {other}"),
        }
    }

    #[test]
    fn parses_versions() {
        assert_eq!(Version::parse("0.3.7"), Some(Version(0, 3, 7)));
        assert_eq!(Version::parse("v0.3.7"), Some(Version(0, 3, 7)));
        assert_eq!(Version::parse(" V10.20.30+abc "), Some(Version(10, 20, 30)));
        for bad in ["", "v", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.3-beta.1", "1..3", "-1.2.3", "v v1.2.3", "99999999999999999999.0.0"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn compares_numbers_not_text() {
        assert!(is_newer("v0.3.8", "0.3.7"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.3.7", "0.3.7"));
        assert!(!is_newer("0.3.6", "0.3.7"));
        assert!(!is_newer("junk", "0.3.7"));
        assert!(!is_newer("0.4.0", "junk"));
        assert!(!is_newer("0.4.0-rc.1", "0.3.7"));
    }

    #[test]
    fn accepts_a_normal_release() {
        let release = parse_release(BODY).unwrap();
        assert_eq!(release.version, Version(0, 4, 0));
        assert_eq!(release.url, "https://github.com/robog-two/plop/releases/tag/v0.4.0");
    }

    #[test]
    fn ignores_drafts_prereleases_and_odd_data() {
        let with = |extra: &str| BODY.replace("\"draft\":false", extra);
        assert_eq!(parse_release(&with("\"draft\":true")), None);
        assert_eq!(parse_release(&BODY.replace("\"prerelease\":false", "\"prerelease\":true")), None);
        assert_eq!(parse_release(&BODY.replace("v0.4.0\",", "nightly\",")), None);
        assert_eq!(parse_release(""), None);
        assert_eq!(parse_release("<html>rate limited</html>"), None);
        assert_eq!(parse_release("[]"), None);
        assert_eq!(parse_release(r#"{"message":"API rate limit exceeded"}"#), None);
        assert_eq!(parse_release(r#"{"tag_name":5,"html_url":7}"#), None);
        assert_eq!(parse_release(r#"{"tag_name":"v1.0.0"}"#), None);
    }

    #[test]
    fn only_accepts_links_into_this_project() {
        for good in ["https://github.com/robog-two/plop/releases/tag/v0.4.0", "https://github.com/robog-two/plop/releases"] {
            assert!(safe_release_url(good), "{good}");
        }
        for bad in [
            "",
            "https://github.com/robog-two/plop/",
            "http://github.com/robog-two/plop/releases",
            "https://github.com/robog-two/plop-evil/releases",
            "https://github.com/other/plop/releases",
            "https://evil.example/https://github.com/robog-two/plop/",
            "https://github.com/robog-two/plop/../../evil/x",
            "https://github.com/robog-two/plop/a b",
            "https://github.com/robog-two/plop/a\nb",
            "https://github.com/robog-two/plop/a\\b",
            "file:///etc/passwd",
        ] {
            assert!(!safe_release_url(bad), "{bad:?}");
        }
        let elsewhere = BODY.replace("https://github.com/robog-two/plop/", "https://example.com/");
        assert_eq!(parse_release(&elsewhere), None);
    }

    #[test]
    fn shows_only_newer_releases() {
        assert!(decide(BODY, "0.3.7", None).is_some());
        assert!(decide(BODY, "0.4.0", None).is_none());
        assert!(decide(BODY, "0.5.0", None).is_none());
    }

    #[test]
    fn shows_each_version_once() {
        assert!(decide(BODY, "0.3.7", Some("0.3.9")).is_some());
        assert!(decide(BODY, "0.3.7", Some("0.4.0")).is_none());
        assert!(decide(BODY, "0.3.7", Some("0.4.1")).is_none());
        assert!(decide(BODY, "0.3.7", Some("garbage")).is_some());
    }

    #[test]
    fn remembers_the_dismissed_version() {
        let dir = tempfile::tempdir().unwrap();
        let support = dir.path().join("support");
        assert_eq!(read_dismissed(&support), None);
        write_dismissed(&support, Version(0, 4, 0)).unwrap();
        assert_eq!(read_dismissed(&support).as_deref(), Some("0.4.0"));
        fs::write(support.join(DISMISSED_FILE), "not a version").unwrap();
        assert_eq!(read_dismissed(&support), None);
    }
}
