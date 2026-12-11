//! The graph surface self-test, run as an integration test (macOS only).
//!
//! It starts the app with `--selftest`, which opens a window, so it needs a GUI
//! session: a logged-in desktop with the window able to show. It cannot run headless,
//! over SSH or in CI, and is ignored by default. On a developer machine:
//!
//! ```sh
//! cargo test -p relatitor --test graph_selftest -- --ignored --test-threads=1
//! ```
//!
//! The same run by hand is `cargo run -p relatitor -- --selftest`. Exit codes are in
//! `src/graph/selftest.rs`.

#![cfg(target_os = "macos")]

use std::process::Command;

fn run(args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_relatitor"))
        .args(args)
        .output()
        .expect("the app starts");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    print!("{stdout}");
    (output.status.code().unwrap_or(-1), stdout)
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn the_self_test_passes() {
    let (code, stdout) = run(&["--selftest"]);
    assert_eq!(code, 0, "exit code");
    assert!(stdout.lines().any(|l| l == "SELFTEST PASS"), "{stdout}");
    for stage in [
        "SELFTEST ready ",
        "SELFTEST rendered ",
        "SELFTEST ack addNodeAndRel ok",
        "SELFTEST rx nodesMoved ",
        "SELFTEST resize panel ok",
        "SELFTEST resize window ok",
        "SELFTEST ack theme dark ok",
        "SELFTEST ack theme light ok",
        "SELFTEST hidden ok",
        "SELFTEST shown ok",
        "SELFTEST offline ok",
    ] {
        assert!(stdout.contains(stage), "missing {stage:?} in\n{stdout}");
    }
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn a_dropped_acknowledgement_times_out() {
    let (code, stdout) = run(&[
        "--selftest",
        "--selftest-sabotage",
        "--selftest-timeout",
        "8",
    ]);
    assert_eq!(code, 2, "exit code");
    assert!(stdout.contains("SELFTEST FAIL timeout"), "{stdout}");
}
