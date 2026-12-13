//! The `relate` CLI runner and supervisor against a stub CLI (ADR-0046, ADR-0053).
//!
//! The stub is `tests/stub/relate_stub.rs`, built by cargo as the
//! `relatitor-relate-stub` binary. Each test copies it into a temporary folder as
//! `relate`, so no real `relate` is needed and the real `PATH` is never searched.
//! These tests run in CI on macOS, Windows and Linux.

use std::path::PathBuf;
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relatitor_core::cli::{
    CliCommand, CliError, CliRunner, CliStatus, Neo4jCredential, REDACTED, Supervisor, SystemCli,
    executable_name, find_relate_in, neo4j_env,
};
use relatitor_core::engine::ENGINE_VERSION;
use relatitor_core::settings::SecretValue;

const RUN_TIMEOUT: Duration = Duration::from_secs(60);
const DEADLINE: Duration = Duration::from_secs(10);
/// Set by `inherited_neo4j_variables_do_not_reach_the_child` on the test process
/// it starts, so the inner test knows the inherited variables are meant to be there.
const INHERIT_MARKER: &str = "RELATITOR_CLI_INHERIT_CHECK";

/// A copy of the stub CLI in its own temporary folder.
struct Stub {
    dir: tempfile::TempDir,
    program: PathBuf,
}

impl Stub {
    fn new(mode: &str, version: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(executable_name());
        std::fs::copy(env!("CARGO_BIN_EXE_relatitor-relate-stub"), &program).unwrap();
        let config = serde_json::json!({
            "version": version,
            "mode": mode,
            "record": dir.path().join("record.json"),
        });
        std::fs::write(dir.path().join("stub.json"), config.to_string()).unwrap();
        Self { dir, program }
    }

    fn cli(&self) -> SystemCli {
        SystemCli::at(&self.program)
    }

