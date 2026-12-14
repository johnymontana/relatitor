//! Serving through the supervisor against the stub CLI (issue #332, ADR-0040,
//! ADR-0053). The stub's `serve-listen` mode stands in for `relate serve`: it
//! listens on 127.0.0.1 only and answers complete requests with `200 OK`. No
//! real `relate` is started, and nothing binds beyond loopback. These run in CI
//! on macOS, Windows and Linux.

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use relatitor_core::cli::{SHORT_GRACE, Supervisor, executable_name};
use relatitor_core::serve::{
    LOOPBACK, PROBE_TIMEOUT, ServePlan, ServeProcess, all_answer, command, port_is_free,
};
use relatitor_core::settings::SecretValue;

const DEADLINE: Duration = Duration::from_secs(20);

/// A copy of the stub CLI in its own temporary folder, in `serve-listen` mode.
struct Stub {
    dir: tempfile::TempDir,
    program: PathBuf,
}

impl Stub {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join(executable_name());
        std::fs::copy(env!("CARGO_BIN_EXE_relatitor-relate-stub"), &program).unwrap();
        let config = serde_json::json!({
            "version": relatitor_core::engine::ENGINE_VERSION,
            "mode": "serve-listen",
            "record": dir.path().join("record.json"),
        });
        std::fs::write(dir.path().join("stub.json"), config.to_string()).unwrap();
        Self { dir, program }
    }

    // #459: checking a free port in the parent left a gap before the child
    // bound it. On macOS the probe succeeded while the stub got AddrInUse,
    // then the GET reset before the first byte. Port zero is for the stub
    // only: the OS assigns it a free port as it binds, and it keeps listening.
    fn http_plan(&self) -> ServePlan {
        let store = self.dir.path().join("store");
        std::fs::create_dir_all(&store).unwrap();
        ServePlan {
            http: Some(0),
            ..ServePlan::new(&store)
        }
    }

    fn record(&self) -> serde_json::Value {
        let start = Instant::now();
        loop {
            if let Ok(text) = std::fs::read_to_string(self.dir.path().join("record.json"))
                && let Ok(value) = serde_json::from_str(&text)
            {
                return value;
            }
            assert!(start.elapsed() < DEADLINE, "the stub wrote no record");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn clean_exit(&self) -> bool {
        self.dir.path().join("clean-exit").exists()
    }
}

/// A secret no other test uses.
fn unique_secret() -> SecretValue {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    SecretValue::new(format!("serve-{nanos:x}-{}", std::process::id()))
}

/// Probe the actual listener, whose port the stub records only after binding.
fn wait_until_answering(mut plan: ServePlan, record: &serde_json::Value) -> u16 {
    let port: u16 =
        serde_json::from_value(record["ports"][0].clone()).expect("the stub's HTTP port");
    assert_ne!(port, 0);
    plan.http = Some(port);
    let start = Instant::now();
    while !all_answer(&plan, PROBE_TIMEOUT) {
        assert!(start.elapsed() < DEADLINE, "the server never answered");
        std::thread::sleep(Duration::from_millis(50));
    }
    port
}

/// Waits until `port` can be bound again, which it can once nothing listens.
fn wait_until_free(port: u16) -> bool {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if port_is_free(port) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

// #459: the old get discarded read errors. A timeout before the first byte
// looked like an empty reply, and a reset after the status line could pass.
// The original CI failure lost the error, so we cannot tell which occurred.
fn read_reply(mut stream: impl Read) -> io::Result<()> {
    const EXPECTED: &str =
        "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nstub serve";
    let mut reply = String::new();
    if let Err(error) = stream.read_to_string(&mut reply) {
        // A blocking socket's read timeout is WouldBlock on Unix.
        let kind = match error.kind() {
            ErrorKind::WouldBlock => ErrorKind::TimedOut,
            kind => kind,
        };
        return Err(io::Error::new(
            kind,
            format!("reading HTTP reply after {} bytes: {error}", reply.len()),
        ));
    }
    if reply != EXPECTED {
        if EXPECTED.starts_with(&reply) {
            return Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                format!(
                    "incomplete HTTP reply: {} of {} bytes",
                    reply.len(),
                    EXPECTED.len()
                ),
            ));
        }
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("unexpected HTTP reply: {reply:?}"),
        ));
    }
    Ok(())
}

