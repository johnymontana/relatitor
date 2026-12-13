//! A stand-in for the `relate` CLI, for tests/cli.rs. It needs no real `relate`.
//!
//! The test copies this binary into a temporary folder as `relate` (`relate.exe` on
//! Windows) and writes `stub.json` next to it:
//!
//! ```json
//! {"version": "1.6.0", "mode": "record", "record": "/path/to/record.json"}
//! ```
//!
//! - `--version` prints the version JSON `relate --version --json` prints, or text
//!   that is not JSON when the mode is `garbled`.
//! - `record` writes its arguments and the `NEO4J_*` variables it was given to the
//!   record file, then echoes the password to standard output and error on purpose,
//!   so the test can check the runner redacts it.
//! - `fail` echoes the password to standard error and exits with code 3.
//! - `serve` prints a line with the password, then writes a counter to `heartbeat`
//!   next to itself every 50 ms until it is stopped.
//!
//! Std and serde_json only. It opens no socket (ADR-0040).

use std::path::PathBuf;
use std::time::Duration;

const VARIABLES: [&str; 5] = [
    "NEO4J_URI",
    "NEO4J_USERNAME",
    "NEO4J_PASSWORD",
    "NEO4J_DATABASE",
    "NEO4J_USER",
];

fn main() {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
        .expect("the stub's folder");
    let config: serde_json::Value = std::fs::read_to_string(dir.join("stub.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let text = |key: &str| config[key].as_str().unwrap_or_default().to_owned();
    let mode = text("mode");
    let args: Vec<String> = std::env::args().skip(1).collect();
    let password = std::env::var("NEO4J_PASSWORD").unwrap_or_default();

    if args.iter().any(|arg| arg == "--version") {
        if mode == "garbled" {
            println!("relate, a version that is not JSON");
        } else {
            let version = serde_json::json!({
                "name": "relate",
                "version": text("version"),
                "os": std::env::consts::OS,
                "arch": std::env::consts::ARCH,
                "license": "Apache-2.0",
            });
            println!("{version}");
        }
        return;
    }

    match mode.as_str() {
        "record" => {
            let env: serde_json::Map<String, serde_json::Value> = VARIABLES
                .iter()
                .map(|name| {
                    let value = std::env::var(name)
                        .map(serde_json::Value::String)
                        .unwrap_or(serde_json::Value::Null);
                    ((*name).to_owned(), value)
                })
                .collect();
            let record = serde_json::json!({ "args": args, "env": env });
            std::fs::write(text("record"), record.to_string()).expect("the record file");
            println!("{}", serde_json::json!({ "echo": password }));
            eprintln!("stub: the password is {password}");
        }
        "fail" => {
            eprintln!("stub: failing with password {password}");
            std::process::exit(3);
        }
        "serve" => {
            println!("stub: serving with password {password}");
            let heartbeat = dir.join("heartbeat");
            let mut count: u64 = 0;
            loop {
                count += 1;
                let _ = std::fs::write(&heartbeat, count.to_string());
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        other => {
            eprintln!("stub: unknown mode {other:?}");
            std::process::exit(2);
        }
    }
}
