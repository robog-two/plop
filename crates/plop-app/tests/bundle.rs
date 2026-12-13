//! The bundle's Info.plist gets its names from strings/en.toml.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_plist_template_has_placeholders_and_no_hardcoded_names() {
    let template = fs::read_to_string(root().join("crates/plop-app/macos/Info.plist")).unwrap();
    assert!(template.contains("@APP_NAME@") && template.contains("@DOCUMENT_TYPE_NAME@"));
    // The only literal name left is the icon file, which is a file name.
    assert_eq!(template.matches("<string>Plop</string>").count(), 1);
    assert!(!template.contains("Plop Document"));
    assert!(template.contains("<key>CFBundleIconFile</key>\n\t<string>Plop</string>"));
}

// The id the app is released under. The document type keeps its own id, which
// existing packages and Finder records use.
#[test]
fn the_plist_has_the_release_id_and_the_crate_version() {
    let template = fs::read_to_string(root().join("crates/plop-app/macos/Info.plist")).unwrap();
    assert!(template.contains("<key>CFBundleIdentifier</key>\n\t<string>net.robog.plop</string>"));
    let version = env!("CARGO_PKG_VERSION");
    assert!(template.contains(&format!("<key>CFBundleShortVersionString</key>\n\t<string>{version}</string>")));
    assert!(template.contains("<key>UTTypeIdentifier</key>\n\t\t\t<string>app.plop.package</string>"));
}

#[test]
fn both_icons_are_named_in_the_plist_and_exist() {
    let template = fs::read_to_string(root().join("crates/plop-app/macos/Info.plist")).unwrap();
    assert!(template.contains("<key>CFBundleTypeIconFile</key>\n\t\t\t<string>PlopDocument</string>"));
    assert!(template.contains("<key>UTTypeIconFile</key>\n\t\t\t<string>PlopDocument</string>"));
    for icon in ["Plop.icns", "PlopDocument.icns"] {
        let path = root().join("crates/plop-app/assets/icon").join(icon);
        assert!(fs::metadata(&path).unwrap().len() > 0, "{icon} is missing");
    }
}

#[test]
fn the_build_script_fills_the_plist_from_the_strings_file() {
    let out = std::env::temp_dir().join(format!("plop-info-{}.plist", std::process::id()));
    let status = Command::new("sh")
        .arg(root().join("scripts/build-bundle.sh"))
        .arg("--plist")
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success());
    let plist = fs::read_to_string(&out).unwrap();
    fs::remove_file(&out).ok();
    let strings = plop_app::strings::flatten(&fs::read_to_string(root().join("crates/plop-app/strings/en.toml")).unwrap());
    assert!(plist.contains(&format!("<string>{}</string>", strings["app.name"])));
    assert!(plist.contains(&format!("<string>{}</string>", strings["document.type_name"])));
    assert!(!plist.contains('@'));
}
