//! Runs the app's self check, which opens real windows, so it only runs when
//! asked: cargo test -p plop-app --test selfcheck -- --ignored
//! It fails if the app crashes or exits non-zero. It covers closing the
//! document with its bubble windows open.

#[test]
#[ignore = "opens real windows"]
fn closing_the_document_does_not_crash() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_plop-app"))
        .env("PLOP_SELFCHECK", "1")
        .status()
        .expect("the app starts");
    assert!(status.success(), "self check ended with {status}");
}
