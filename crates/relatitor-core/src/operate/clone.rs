//! Back up and convert (issue #56): copy a store to a new path, between a
//! directory and a `.rl` file, and between the Parquet, JSON and Markdown
//! snapshot formats, with the counts of the copy checked against the source.
//!
//! The copy is the embedded engine's clone ([`Engine::clone_store`]), the API
//! behind `relate clone` (ADR-0007; the owner's decision on the issue). The
//! panel shows the command that does the same ([`equivalent_command`]).
//!
//! Rules this module keeps, whatever the caller asks:
//!
//! - **Never overwrite.** [`run_clone`] checks the target first
//!   ([`check_target`]) and refuses unless nothing is there. It never removes
//!   or replaces a path. The engine also creates the target exclusively.
//! - **Never write to the source.** The engine opens the source read-only, and
//!   a target that is the source, or inside a directory source, is refused.
//! - **Counts checked.** After the copy, the source and the copy are each
//!   opened read-only as a snapshot and counted with
//!   `MATCH (n) RETURN count(n)` and `MATCH ()-[r]->() RETURN count(r)` under a
//!   background timeout (ADR-0048). The cold catalog has no counts for a JSON
//!   or Markdown store (ADR-0037), so the stores are opened.
//!
//! The engine's clone has no progress and no cancel, so [`run_clone`] blocks
//! until it is done: the app runs it off the UI thread and shows the time
//! passed.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};

use crate::engine::Engine;
use crate::result::Value;
use crate::session::{Location, Params, RunOptions, Session, SessionError, SnapshotFormat};

/// The statement that counts every node of a store.
pub const COUNT_NODES: &str = "MATCH (n) RETURN count(n) AS count";

/// The statement that counts every relationship of a store.
pub const COUNT_RELATIONSHIPS: &str = "MATCH ()-[r]->() RETURN count(r) AS count";

/// The shape of a store on disk, as the engine infers it from the path: a
/// `.rl` suffix (or the legacy `.cl`) names a single file, anything else a
/// directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetForm {
    Directory,
    Bundle,
}

impl TargetForm {
    /// Every form, in the order the panel offers them.
    pub const ALL: [TargetForm; 2] = [TargetForm::Directory, TargetForm::Bundle];

    /// The form the engine gives a store at `path`.
    pub fn of(path: &Path) -> Self {
        if is_bundle_path(path) {
            Self::Bundle
        } else {
            Self::Directory
        }
    }

    /// How the panel names the form.
    pub fn label(self) -> &'static str {
        match self {
            Self::Directory => "Directory",
            Self::Bundle => ".rl file",
        }
    }
}

/// Whether the engine reads `path` as a single-file bundle: its last part
/// ends in `.rl`, or the legacy `.cl`, in any case, trailing separators
/// aside. The engine's own rule (`relate_storage::is_bundle_path`), which a
/// test compares with this one.
pub fn is_bundle_path(path: &Path) -> bool {
    let raw = path.as_os_str().to_string_lossy();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    Path::new(trimmed)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rl") || e.eq_ignore_ascii_case("cl"))
}

/// One copy to make: from the store at `source` to a new store at `target`,
/// with the target's snapshot `format`, or the source's for `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClonePlan {
    pub source: PathBuf,
    pub target: PathBuf,
    pub format: Option<SnapshotFormat>,
}

impl ClonePlan {
    /// The target's form, from its path.
    pub fn form(&self) -> TargetForm {
        TargetForm::of(&self.target)
    }
}

/// The name a backup gets unless the person picks another:
/// `<name>-backup-2026-12-12-1530`, with `.rl` for a single file. `<name>` is
/// the source's folder or file name without its `.rl`.
pub fn default_backup_name(source: &Path, form: TargetForm, at: DateTime<Local>) -> String {
    let stem = store_stem(source);
    let stamp = at.format("%Y-%m-%d-%H%M");
    match form {
        TargetForm::Directory => format!("{stem}-backup-{stamp}"),
        TargetForm::Bundle => format!("{stem}-backup-{stamp}.rl"),
    }
}

