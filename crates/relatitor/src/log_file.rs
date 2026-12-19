//! The log file in the settings folder of the run (issue #462): the notices the
//! app prints to standard error, and panics, kept where a tester can find them
//! when the app was opened from Finder and standard error went nowhere.
//!
//! The file is [`LOG_FILE`] in the settings folder ([`crate::settings_dir`]), so
//! `--settings-dir` and `RELATITOR_SETTINGS_DIR` move it too. It is opened once at
//! start, after the folder is chosen. A run's first line names the time, the app
//! version, the build commit, the OS and the architecture. When the file is over
//! [`MAX_BYTES`] at start it is renamed to [`ROTATED_FILE`], replacing an older
//! one, and a new file starts.
//!
//! Every notice goes through [`notice`], which prints it to standard error as
//! before and writes the same line to the log. Its callers are reviewed: their
//! text holds paths, counts, timings, a variable name and the settings store's
//! notices, never a secret (ADR-0034, ADR-0053), statement text or parameter
//! values. A test fails when a new file calls it, so that the new caller is
//! reviewed too. A panic hook records only the thread and location. The message
//! can contain private data (#471), so only the previous hook prints it.
//!
//! If the log cannot be opened or written, the app runs on without it and says so
//! once on standard error. The names, the size and the first line are provisional.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The log's file name in the settings folder (provisional).
pub const LOG_FILE: &str = "relatitor.log";

/// The previous log, kept when the log grew past [`MAX_BYTES`] (provisional).
pub const ROTATED_FILE: &str = "relatitor.log.1";

/// The size past which the log is rotated at start: 1 MiB (provisional).
pub const MAX_BYTES: u64 = 1 << 20;

/// The build commit, set by `build.rs` when it can read it; `unknown` otherwise.
const COMMIT: &str = match option_env!("RELATITOR_BUILD_COMMIT") {
    Some(commit) => commit,
    None => "unknown",
};

/// What About shows when there is no log for this run.
const NOT_KEPT: &str = "Not kept for this run";

/// An open log file. Lines are appended under a lock, one write each.
pub struct LogFile {
    path: PathBuf,
    /// `None` once a write has failed: the run goes on without the log.
    file: Mutex<Option<File>>,
}