    fn record(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.dir.path().join("record.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn heartbeat(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join("heartbeat")).ok()
    }

    /// Waits until the serving stub has written its heartbeat.
    fn wait_for_heartbeat(&self) {
        let start = Instant::now();
        while self.heartbeat().is_none_or(|beat| beat.is_empty()) {
            assert!(start.elapsed() < DEADLINE, "the stub never started serving");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Whether the heartbeat stops changing for 500 ms within the deadline.
    fn heartbeat_stops(&self) -> bool {
        let start = Instant::now();
        let mut last = self.heartbeat();
        let mut since = Instant::now();
        while start.elapsed() < DEADLINE {
            std::thread::sleep(Duration::from_millis(50));
            let now = self.heartbeat();
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() >= Duration::from_millis(500) {
                return true;
            }
        }
        false
    }
}

/// A password no other test uses.
fn unique_password() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("pw-{nanos:x}-{}-$ecret", std::process::id())
}

fn credential(password: &str) -> Neo4jCredential {
    Neo4jCredential {
        uri: "neo4j://127.0.0.1:7687".to_owned(),
        username: "neo4j".to_owned(),
        password: SecretValue::new(password),
        database: Some("movies".to_owned()),
        allow_plaintext: true,
    }
}

// Every log line of this test binary, for the check that no secret is logged.
static LOG_LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct CaptureLogger;

impl log::Log for CaptureLogger {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        LOG_LINES.lock().unwrap().push(format!(
            "{} {}: {}",
            record.level(),
            record.target(),
            record.args()
        ));
    }
    fn flush(&self) {}
}

fn install_logger() {
    static ONCE: Once = Once::new();
    static LOGGER: CaptureLogger = CaptureLogger;
    ONCE.call_once(|| {
        log::set_logger(&LOGGER).unwrap();
        log::set_max_level(log::LevelFilter::Trace);
    });
}

#[test]
fn a_missing_cli_is_reported() {
    let empty = tempfile::tempdir().unwrap();
    let found = find_relate_in(vec![empty.path().to_path_buf()]);
    assert_eq!(found, None);
    let cli = SystemCli::with_program(found);
    assert_eq!(cli.status(), CliStatus::Missing);
    assert_eq!(
        cli.run(&CliCommand::new().arg("--help"), RUN_TIMEOUT),
        Err(CliError::Missing)
    );
}

#[test]
fn the_stub_is_found_where_it_is() {
    let stub = Stub::new("record", ENGINE_VERSION);
    let empty = tempfile::tempdir().unwrap();
    let found = find_relate_in(vec![
        empty.path().to_path_buf(),
        stub.dir.path().to_path_buf(),
    ]);
    assert_eq!(found.as_deref(), Some(stub.program.as_path()));
}

#[test]
fn a_cli_of_another_version_is_reported() {
    let stub = Stub::new("record", "9.9.9");
    assert_eq!(
        stub.cli().status(),
        CliStatus::Mismatch {
            program: stub.program.clone(),
            found: "9.9.9".to_owned(),
            expected: ENGINE_VERSION,
        }
    );
}

#[test]
fn the_matching_cli_is_ready() {
    let stub = Stub::new("record", ENGINE_VERSION);
    let status = stub.cli().status();
    assert_eq!(
        status,
        CliStatus::Ready {
            program: stub.program.clone(),
            version: ENGINE_VERSION.to_owned(),
        }
    );
    assert!(status.is_ready());
}

#[test]
fn unreadable_version_output_is_reported() {
    let stub = Stub::new("garbled", ENGINE_VERSION);
    assert!(
        matches!(stub.cli().status(), CliStatus::Unreadable { ref program, .. } if *program == stub.program),
        "garbled output must be unreadable"
    );
    let gone = stub.dir.path().join("no-such-relate");
    assert!(matches!(
        SystemCli::at(&gone).status(),
        CliStatus::Unreadable { .. }
    ));
}

#[test]
fn values_are_separate_arguments() {
    let stub = Stub::new("record", ENGINE_VERSION);
    let tricky = ["a value; echo injected", "$(whoami)", "it's \"quoted\"", ""];
    let command = CliCommand::new().arg("query").args(tricky);
    let output = stub.cli().run(&command, RUN_TIMEOUT).unwrap();
    assert!(output.success(), "{output:?}");
    let record = stub.record();
    let args: Vec<&str> = record["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    let mut expected = vec!["query"];
    expected.extend(tricky);
    assert_eq!(args, expected);
}

#[test]
fn a_secret_reaches_only_the_child_environment() {
    install_logger();
    let password = unique_password();
    let credential = credential(&password);
    let command = CliCommand::new()
        .arg("pull")
        .args(credential.plaintext_args())
        .arg("--json")
        .env(&neo4j_env(Some(&credential)));

    // In the child's environment, with the other variables, and NEO4J_USER removed.
    let stub = Stub::new("record", ENGINE_VERSION);
    let output = stub.cli().run(&command, RUN_TIMEOUT).unwrap();
    let record = stub.record();
    assert_eq!(record["env"]["NEO4J_PASSWORD"], password.as_str());
    assert_eq!(record["env"]["NEO4J_URI"], "neo4j://127.0.0.1:7687");
    assert_eq!(record["env"]["NEO4J_USERNAME"], "neo4j");
    assert_eq!(record["env"]["NEO4J_DATABASE"], "movies");
    assert_eq!(record["env"]["NEO4J_USER"], serde_json::Value::Null);

    // Not in an argument: the child's argument list and the command's.
    assert_eq!(
        record["args"],
        serde_json::json!(["pull", "--allow-plaintext", "--json"])
    );
    let mut texts: Vec<(String, String)> = command
        .arguments()
        .iter()
        .map(|arg| ("argument".to_owned(), arg.to_string_lossy().into_owned()))
        .collect();

    // Not in the shown command or its debug form.
    assert!(command.shown().contains("NEO4J_PASSWORD=<password>"));
    texts.push(("shown command".to_owned(), command.shown()));
    texts.push(("debug".to_owned(), format!("{command:?}")));
    texts.push(("debug env".to_owned(), format!("{:?}", command.child_env())));
    texts.push(("debug credential".to_owned(), format!("{credential:?}")));

    // The stub echoed it on both pipes; what is passed on is redacted.
    assert!(output.stdout.contains(REDACTED), "{}", output.stdout);
    assert!(output.stderr.contains(REDACTED), "{}", output.stderr);
    texts.push(("stdout".to_owned(), output.stdout.clone()));
    texts.push(("stderr".to_owned(), output.stderr.clone()));
    texts.push(("debug output".to_owned(), format!("{output:?}")));

    // Not in any error.
    let bad = output.json::<u32>().unwrap_err();
    texts.push(("bad output error".to_owned(), bad.to_string()));
    let failing = Stub::new("fail", ENGINE_VERSION);
    let failed = failing
        .cli()
        .run(&command, RUN_TIMEOUT)
        .unwrap()
        .require_success()
        .unwrap_err();
    assert!(
        matches!(failed, CliError::Failed { code: Some(3), .. }),
        "{failed:?}"
    );
    assert!(failed.to_string().contains(REDACTED), "{failed}");
    texts.push(("failed error".to_owned(), failed.to_string()));
    texts.push(("failed debug".to_owned(), format!("{failed:?}")));
    let serving = Stub::new("serve", ENGINE_VERSION);
    let timed_out = serving
        .cli()
        .run(&command, Duration::from_millis(300))
        .unwrap_err();
    texts.push(("timeout error".to_owned(), timed_out.to_string()));

    // Not in the supervisor's output lines.
    let supervisor = Supervisor::new();
    let serving = Stub::new("serve", ENGINE_VERSION);
    let id = serving.cli().start(&supervisor, &command).unwrap();
    let start = Instant::now();
    let mut lines = Vec::new();
    while lines.is_empty() {
        assert!(
            start.elapsed() < DEADLINE,
            "the serving stub printed nothing"
        );
        std::thread::sleep(Duration::from_millis(20));
        lines = supervisor.take_output_lines(id);
    }
    assert!(lines[0].contains(REDACTED), "{lines:?}");
    texts.extend(
        lines
            .into_iter()
            .map(|line| ("output line".to_owned(), line)),
    );
    supervisor.stop(id, Duration::from_secs(2));

    // Not in any log line. The runner logged something, so the logger is working.
    let logged = LOG_LINES.lock().unwrap().clone();
    assert!(
        logged.iter().any(|line| line.contains("relate CLI")),
        "{logged:?}"
    );
    texts.extend(logged.into_iter().map(|line| ("log line".to_owned(), line)));

    for (what, text) in texts {
        assert!(
            !text.contains(&password),
            "the password is in the {what}: {text}"
        );
    }
}

#[test]
fn inherited_neo4j_variables_do_not_reach_the_child() {
    // The variables are set on a second run of this test binary only, never with
    // `std::env::set_var` in this process.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "inherited_inner",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(INHERIT_MARKER, "1")
        .env("NEO4J_URI", "neo4j://inherited:7687")
        .env("NEO4J_USERNAME", "inherited-user")
        .env("NEO4J_PASSWORD", "inherited-password")
        .env("NEO4J_DATABASE", "inherited-db")
        .env("NEO4J_USER", "inherited-alias")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the inner test failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("1 passed"),
        "the inner test did not run:\n{stdout}\n{stderr}"
    );
}

/// Run by `inherited_neo4j_variables_do_not_reach_the_child` with `NEO4J_*` set in
/// this process's environment.
#[test]
#[ignore = "run by inherited_neo4j_variables_do_not_reach_the_child"]
fn inherited_inner() {
    if std::env::var_os(INHERIT_MARKER).is_some() {
        assert_eq!(
            std::env::var("NEO4J_PASSWORD").as_deref(),
            Ok("inherited-password"),
            "the outer test must set the inherited variables"
        );
    }
    let stub = Stub::new("record", ENGINE_VERSION);

    // With no credential, none of the five reaches the child.
    stub.cli()
        .run(&CliCommand::new().arg("pull"), RUN_TIMEOUT)
        .unwrap();
    let record = stub.record();
    for name in [
        "NEO4J_URI",
        "NEO4J_USERNAME",
        "NEO4J_PASSWORD",
        "NEO4J_DATABASE",
        "NEO4J_USER",
    ] {
        assert_eq!(
            record["env"][name],
            serde_json::Value::Null,
            "{name} was inherited"
        );
    }

    // With a credential without a database, the credential's values win, and the
    // database and the alias are still removed.
    let mut credential = credential("set-password");
    credential.database = None;
    let command = CliCommand::new()
        .arg("pull")
        .env(&neo4j_env(Some(&credential)));
    stub.cli().run(&command, RUN_TIMEOUT).unwrap();
    let record = stub.record();
    assert_eq!(record["env"]["NEO4J_PASSWORD"], "set-password");
    assert_eq!(record["env"]["NEO4J_USERNAME"], "neo4j");
    assert_eq!(record["env"]["NEO4J_DATABASE"], serde_json::Value::Null);
    assert_eq!(record["env"]["NEO4J_USER"], serde_json::Value::Null);
}

#[test]
fn the_supervisor_ends_its_child_on_drop() {
    let stub = Stub::new("serve", ENGINE_VERSION);
    let supervisor = Supervisor::new();
    let id = stub
        .cli()
        .start(&supervisor, &CliCommand::new().arg("serve"))
        .unwrap();
    stub.wait_for_heartbeat();
    assert!(supervisor.is_running(id));
    // The stub would keep beating if nothing stopped it.
    assert!(!stub.heartbeat_stops_within(Duration::from_millis(300)));
    drop(supervisor);
    assert!(
        stub.heartbeat_stops(),
        "the child kept running after the supervisor was dropped"
    );
}

#[test]
fn the_supervisor_stops_a_child_when_asked() {
    let stub = Stub::new("serve", ENGINE_VERSION);
    let other = Stub::new("serve", ENGINE_VERSION);
    let supervisor = Supervisor::new();
    let id = stub
        .cli()
        .start(&supervisor, &CliCommand::new().arg("serve"))
        .unwrap();
    let other_id = other
        .cli()
        .start(&supervisor, &CliCommand::new().arg("serve"))
        .unwrap();
    stub.wait_for_heartbeat();
    other.wait_for_heartbeat();

    let exit = supervisor
        .stop(id, Duration::from_secs(5))
        .expect("a child to stop");
    assert!(!supervisor.is_running(id));
    assert_eq!(supervisor.stop(id, Duration::ZERO), None);
    assert!(stub.heartbeat_stops());
    // On Unix the stop is graceful: the stub catches SIGTERM and exits with code 0,
    // rather than being killed. tests/cli_orphans.rs covers the clean stop.
    #[cfg(unix)]
    assert_eq!((exit.code, exit.signal), (Some(0), None), "{exit:?}");
    #[cfg(not(unix))]
    let _ = exit;

    assert!(supervisor.is_running(other_id));
    supervisor.stop_all(Duration::from_secs(5));
    assert!(!supervisor.is_running(other_id));
    assert!(other.heartbeat_stops());
}

#[test]
fn a_run_that_overruns_its_timeout_is_stopped() {
    let stub = Stub::new("serve", ENGINE_VERSION);
    let start = Instant::now();
    let result = stub
        .cli()
        .run(&CliCommand::new().arg("serve"), Duration::from_millis(300));
    assert_eq!(result, Err(CliError::TimedOut(Duration::from_millis(300))));
    assert!(
        start.elapsed() < DEADLINE,
        "the run took {:?}",
        start.elapsed()
    );
    assert!(
        stub.heartbeat_stops(),
        "the child kept running after its timeout"
    );
}

impl Stub {
    /// Whether the heartbeat stays unchanged for `window` (it should not while
    /// serving).
    fn heartbeat_stops_within(&self, window: Duration) -> bool {
        let before = self.heartbeat();
        std::thread::sleep(window);
        self.heartbeat() == before
    }
}