/// The name of the store at `path` without a bundle suffix: `basic` for
/// `basic/` and for `basic.rl`.
fn store_stem(path: &Path) -> String {
    let raw = path.as_os_str().to_string_lossy();
    let trimmed = Path::new(raw.trim_end_matches(['/', '\\']));
    let name = if is_bundle_path(trimmed) {
        trimmed.file_stem()
    } else {
        trimmed.file_name()
    };
    name.map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "store".to_owned())
}

/// `path` with its last part named for `form`: `.rl` added for a bundle, or
/// taken off for a directory. The panel's Directory and `.rl` choice changes
/// the path this way.
pub fn with_form(path: &Path, form: TargetForm) -> PathBuf {
    let raw = path.as_os_str().to_string_lossy();
    let trimmed = PathBuf::from(raw.trim_end_matches(['/', '\\']));
    match (form, TargetForm::of(&trimmed)) {
        (TargetForm::Bundle, TargetForm::Bundle)
        | (TargetForm::Directory, TargetForm::Directory) => trimmed,
        (TargetForm::Bundle, TargetForm::Directory) => {
            let mut name = trimmed.as_os_str().to_owned();
            name.push(".rl");
            PathBuf::from(name)
        }
        (TargetForm::Directory, TargetForm::Bundle) => trimmed.with_extension(""),
    }
}

/// `dir/name` if nothing is there, otherwise the first of `name-2`, `name-3`
/// and so on (before a `.rl` suffix) that is free.
pub fn next_free_name(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !exists(&first) {
        return first;
    }
    let bundle = is_bundle_path(Path::new(name));
    let (stem, suffix) = match name.rsplit_once('.') {
        Some((stem, ext)) if bundle && !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    // Bounded, so a folder full of copies cannot make this spin.
    for n in 2..10_000 {
        let candidate = dir.join(format!("{stem}-{n}{suffix}"));
        if !exists(&candidate) {
            return candidate;
        }
    }
    dir.join(format!("{stem}-{}{suffix}", std::process::id()))
}

/// The path the panel starts with: beside the source, under
/// [`default_backup_name`] for the time now, made free with
/// [`next_free_name`].
pub fn default_target(source: &Path, form: TargetForm) -> PathBuf {
    let raw = source.as_os_str().to_string_lossy();
    let trimmed = Path::new(raw.trim_end_matches(['/', '\\']));
    let folder = trimmed
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    next_free_name(folder, &default_backup_name(source, form, Local::now()))
}

/// How long a copy has run, as the panel shows it: `12 s`, `3 min 5 s`.
pub fn elapsed_words(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds} s")
    } else {
        format!("{} min {} s", seconds / 60, seconds % 60)
    }
}

/// Whether anything is at `path`, a broken link included.
fn exists(path: &Path) -> bool {
    path.symlink_metadata().is_ok()
}

/// What is at a target path, checked before anything is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetCheck {
    /// Nothing is there and its folder exists: the copy can be made.
    Free,
    /// The path is empty or relative. The panel needs a full path.
    NotAbsolute,
    /// Something is already there, a store or anything else. It is never
    /// overwritten.
    Exists,
    /// The folder it would go in does not exist.
    ParentMissing,
    /// It is the source itself.
    SameAsSource,
    /// It is inside the source directory, which would write into the source.
    InsideSource,
}

impl TargetCheck {
    /// What the panel says about the target, or `None` when it is free.
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Self::Free => None,
            Self::NotAbsolute => Some("Give the full path of the new store."),
            Self::Exists => Some(
                "Something is already at this path. Nothing was written: Relatitor never \
                 overwrites a store. Use the next free name, or choose another path.",
            ),
            Self::ParentMissing => Some("The folder this path is in does not exist."),
            Self::SameAsSource => Some("This is the database itself. Choose another path."),
            Self::InsideSource => Some(
                "This path is inside the database's own folder, and copying there would \
                 write into it. Choose a path outside it.",
            ),
        }
    }
}

