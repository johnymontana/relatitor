//! The settings folder override (issue #126), run against the app binary (macOS
//! only).
//!
//! Each test starts the app's graph surface self-test with `--settings-dir`, the
//! `RELATITOR_SETTINGS_DIR` variable, or both, and checks that the folder named is
//! created and printed, and that the platform config folder's listing and file
//! checksums are the same afterwards. The variable is set on the child process
//! only. The self-test opens a window, so these tests need a GUI session and are
//! ignored by default. On a developer machine:
//!
//! ```sh
//! cargo test -p relatitor --test settings_dir -- --ignored --test-threads=1
//! ```
//!
//! The self-test saves nothing, so that the layout is written to the chosen folder
//! is shown by the headless test in `src/settings_dir.rs` and the core's tests.

#![cfg(target_os = "macos")]

use std::fs;
use std::hash::{DefaultHasher, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use relatitor_core::settings::{SETTINGS_DIR_ENV, default_root};

/// A new, empty folder for one test, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!(
            "relatitor-settings-dir-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        // The temporary folder may sit behind a link (/var is /private/var).
        Self(path.canonicalize().unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(&path, files);
        } else {
            files.push(path);
        }
    }
}

/// The real settings folder's listing, sizes and checksums. Only reads.
fn snapshot() -> Option<Vec<(PathBuf, u64, u64)>> {
    let root = default_root()?;
    if !root.exists() {
        return None;
    }
    let mut files = Vec::new();
    walk(&root, &mut files);
    let mut listing: Vec<_> = files
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap_or_default();
            let mut hasher = DefaultHasher::new();
            hasher.write(&bytes);
            let relative = path.strip_prefix(&root).unwrap().to_path_buf();
            (relative, bytes.len() as u64, hasher.finish())
        })
        .collect();
    listing.sort();
    Some(listing)
}

/// Runs the self-test with `args` added, the variable set to `env` if given, from
/// `cwd`. Returns the exit code and standard error.
fn run_selftest(args: &[&str], env: Option<&Path>, cwd: &Path) -> (i32, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_relatitor"));
    command.arg("--selftest").args(args).current_dir(cwd);
    match env {
        Some(dir) => command.env(SETTINGS_DIR_ENV, dir),
        None => command.env_remove(SETTINGS_DIR_ENV),
    };
    let output = command.output().expect("the app starts");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(stdout.lines().any(|l| l == "SELFTEST PASS"), "{stdout}");
    (output.status.code().unwrap_or(-1), stderr)
}

fn start_line(dir: &Path, source: &str) -> String {
    format!(
        "relatitor: settings folder {} (from {source})",
        dir.display()
    )
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn the_flag_names_a_new_folder() {
    let tmp = TempDir::new("flag");
    let dir = tmp.0.join("nested").join("new");
    let before = snapshot();
    let (code, stderr) = run_selftest(&["--settings-dir", dir.to_str().unwrap()], None, &tmp.0);
    assert_eq!(code, 0, "{stderr}");
    assert!(dir.is_dir(), "the folder is created");
    assert!(
        stderr.contains(&start_line(&dir, "--settings-dir")),
        "{stderr}"
    );
    assert_eq!(snapshot(), before, "the real settings folder is unchanged");
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn the_variable_names_a_new_folder() {
    let tmp = TempDir::new("env");
    let dir = tmp.0.join("from-env");
    let before = snapshot();
    let (code, stderr) = run_selftest(&[], Some(&dir), &tmp.0);
    assert_eq!(code, 0, "{stderr}");
    assert!(dir.is_dir());
    assert!(
        stderr.contains(&start_line(&dir, SETTINGS_DIR_ENV)),
        "{stderr}"
    );
    assert_eq!(snapshot(), before);
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn the_flag_wins_over_the_variable() {
    let tmp = TempDir::new("both");
    let flag = tmp.0.join("from-flag");
    let env = tmp.0.join("from-env");
    let before = snapshot();
    let (code, stderr) = run_selftest(
        &["--settings-dir", flag.to_str().unwrap()],
        Some(&env),
        &tmp.0,
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(flag.is_dir());
    assert!(!env.exists(), "the variable's folder is not used");
    assert!(
        stderr.contains(&start_line(&flag, "--settings-dir")),
        "{stderr}"
    );
    assert_eq!(snapshot(), before);
}

#[test]
#[ignore = "opens a window: needs a macOS GUI session"]
fn a_relative_folder_is_taken_from_the_current_folder() {
    let tmp = TempDir::new("relative");
    let before = snapshot();
    let (code, stderr) = run_selftest(&["--settings-dir", "rel/settings"], None, &tmp.0);
    assert_eq!(code, 0, "{stderr}");
    let dir = tmp.0.join("rel").join("settings");
    assert!(dir.is_dir());
    assert!(
        stderr.contains(&start_line(&dir, "--settings-dir")),
        "{stderr}"
    );
    assert_eq!(snapshot(), before);
}
