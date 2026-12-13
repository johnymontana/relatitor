//! The commit a build is made from (issue #461), read with the `git` command.
//!
//! Shared by the build script (`build.rs`), which passes the result to the app as
//! `RELATITOR_BUILD_COMMIT`, and by the app's tests (`src/build_info.rs`), so both
//! run the same code. Standard library only: the build script takes no new
//! dependency.
//!
//! It runs `git` at most twice and never fails: without `git`, outside a
//! repository (a source archive) or on any unexpected answer the commit is
//! [`UNKNOWN`].

use std::path::{Path, PathBuf};
use std::process::Command;

/// The commit when it cannot be read.
pub const UNKNOWN: &str = "unknown";

/// How many characters of the full commit hash are kept.
const SHORT: usize = 7;

/// What `git` says about the checkout.
pub struct GitState {
    /// The short commit, seven lowercase hex characters, with `-dirty` when a
    /// tracked file has changes; or [`UNKNOWN`].
    pub commit: String,
    /// The files whose change means the commit may have changed: the checkout's
    /// `HEAD` and `index`, the branch's loose ref and `packed-refs`. Only those
    /// that exist, because Cargo re-runs a build script on every build when a
    /// `rerun-if-changed` path is missing. Empty when the commit is unknown.
    pub watch: Vec<PathBuf>,
}

impl GitState {
    fn unknown() -> Self {
        GitState {
            commit: UNKNOWN.to_owned(),
            watch: Vec::new(),
        }
    }
}

/// Reads the commit of the checkout that holds `dir`. With `ceiling`, `git` looks
/// for a repository no higher than that folder (`GIT_CEILING_DIRECTORIES`).
pub fn read(dir: &Path, ceiling: Option<&Path>) -> GitState {
    read_inner(dir, ceiling).unwrap_or_else(GitState::unknown)
}

fn read_inner(dir: &Path, ceiling: Option<&Path>) -> Option<GitState> {
    let dir = if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(dir)
    };

    let out = git(
        &dir,
        ceiling,
        &[
            "rev-parse",
            "HEAD",
            "--absolute-git-dir",
            "--git-common-dir",
        ],
    )?;
    let mut lines = out.lines().map(str::trim);
    let (sha, git_dir, common_dir) = (lines.next()?, lines.next()?, lines.next()?);
    if lines.next().is_some()
        || sha.len() < SHORT
        || !sha.chars().all(|c| c.is_ascii_hexdigit())
        || git_dir.is_empty()
        || common_dir.is_empty()
    {
        return None;
    }
    let git_dir = PathBuf::from(git_dir);
    // A relative common dir is relative to the folder git ran in; `join` keeps an
    // absolute one as it is.
    let common_dir = dir.join(common_dir);

    let status = git(
        &dir,
        ceiling,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ],
    )?;
    let mut commit = sha[..SHORT].to_ascii_lowercase();
    if !status.trim().is_empty() {
        commit.push_str("-dirty");
    }

    let head = git_dir.join("HEAD");
    let mut watch = vec![head.clone(), git_dir.join("index")];
    if let Ok(text) = std::fs::read_to_string(&head)
        && let Some(reference) = text.trim().strip_prefix("ref:")
    {
        watch.push(common_dir.join(reference.trim()));
    }
    watch.push(common_dir.join("packed-refs"));
    watch.retain(|path| path.exists());

    Some(GitState { commit, watch })
}

/// Runs `git` with `args` in `dir`; its standard output when it succeeds.
fn git(dir: &Path, ceiling: Option<&Path>, args: &[&str]) -> Option<String> {
    let mut command = Command::new("git");
    command.args(args).current_dir(dir);
    if let Some(ceiling) = ceiling {
        command.env("GIT_CEILING_DIRECTORIES", ceiling);
    }
    let output = command.output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}