/// Checks the plan's target without writing anything. See [`TargetCheck`].
pub fn check_target(plan: &ClonePlan) -> TargetCheck {
    let target = &plan.target;
    if target.as_os_str().is_empty() || !target.is_absolute() {
        return TargetCheck::NotAbsolute;
    }
    let source = canonical(&plan.source);
    let candidate = canonical(target);
    if candidate == source {
        return TargetCheck::SameAsSource;
    }
    if plan.source.is_dir() && candidate.starts_with(&source) {
        return TargetCheck::InsideSource;
    }
    if exists(target) {
        return TargetCheck::Exists;
    }
    match target.parent() {
        Some(parent) if parent.is_dir() => TargetCheck::Free,
        _ => TargetCheck::ParentMissing,
    }
}

/// `path` with links and `..` resolved as far as it exists: the canonical
/// path of its longest existing ancestor, then the rest as written.
fn canonical(path: &Path) -> PathBuf {
    if let Ok(found) = std::fs::canonicalize(path) {
        return found;
    }
    let mut rest = Vec::new();
    let mut at = path;
    while let Some(parent) = at.parent() {
        if let Some(name) = at.file_name() {
            rest.push(name.to_owned());
        }
        if let Ok(found) = std::fs::canonicalize(parent) {
            let mut out = found;
            for name in rest.iter().rev() {
                out.push(name);
            }
            return out;
        }
        at = parent;
    }
    // Nothing of it exists: keep it as written, without `.` parts.
    path.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect()
}

/// The `relate clone` command that makes the same copy, for the panel to
/// show (ADR-0007). As `relate clone --help` (v1.6.0) writes it: options
/// first, then the source and the target. Paths with spaces or other shell
/// characters are quoted for display only: the app runs no shell and passes
/// no text to one.
pub fn equivalent_command(plan: &ClonePlan) -> String {
    command_for(plan, cfg!(windows))
}

/// [`equivalent_command`], quoting for Windows (`"…"`) or a POSIX shell
/// (`'…'`).
fn command_for(plan: &ClonePlan, windows: bool) -> String {
    let mut words = vec!["relate".to_owned(), "clone".to_owned()];
    if let Some(format) = &plan.format {
        words.push("--to-snapshot-format".to_owned());
        words.push(format_flag(format));
    }
    words.push(quote(&plan.source.to_string_lossy(), windows));
    words.push(quote(&plan.target.to_string_lossy(), windows));
    words.join(" ")
}

/// The value `--to-snapshot-format` takes for `format`: `parquet`, `json` or
/// `markdown`.
pub fn format_flag(format: &SnapshotFormat) -> String {
    match format {
        SnapshotFormat::Parquet => "parquet".to_owned(),
        SnapshotFormat::Json => "json".to_owned(),
        SnapshotFormat::Markdown => "markdown".to_owned(),
        SnapshotFormat::Other(name) => name.to_ascii_lowercase(),
    }
}

/// `arg` as a shell shows it: as is when it has only plain characters,
/// otherwise quoted.
fn quote(arg: &str, windows: bool) -> String {
    let plain = !arg.is_empty()
        && arg.chars().all(|c| {
            c.is_alphanumeric() || matches!(c, '/' | '\\' | '.' | '_' | '-' | ':' | '+' | '@' | ',')
        });
    if plain {
        arg.to_owned()
    } else if windows {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// How many nodes and relationships a store has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StoreCounts {
    pub nodes: u64,
    pub relationships: u64,
}

impl fmt::Display for StoreCounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plural = |n: u64, one: &str, many: &str| {
            format!("{} {}", group(n), if n == 1 { one } else { many })
        };
        write!(
            f,
            "{}, {}",
            plural(self.nodes, "node", "nodes"),
            plural(self.relationships, "relationship", "relationships")
        )
    }
}

/// `n` with a comma every three digits: `4,163`.
fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What a finished copy found: the counts of the source and of the copy, and
/// how long the copy took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CloneReport {
    pub source: StoreCounts,
    pub target: StoreCounts,
    pub elapsed: Duration,
}

impl CloneReport {
    /// Whether the copy has as many nodes and relationships as the source.
    pub fn matches(&self) -> bool {
        self.source == self.target
    }
}

/// Which store a count was taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Source,
    Target,
}

/// Why a copy was not made, or not checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneError {
    /// The target was not free; nothing was written.
    Target(TargetCheck),
    /// The engine did not make the copy. A lock is
    /// [`SessionError::Locked`], with the source's path. The engine removes
    /// a target it had begun.
    Clone(SessionError),
    /// The copy was made but one store could not be counted.
    Verify { side: Side, error: SessionError },
}

