//! scripts/make-notices.sh covers what the app ships, and refuses what it must.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_notices_name_the_crates_and_the_model() {
    let out = std::env::temp_dir().join(format!("plop-notices-{}.txt", std::process::id()));
    let status = Command::new("sh").arg(root().join("scripts/make-notices.sh")).arg(&out).status().unwrap();
    assert!(status.success());
    let notices = fs::read_to_string(&out).unwrap();
    fs::remove_file(&out).ok();
    for expected in [
        "\ngpui 0.3.0\n",
        "\nrusqlite ",
        "IBM Granite Embedding Small English r2",
        "onig_sys: oniguruma/COPYING",
        "Apache License",
    ] {
        assert!(notices.contains(expected), "missing {expected}");
    }
    // The ONNX Runtime backend is gone, and so are its notices.
    assert!(!notices.contains("ONNX Runtime"));
    // Only used while building. (tempfile is shipped: native-tls uses it on macOS.)
    assert!(!notices.contains("\nproc-macro2 "));
}

#[test]
fn a_license_that_forbids_shipping_stops_the_notices() {
    let check = "import runpy, sys\n\
        allowed = runpy.run_path(sys.argv[1])['allowed']\n\
        assert allowed('MIT OR Apache-2.0') and allowed('MIT/Apache-2.0')\n\
        assert allowed('(MIT OR Apache-2.0) AND Unicode-3.0')\n\
        assert allowed('GPL-3.0 OR MIT') and allowed('Apache-2.0 WITH LLVM-exception')\n\
        assert not allowed('GPL-3.0-only') and not allowed('MIT AND LGPL-2.1')\n";
    let status = Command::new("python3")
        .args(["-I", "-c", check])
        .arg(root().join("scripts/make-notices.py"))
        .status()
        .unwrap();
    assert!(status.success());
}
