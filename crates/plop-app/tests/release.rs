//! What can be checked about scripts/release.sh without signing anything.

use std::path::PathBuf;
use std::process::Command;

fn script(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts").join(name)
}

#[test]
fn the_release_scripts_parse() {
    for name in ["release.sh", "build-bundle.sh", "make-notices.sh", "cargo-env.sh"] {
        let status = Command::new("sh").arg("-n").arg(script(name)).status().unwrap();
        assert!(status.success(), "{name}");
    }
}

#[test]
fn a_mistyped_option_stops_the_release_before_it_starts() {
    let output = Command::new("sh").arg(script("release.sh")).arg("--skip-notarise").output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--skip-notarize"));
}