impl fmt::Display for CloneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Target(check) => f.write_str(check.notice().unwrap_or("The target is free.")),
            Self::Clone(err) => write!(f, "the copy was not made: {err}"),
            Self::Verify { side, error } => write!(
                f,
                "the copy was made, but the {} could not be counted: {error}",
                match side {
                    Side::Source => "source",
                    Side::Target => "copy",
                }
            ),
        }
    }
}

impl std::error::Error for CloneError {}

/// Makes the copy `plan` describes and checks its counts. Blocks until done:
/// call it off the UI thread.
///
/// The target is checked first and the copy refused unless it is
/// [`TargetCheck::Free`]; nothing is written then. The source is only ever
/// opened read-only. Counting uses a background timeout and safe mode, as
/// other background reads do (ADR-0048).
pub fn run_clone(engine: &dyn Engine, plan: &ClonePlan) -> Result<CloneReport, CloneError> {
    run_clone_with_stamp(engine, plan, |_| ()).map(|(report, _)| report)
}

/// Capture the new target's identity before opening either snapshot. A
/// recovery copy must still refer to this same file after both counts.
pub(crate) fn run_clone_with_stamp<T>(
    engine: &dyn Engine,
    plan: &ClonePlan,
    stamp: impl FnOnce(&Path) -> T,
) -> Result<(CloneReport, T), CloneError> {
    let check = check_target(plan);
    if check != TargetCheck::Free {
        return Err(CloneError::Target(check));
    }
    let started = Instant::now();
    engine
        .clone_store(
            &Location::Path(plan.source.clone()),
            &plan.target,
            plan.format.clone(),
        )
        .map_err(CloneError::Clone)?;
    let elapsed = started.elapsed();
    let stamp = stamp(&plan.target);
    let target = count_store(engine, &plan.target).map_err(|error| CloneError::Verify {
        side: Side::Target,
        error,
    })?;
    let source = count_store(engine, &plan.source).map_err(|error| CloneError::Verify {
        side: Side::Source,
        error,
    })?;
    let report = CloneReport {
        source,
        target,
        elapsed,
    };
    Ok((report, stamp))
}

/// Opens the store at `path` read-only as a snapshot and counts its nodes and
/// relationships. The session is closed before this returns.
pub fn count_store(engine: &dyn Engine, path: &Path) -> Result<StoreCounts, SessionError> {
    let session = Session::open_snapshot(engine, &Location::Path(path.to_path_buf()))?;
    let options = RunOptions::background();
    let count = |statement: &str| -> Result<u64, SessionError> {
        let result = session.run(statement, Params::new(), options).wait()?;
        match result.rows.first().and_then(|row| row.first()) {
            Some(Value::Integer(n)) if *n >= 0 => Ok(*n as u64),
            other => Err(SessionError::Engine {
                message: format!("`{statement}` returned {other:?}, not a count"),
            }),
        }
    };
    Ok(StoreCounts {
        nodes: count(COUNT_NODES)?,
        relationships: count(COUNT_RELATIONSHIPS)?,
    })
}

/// The forms and formats this build can write, each a choice the panel
/// offers. Relate 1.6.0 as linked here writes every snapshot format, Parquet,
/// JSON and Markdown, into a directory and into a `.rl` file alike (a
/// Markdown directory is a vault of notes). `tests/clone.rs` clones every
/// fixture to every pair listed and fails if the engine refuses one.
pub fn offered_targets() -> Vec<(TargetForm, SnapshotFormat)> {
    TargetForm::ALL
        .into_iter()
        .flat_map(|form| {
            [
                SnapshotFormat::Parquet,
                SnapshotFormat::Json,
                SnapshotFormat::Markdown,
            ]
            .map(|format| (form, format))
        })
        .collect()
}

/// Whether the panel offers `format` for a target of `form`.
pub fn offers(form: TargetForm, format: &SnapshotFormat) -> bool {
    offered_targets()
        .iter()
        .any(|(f, fmt)| *f == form && fmt == format)
}

#[cfg(test)]
mod tests;