impl LogFile {
    /// Opens the log in `folder`, creating the folder if it is missing, rotating
    /// the log first when it is larger than `max` bytes, and writes the run's
    /// start line.
    pub fn open(folder: &Path, max: u64) -> io::Result<LogFile> {
        fs::create_dir_all(folder)?;
        let path = folder.join(LOG_FILE);
        if fs::metadata(&path).is_ok_and(|meta| meta.len() > max) {
            // Rename replaces an older rotated file, on Windows too.
            fs::rename(&path, folder.join(ROTATED_FILE))?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let line = start_line(
            &utc_stamp(secs),
            relatitor_core::about::VERSION,
            COMMIT,
            std::env::consts::OS,
            std::env::consts::ARCH,
        );
        file.write_all(format!("{line}\n").as_bytes())?;
        Ok(LogFile {
            path,
            file: Mutex::new(Some(file)),
        })
    }

    /// Appends `line` and a line end. On the first error the log is dropped for
    /// the rest of the run, and that is said once on standard error.
    pub fn write_line(&self, line: &str) {
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(open) = file.as_mut() else {
            return;
        };
        if let Err(err) = open.write_all(format!("{line}\n").as_bytes()) {
            *file = None;
            eprintln!("relatitor: log: not written, the run goes on without it: {err}");
        }
    }

    /// Where the log is.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// The first line of a run in the log (provisional), such as
/// `--- 2026-12-13T09:41:07Z Relatitor 0.1.0 build abc1234 macos aarch64`.
fn start_line(stamp: &str, version: &str, commit: &str, os: &str, arch: &str) -> String {
    format!(
        "--- {stamp} {} {version} build {commit} {os} {arch}",
        relatitor_core::about::APP_NAME
    )
}

/// Seconds since the Unix epoch as a UTC time, `YYYY-MM-DDTHH:MM:SSZ`. The date is
/// the proleptic Gregorian civil date of the day count (H. Hinnant's
/// `civil_from_days`), so no date crate is needed.
fn utc_stamp(secs_since_epoch: u64) -> String {
    let days = secs_since_epoch / 86_400;
    let rest = secs_since_epoch % 86_400;
    let (hour, minute, second) = (rest / 3600, rest % 3600 / 60, rest % 60);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The log of this run, once [`init`] opened it.
static LOG: OnceLock<LogFile> = OnceLock::new();

/// Opens the log in the settings folder of the run and installs the panic hook.
/// Call once, after the folder is chosen. If the log cannot be opened, says so
/// once on standard error and returns: the run goes on without it.
pub fn init(folder: &Path) {
    if LOG.get().is_some() {
        return;
    }
    match LogFile::open(folder, MAX_BYTES) {
        Ok(log) => {
            let path = log.path().to_path_buf();
            if LOG.set(log).is_ok() {
                let previous = std::panic::take_hook();
                std::panic::set_hook(Box::new(panic_hook(path, previous)));
            }
        }
        Err(err) => eprintln!("relatitor: log: not kept for this run: {err}"),
    }
}

/// Prints `relatitor: {text}` to standard error and writes the same line to the
/// log, when there is one. Every caller is reviewed: no secret, statement text or
/// parameter value may be in `text`.
pub fn notice(text: &str) {
    let line = format!("relatitor: {text}");
    eprintln!("{line}");
    if let Some(log) = LOG.get() {
        log.write_line(&line);
    }
}

/// The log's path for this run, or `None` when it is not kept.
pub fn path() -> Option<&'static Path> {
    LOG.get().map(LogFile::path)
}

/// What About shows for the log: its path, or that it is not kept.
pub fn about_text(path: Option<&Path>) -> String {
    path.map_or_else(|| NOT_KEPT.to_owned(), |path| path.display().to_string())
}

/// The previous panic hook, as [`std::panic::take_hook`] returns it.
pub type PreviousHook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync + 'static>;

/// A panic hook that appends the thread and location to the log at `path`, then
/// runs `previous`. It takes no lock, so a panic on a thread that
/// holds the log's lock cannot deadlock it: it opens the file afresh, makes one
/// write and ignores every error.
pub fn panic_hook(
    path: PathBuf,
    previous: PreviousHook,
) -> impl Fn(&PanicHookInfo<'_>) + Send + Sync + 'static {
    move |info| {
        let location = info
            .location()
            .map(|at| format!("{}:{}:{}", at.file(), at.line(), at.column()));
        let thread = std::thread::current();
        let line = panic_line(location, thread.name().unwrap_or("unnamed"));
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
            let _ = file.write_all(line.as_bytes());
        }
        previous(info);
    }
}

/// The log entry for a panic, including the trailing newline.
fn panic_line(location: Option<String>, thread: &str) -> String {
    let at = location.unwrap_or_else(|| "an unknown place".to_owned());
    format!("relatitor: panic in thread '{thread}' at {at}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new, empty folder under the system's temporary folder, removed when
    /// dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path = std::env::temp_dir().join(format!(
                "relatitor-log-file-{name}-{}-{nanos}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn read(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn opening_writes_the_start_line() {
        let dir = TempDir::new("start");
        let folder = dir.0.join("nested");
        let log = LogFile::open(&folder, MAX_BYTES).unwrap();
        assert_eq!(log.path(), folder.join(LOG_FILE));
        log.write_line("relatitor: a notice");
        let text = read(log.path());
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].starts_with("--- "), "{text}");
        assert!(lines[0].contains(relatitor_core::about::VERSION), "{text}");
        assert_eq!(lines[1], "relatitor: a notice");
    }

    #[test]
    fn a_large_log_is_rotated_at_start() {
        let dir = TempDir::new("rotate");
        let log_path = dir.0.join(LOG_FILE);
        let rotated = dir.0.join(ROTATED_FILE);
        fs::write(&rotated, "an older rotated log\n").unwrap();
        let old = vec![b'x'; (MAX_BYTES + 1) as usize];
        fs::write(&log_path, &old).unwrap();

        let log = LogFile::open(&dir.0, MAX_BYTES).unwrap();
        assert_eq!(
            fs::read(&rotated).unwrap(),
            old,
            "the older one is replaced"
        );
        let text = read(log.path());
        assert_eq!(text.lines().count(), 1, "only the start line: {text}");
        assert!(text.starts_with("--- "), "{text}");
    }

