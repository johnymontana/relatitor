use std::net::TcpListener;
use std::path::PathBuf;

use super::*;
use crate::cli::REDACTED;
use crate::engine::ENGINE_VERSION;

fn plan_with(http: Option<u16>, bolt: Option<u16>, mcp: Option<u16>) -> ServePlan {
    ServePlan {
        bolt,
        http,
        mcp,
        ..ServePlan::new("/data/movies")
    }
}

#[test]
fn unauthenticated_serving_beyond_loopback_is_refused() {
    // Acceptance: nothing is bound, the plan is refused before it starts.
    let plan = plan_with(None, Some(7687), None);
    for host in ["0.0.0.0", "192.168.1.5", "::", "example.org"] {
        let refused = validate(&plan, host, &ServeAuth::None);
        match host {
            "example.org" => assert!(matches!(refused, Err(ServeError::BadHost { .. }))),
            _ => assert_eq!(
                refused,
                Err(ServeError::UnauthenticatedBeyondLoopback {
                    host: host.to_owned()
                }),
                "{host}"
            ),
        }
    }
    let words = validate(&plan, "0.0.0.0", &ServeAuth::None)
        .unwrap_err()
        .to_string();
    assert!(
        words.contains("refused") && words.contains("127.0.0.1"),
        "{words}"
    );
}

#[test]
fn any_host_but_loopback_is_not_offered_even_with_a_credential() {
    let plan = plan_with(Some(7474), None, None);
    assert_eq!(
        validate(&plan, "192.168.1.5", &ServeAuth::Credential),
        Err(ServeError::NotLoopback {
            host: "192.168.1.5".to_owned()
        })
    );
    for host in ["127.0.0.1", "localhost", "::1", "[::1]", "127.0.0.2"] {
        assert_eq!(
            validate(&plan, host, &ServeAuth::Credential),
            Ok(()),
            "{host}"
        );
    }
    // Unauthenticated on loopback is not refused by validation; the panel
    // never offers it.
    assert_eq!(validate(&plan, "127.0.0.1", &ServeAuth::None), Ok(()));
}

#[test]
fn surfaces_and_ports_are_checked() {
    let host = ServeHost::Loopback.address();
    let auth = ServeAuth::Credential;
    assert_eq!(
        validate(&plan_with(None, None, None), host, &auth),
        Err(ServeError::NoSurface)
    );
    assert_eq!(
        validate(&plan_with(Some(80), None, None), host, &auth),
        Err(ServeError::PortOutOfRange {
            surface: Surface::Http,
            port: 80
        })
    );
    assert!(matches!(
        validate(&plan_with(Some(0), None, None), host, &auth),
        Err(ServeError::PortOutOfRange { port: 0, .. })
    ));
    assert_eq!(
        validate(&plan_with(Some(7474), Some(9000), Some(7474)), host, &auth),
        Err(ServeError::PortsClash {
            first: Surface::Http,
            second: Surface::Mcp,
            port: 7474
        })
    );
    assert_eq!(
        validate(&plan_with(Some(1024), Some(65535), None), host, &auth),
        Ok(())
    );
}

#[test]
fn read_write_needs_a_directory_store() {
    let mut plan = plan_with(Some(7474), None, None);
    plan.mode = ServeMode::ReadWrite;
    assert_eq!(validate(&plan, "127.0.0.1", &ServeAuth::Credential), Ok(()));
    plan.database = PathBuf::from("/data/movies.rl");
    assert_eq!(
        validate(&plan, "127.0.0.1", &ServeAuth::Credential),
        Err(ServeError::ReadWriteNeedsDirectory)
    );
    plan.mode = ServeMode::ReadOnly;
    assert_eq!(validate(&plan, "127.0.0.1", &ServeAuth::Credential), Ok(()));
}

#[test]
fn the_command_has_each_value_as_its_own_argument() {
    let mut plan = plan_with(Some(7474), Some(7687), Some(7475));
    plan.database = PathBuf::from("/data/my movies");
    let command = command(&plan, &SecretValue::new("s3cret-value"));
    let args: Vec<String> = command
        .arguments()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        args,
        [
            "serve",
            "--database",
            "/data/my movies",
            "--host",
            "127.0.0.1",
            "--bolt",
            "7687",
            "--http",
            "7474",
            "--mcp",
            "7475",
            "--read-only",
        ]
    );
    plan.mode = ServeMode::ReadWrite;
    let rw = super::command(&plan, &SecretValue::new("s3cret-value"));
    assert!(!rw.arguments().iter().any(|a| a == "--read-only"));
}