#[test]
fn a_partial_http_reply_distinguishes_reset_timeout_and_eof() {
    struct FailedRead(ErrorKind);
    impl Read for FailedRead {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(self.0.into())
        }
    }

    let status = b"HTTP/1.1 200 OK".as_slice();
    for (error, expected) in [
        (ErrorKind::ConnectionReset, ErrorKind::ConnectionReset),
        (ErrorKind::WouldBlock, ErrorKind::TimedOut),
        (ErrorKind::TimedOut, ErrorKind::TimedOut),
    ] {
        let err = read_reply(status.chain(FailedRead(error))).unwrap_err();
        assert_eq!(err.kind(), expected);
    }
    for reply in [b"".as_slice(), status] {
        assert_eq!(
            read_reply(reply).unwrap_err().kind(),
            ErrorKind::UnexpectedEof
        );
    }
}

fn get(port: u16) -> io::Result<()> {
    let addr = SocketAddr::from((LOOPBACK, port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
    read_reply(stream)
}

#[test]
fn http_serve_answers_on_loopback_and_stops_cleanly() {
    let stub = Stub::new();
    let plan = stub.http_plan();
    let supervisor = Supervisor::new();
    let process: &dyn ServeProcess = &supervisor;
    let id = process
        .start(&stub.program, &command(&plan, &unique_secret()))
        .expect("the stub starts");
    let port = wait_until_answering(plan, &stub.record());
    assert!(process.is_running(id));

    get(port).unwrap_or_else(|error| {
        panic!(
            "GET on port {port} failed: {error:?}, stub: {:?}",
            process.take_output_lines(id)
        )
    });

    let exit = process.stop(id, SHORT_GRACE).expect("the child was held");
    assert!(!process.is_running(id));
    assert!(wait_until_free(port), "port {port} is free again");
    if relatitor_core::cli::clean_stop_available() {
        assert_eq!(exit.code, Some(0), "{exit:?}");
        assert!(stub.clean_exit(), "the stub caught the clean stop");
    }
    // Nothing was written beside the store.
    let beside: Vec<_> = std::fs::read_dir(stub.dir.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("auth-token"))
        .collect();
    assert!(beside.is_empty(), "{beside:?}");
}

#[test]
fn the_credential_reaches_the_child_in_its_environment_only() {
    let stub = Stub::new();
    let plan = stub.http_plan();
    let secret = unique_secret();
    let cmd = command(&plan, &secret);
    let supervisor = Supervisor::new();
    let id = supervisor.start(&stub.program, &cmd).unwrap();
    let record = stub.record();
    wait_until_answering(plan, &record);

    assert_eq!(
        record["relate_auth_set"], true,
        "RELATE_AUTH reached the child"
    );
    assert_eq!(record["auth_flag"], false, "never --auth");
    let args = record["args"].to_string();
    assert!(!args.contains(secret.expose()), "{args}");
    assert!(args.contains("--read-only") && args.contains("127.0.0.1"));
    assert!(!cmd.shown().contains(secret.expose()));

    supervisor.stop(id, SHORT_GRACE);
    let lines = supervisor.take_output_lines(id);
    assert!(lines.iter().all(|line| !line.contains(secret.expose())));
}

#[test]
fn stop_all_at_quit_leaves_nothing_running() {
    let stubs = [Stub::new(), Stub::new()];
    let supervisor = Supervisor::new();
    let children = stubs.each_ref().map(|stub| {
        let plan = stub.http_plan();
        let id = supervisor
            .start(&stub.program, &command(&plan, &unique_secret()))
            .unwrap();
        (id, wait_until_answering(plan, &stub.record()))
    });
    let process: &dyn ServeProcess = &supervisor;
    process.stop_all(SHORT_GRACE);
    for (id, port) in children {
        assert!(!process.is_running(id));
        assert!(wait_until_free(port));
    }
}

/// A child started from a thread that blocks SIGTERM, as the macOS dispatch
/// queues behind the app's background executor do, still stops cleanly: the
/// child's signal mask is cleared before it runs (issue #332).
#[cfg(unix)]
#[test]
fn a_child_started_from_a_thread_that_blocks_sigterm_still_stops_cleanly() {
    let stub = Stub::new();
    let plan = stub.http_plan();
    let supervisor = std::sync::Arc::new(Supervisor::new());
    let program = stub.program.clone();
    let cmd = command(&plan, &unique_secret());
    let starter = std::sync::Arc::clone(&supervisor);
    let id = std::thread::spawn(move || {
        // SAFETY: changes only this thread's signal mask.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()),
                0
            );
        }
        starter.start(&program, &cmd).unwrap()
    })
    .join()
    .unwrap();
    wait_until_answering(plan, &stub.record());
    let exit = supervisor
        .stop(id, SHORT_GRACE)
        .expect("the child was held");
    assert_eq!(exit.code, Some(0), "{exit:?}");
    assert!(stub.clean_exit(), "the stub caught SIGTERM");
}