    #[test]
    fn a_small_log_is_appended() {
        let dir = TempDir::new("append");
        let log_path = dir.0.join(LOG_FILE);
        fs::write(&log_path, "an earlier run\n").unwrap();
        let log = LogFile::open(&dir.0, MAX_BYTES).unwrap();
        let text = read(log.path());
        assert!(text.starts_with("an earlier run\n--- "), "{text}");
        assert!(!dir.0.join(ROTATED_FILE).exists());
        // A log of exactly the size is kept: only a larger one is rotated.
        drop(log);
        let size = fs::metadata(&log_path).unwrap().len();
        LogFile::open(&dir.0, size).unwrap();
        assert!(!dir.0.join(ROTATED_FILE).exists());
    }

    #[test]
    fn utc_stamp_reads_known_dates() {
        assert_eq!(utc_stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc_stamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(utc_stamp(951_955_199), "2000-03-01T23:59:59Z");
        assert_eq!(utc_stamp(1_798_761_599), "2026-12-31T23:59:59Z");
        assert_eq!(utc_stamp(4_107_542_400), "2100-03-01T00:00:00Z");
    }

    #[test]
    fn the_start_line_names_version_commit_os_and_arch() {
        let line = start_line(
            "2026-12-13T09:41:07Z",
            "0.1.0",
            "abc1234",
            "macos",
            "aarch64",
        );
        assert_eq!(
            line,
            "--- 2026-12-13T09:41:07Z Relatitor 0.1.0 build abc1234 macos aarch64"
        );
        assert!(!COMMIT.is_empty());
    }

    #[test]
    fn a_panic_logs_the_thread_and_location_without_the_payload() {
        const STATEMENT: &str = "MATCH (n:PrivateLabel) WHERE n.name = $name RETURN n";
        const PARAMETER: &str = "parameter-marker";
        const SECRET: &str = "secret-marker";

        let dir = TempDir::new("panic");
        let path = dir.0.join(LOG_FILE);
        std::panic::set_hook(Box::new(panic_hook(path.clone(), std::panic::take_hook())));
        let joined = std::thread::Builder::new()
            .name("log-panic-test".into())
            .spawn(|| panic!("{STATEMENT}\nname={PARAMETER} secret={SECRET}"))
            .unwrap()
            .join();
        assert!(joined.is_err());
        let text = read(&path);
        assert!(text.contains("panic in thread 'log-panic-test'"), "{text}");
        assert!(text.contains("log_file.rs:"), "{text}");
        for marker in ["MATCH", "PrivateLabel", PARAMETER, SECRET] {
            assert!(!text.contains(marker), "{text}");
        }
    }

    #[test]
    fn an_unwritable_folder_is_reported_not_fatal() {
        let dir = TempDir::new("unwritable");
        let file = dir.0.join("a-file");
        fs::write(&file, "").unwrap();
        assert!(LogFile::open(&file.join("below"), MAX_BYTES).is_err());
        // Without a log, a notice still reaches standard error and nothing fails.
        notice("log test: a notice with no log");
    }

    #[test]
    fn about_shows_the_path_or_that_there_is_none() {
        let path = std::env::temp_dir().join(LOG_FILE);
        assert_eq!(about_text(Some(&path)), path.display().to_string());
        assert_eq!(about_text(None), "Not kept for this run");
    }

    /// The files that may call the helper. Each one's text was reviewed: it holds
    /// only paths, counts, timings, a variable name and the settings store's
    /// notices, never a secret, statement text or parameter values. A new caller
    /// is added here after the same review.
    const REVIEWED_CALLERS: [&str; 13] = [
        "device_zone.rs",
        "finder.rs",
        "services.rs",
        "settings_dir.rs",
        "shell/home/compose.rs",
        "shell/inspector/state.rs",
        "shell/inspector/state/neighbours.rs",
        "shell/mod.rs",
        "shell/open.rs",
        "shell/preferences.rs",
        "shell/tabs/query/history/mod.rs",
        "shell/tabs/query/sidebar/library/persistence.rs",
        "ui/map/tiers.rs",
        "window.rs",
    ];

    fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }

    #[test]
    fn notices_come_only_from_reviewed_callers() {
        let src = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        let mut files = Vec::new();
        rust_files(src, &mut files);
        let needle = ["log_file", "::notice("].concat();
        let mut callers: Vec<String> = files
            .iter()
            .filter(|path| read(path).contains(&needle))
            .map(|path| {
                let relative = path.strip_prefix(src).unwrap();
                relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect();
        callers.sort();
        assert_eq!(callers, REVIEWED_CALLERS);
    }
}