#[test]
fn the_credential_is_in_the_environment_only() {
    let secret = "s3cret-value-xyz";
    let plan = plan_with(Some(7474), None, None);
    let command = command(&plan, &SecretValue::new(secret));
    assert!(
        !command
            .arguments()
            .iter()
            .any(|a| a.to_string_lossy().contains(secret)),
        "the secret is in no argument"
    );
    assert!(
        !command.arguments().iter().any(|a| a == "--auth"),
        "never --auth"
    );
    let shown = command.shown();
    assert_eq!(
        shown,
        "RELATE_AUTH=<secret> relate serve --database /data/movies --host 127.0.0.1 \
         --http 7474 --read-only"
    );
    assert!(!shown.contains(secret));
    assert!(!format!("{command:?}").contains(secret));
    assert_eq!(
        command.child_env().set_names().collect::<Vec<_>>(),
        [AUTH_VARIABLE]
    );
    assert_eq!(
        command.redact(&format!("auth relatitor:{secret} ok")),
        format!("auth {REDACTED} ok")
    );
    assert_eq!(
        command.redact(&format!("token {secret}.")),
        format!("token {REDACTED}.")
    );
}

#[test]
fn surfaces_read_from_their_words() {
    assert_eq!(Surface::from_word("HTTP"), Some(Surface::Http));
    assert_eq!(Surface::from_word(" bolt "), Some(Surface::Bolt));
    assert_eq!(Surface::from_word("mcp"), Some(Surface::Mcp));
    assert_eq!(Surface::from_word("grpc"), None);
}

#[test]
fn ports_words_name_each_surface() {
    let plan = plan_with(Some(7474), Some(7687), None);
    assert_eq!(plan.ports_words(), "Bolt 7687, HTTP 7474");
    assert_eq!(plan.probe_addresses().len(), 2);
}

#[test]
fn a_taken_port_is_not_free_and_is_skipped() {
    let listener = TcpListener::bind((LOOPBACK, 0)).unwrap();
    let taken = listener.local_addr().unwrap().port();
    assert!(!port_is_free(taken));
    assert!(!port_is_free(0));
    let next = next_free_port(taken, &[]);
    assert_ne!(next, taken);
    assert!(port_is_free(next));
    let after = next_free_port(next, &[next]);
    assert_ne!(after, next);
}

#[test]
fn suggested_ports_are_distinct_and_from_the_defaults() {
    let ports = suggested_ports();
    assert_eq!(ports.map(|(s, _)| s), Surface::ALL);
    for (surface, port) in ports {
        assert!(port >= surface.default_port(), "{surface:?} {port}");
    }
    assert_ne!(ports[0].1, ports[1].1);
    assert_ne!(ports[1].1, ports[2].1);
    assert_ne!(ports[0].1, ports[2].1);
}

