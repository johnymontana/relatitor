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
//!
//! Among its stages: 500 nodes and 1,000 relationships drawn, a selection made in Rust
//! and read back from the page, a click on a node coming back as a selection event,
//! a page reload that restores the same graph and selection, and deliberate page
//! errors that surface in Rust while the app carries on, and the keyboard scoping of
//! ADR-0010 checked with key events posted to the app's own event queue (the window
//! must be the key window; the run activates the app to make it so).
//!
//! With the screen locked the app stops at once with exit 12 and opens no window
//! (issue #122); these tests then skip with a message instead of failing.

#![cfg(target_os = "macos")]

use std::process::Command;

use relatitor_core::graph::bridge::BRIDGE_VERSION;

/// The app's exit code when the screen is locked or the session is not on the
/// console (`exit::LOCKED` in `src/graph/selftest.rs`).
const LOCKED: i32 = 12;

fn run(args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_relatitor"))
        .args(args)
        .output()
        .expect("the app starts");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    print!("{stdout}");
    (output.status.code().unwrap_or(-1), stdout)
}

/// Whether the run could not draw a window, which is a skip, not a failure.
fn skipped(code: i32) -> bool {
    if code == LOCKED {
        eprintln!(
            "skipped: the screen is locked or the session is not on the console, so no window can be drawn (exit {LOCKED})"
        );
    }
    code == LOCKED
}

/// Checks one passing run's output.
fn assert_passed(code: i32, stdout: &str) {
    assert_eq!(code, 0, "exit code\n{stdout}");
    assert!(stdout.lines().any(|l| l == "SELFTEST PASS"), "{stdout}");
    let ready = format!("SELFTEST ready version={BRIDGE_VERSION} ");
    assert!(stdout.contains(&ready), "missing {ready:?} in\n{stdout}");
    for stage in [
        "SELFTEST preflight session=",
        "SELFTEST preflight key window ok (start) ",
        "SELFTEST rendered nodes=500 rels=1000 ",
        "SELFTEST ack setSelection ok",
        "SELFTEST rx nodeClick ",
        "SELFTEST rx selectionChanged source=Click ",
        "SELFTEST ack add ok",
        "SELFTEST rx nodesMoved ",
        "SELFTEST moved node=",
        "SELFTEST resize panel ok",
        "SELFTEST resize window ok",
        "SELFTEST ack theme dark ok",
        "SELFTEST ack theme light ok",
        "SELFTEST hidden ok",
        "SELFTEST shown ok ",
        "SELFTEST reload ok loads=2 nodes=501 rels=1001 ",
        "SELFTEST error in command surfaced",
        "SELFTEST error outside command surfaced",
        "SELFTEST offline ok",
        "SELFTEST preflight stage=Keys (front app: ",
        "this app's key window: ",
        "SELFTEST keys page has the keyboard ",
        "SELFTEST keys page backspace pageSaw=true unhandledKey=true gpuiGotItBack=true gpuiActions=0",
        "SELFTEST keys page cmd-j gpuiActions=1 ",
        "SELFTEST keys finding preventDefault plain: ",
        "SELFTEST keys page edit ok select-all copy cut paste undo redo clipboard=private",
        "SELFTEST keys field cmd-j gpuiActions=1 ",
        "SELFTEST keys gpui edit ok select-all copy cut paste undo redo clipboard=private",
        "SELFTEST keys finding right click: ",
        "SELFTEST keys gpui element backspace gpuiActions=1 cmd-j gpuiActions=1 ",
        "SELFTEST keys ok",
    ] {
        assert!(stdout.contains(stage), "missing {stage:?} in\n{stdout}");
    }
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn the_self_test_passes() {
    let (code, stdout) = run(&["--selftest"]);
    if skipped(code) {
        return;
    }
    assert_passed(code, &stdout);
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
    if skipped(code) {
        return;
    }
    assert_eq!(code, 2, "exit code");
    assert!(stdout.contains("SELFTEST FAIL timeout"), "{stdout}");
}

/// Issue #122: ten runs in a row, each must pass. Run it with another app in front
/// to check that the self-test takes the key window itself.
#[test]
#[ignore = "opens a window ten times: needs a macOS GUI session"]
fn selftest_ten_runs() {
    for run_number in 1..=10 {
        let (code, stdout) = run(&["--selftest"]);
        if skipped(code) {
            return;
        }
        assert_eq!(code, 0, "run {run_number} of 10 failed\n{stdout}");
        assert_passed(code, &stdout);
    }
}