#[test]
fn the_probe_finds_a_listener_and_not_a_closed_port() {
    let listener = TcpListener::bind((LOOPBACK, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let plan = plan_with(Some(port), None, None);
    assert!(all_answer(&plan, PROBE_TIMEOUT));
    drop(listener);
    assert!(!all_answer(&plan, PROBE_TIMEOUT));
}

#[test]
fn the_cli_offer_follows_its_status() {
    let program = PathBuf::from("/usr/local/bin/relate");
    assert_eq!(
        cli_offer(&CliStatus::Ready {
            program: program.clone(),
            version: ENGINE_VERSION.to_owned()
        }),
        CliOffer::Both
    );
    let mismatch = CliStatus::Mismatch {
        program: program.clone(),
        found: "9.9.9".to_owned(),
        expected: ENGINE_VERSION,
    };
    assert_eq!(cli_offer(&mismatch), CliOffer::ReadOnlyOnly);
    assert_eq!(cli_program(&mismatch), Some(program.as_path()));
    assert_eq!(cli_offer(&CliStatus::Missing), CliOffer::Nothing);
    assert_eq!(cli_program(&CliStatus::Missing), None);
    assert_eq!(
        cli_offer(&CliStatus::Unreadable {
            program,
            reason: "no".to_owned()
        }),
        CliOffer::Nothing
    );
}

#[test]
fn exits_and_failures_read_in_words() {
    let code = ExitInfo {
        code: Some(1),
        signal: None,
    };
    let signal = ExitInfo {
        code: None,
        signal: Some(15),
    };
    assert_eq!(exit_words(Some(&code)), "exited with code 1");
    assert_eq!(exit_words(Some(&signal)), "ended by signal 15");
    assert_eq!(exit_words(None), "ended");
    let read = unexpected_exit(Some(&code), ServeMode::ReadOnly);
    assert!(read.contains("exited with code 1"));
    assert!(read.contains("ports"));
    assert!(!read.contains("writer lease"));
    assert!(unexpected_exit(Some(&code), ServeMode::ReadWrite).contains("writer lease"));
    assert!(unexpected_exit(Some(&signal), ServeMode::ReadWrite).contains("signal 15"));
    assert!(!unexpected_exit(None, ServeMode::ReadWrite).contains("writer lease"));
}

#[test]
fn the_short_tail_folds_hints_before_counting_lines() {
    let log = [
        "serve: opened the store read-only",
        "HTTP listening on 127.0.0.1:7474",
        "hint: report failing or confusing commands before moving on",
        "    draft one sentence each for --expected and --observed",
        "    relate agent-feedback --command serve",
        "Error: address already in use",
        "hint: another hint",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(
        short_log(&log, 2),
        [
            "HTTP listening on 127.0.0.1:7474",
            "Error: address already in use"
        ]
    );
}

#[test]
fn snippets_carry_the_placeholder_and_the_ports() {
    let plan = plan_with(Some(7474), Some(7687), Some(7475));
    let s = snippets(&plan, "movies");
    assert_eq!(s.bolt_uri.as_deref(), Some("bolt://127.0.0.1:7687"));
    assert_eq!(
        s.http_endpoint.as_deref(),
        Some("http://127.0.0.1:7474/db/neo4j/query/v2")
    );
    assert_eq!(
        s.browser_url.as_deref(),
        Some("https://browser.neo4j.io/?connectURL=bolt://relatitor@127.0.0.1:7687")
    );
    let python = s.python.as_deref().unwrap();
    assert!(python.contains("GraphDatabase.driver(\"bolt://127.0.0.1:7687\""));
    assert!(python.contains("auth=(\"relatitor\", \"<credential>\")"));
    assert!(
        s.http_curl
            .as_deref()
            .unwrap()
            .contains("relatitor:<credential>")
    );
    let mcp: serde_json::Value = serde_json::from_str(s.mcp_http.as_deref().unwrap()).unwrap();
    assert_eq!(mcp["mcpServers"]["movies"]["url"], "http://127.0.0.1:7475");
    let stdio: serde_json::Value = serde_json::from_str(&s.mcp_stdio).unwrap();
    assert_eq!(
        stdio["mcpServers"]["movies"]["args"],
        serde_json::json!([
            "serve",
            "--database",
            "/data/movies",
            "--mcp",
            "stdio",
            "--read-only"
        ])
    );
    assert_eq!(s.entries().len(), 7);
}

#[test]
fn snippets_leave_out_surfaces_that_are_off() {
    let plan = plan_with(Some(7474), None, None);
    let s = snippets(&plan, "a \"quoted\" name");
    assert!(s.bolt_uri.is_none() && s.python.is_none() && s.browser_url.is_none());
    assert!(s.mcp_http.is_none());
    assert!(s.http_endpoint.is_some());
    // The name is escaped, so the JSON still reads.
    let stdio: serde_json::Value = serde_json::from_str(&s.mcp_stdio).unwrap();
    assert!(stdio["mcpServers"]["a \"quoted\" name"].is_object());
    let titles: Vec<&str> = s.entries().into_iter().map(|(t, _)| t).collect();
    assert_eq!(
        titles,
        ["HTTP Query API", "HTTP with curl", "MCP host (stdio)"]
    );
}
