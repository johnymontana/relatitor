//! Never open a real user's store. The CLI check runs only on request,
//! using a temporary copy and a fresh credential passed in RELATE_AUTH.

use super::*;
use crate::cli::{SHORT_GRACE, Supervisor};
use crate::serve::{self, ServeMode, ServePlan};
use serde_json::{Value as Json, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Instant;

fn request(listener: &TcpListener, response: &str, status: &str) -> Json {
    if !status.starts_with('2') {
        return message(listener, "POST /db/neo4j/query/v2/tx", response, status);
    }
    let begin = message(
        listener,
        "POST /db/neo4j/query/v2/tx",
        r#"{"transaction":{"id":"tx-1"}}"#,
        "201 Created",
    );
    assert!(begin.get("statement").is_none());
    let data = message(
        listener,
        "POST /db/neo4j/query/v2/tx/tx-1",
        response,
        status,
    );
    message(
        listener,
        "DELETE /db/neo4j/query/v2/tx/tx-1",
        "{}",
        "202 Accepted",
    );
    data
}

fn message(listener: &TcpListener, path: &str, response: &str, status: &str) -> Json {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(&mut stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(line, format!("{path} HTTP/1.1\r\n"));
    let mut len = 0;
    let mut typed = false;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                len = value.trim().parse().unwrap();
            }
            if name.eq_ignore_ascii_case("content-type") {
                typed = value.trim() == "application/vnd.neo4j.query";
            }
        }
    }
    assert!(typed);
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).unwrap();
    let data: Json = if path.starts_with("DELETE") {
        assert!(body.is_empty());
        Json::Null
    } else {
        let data: Json = serde_json::from_slice(&body).unwrap();
        assert_eq!(data["accessMode"], "READ");
        assert!(data["maxExecutionTime"].as_u64().unwrap() > 0);
        data
    };
    write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/vnd.neo4j.query\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",response.len()).unwrap();
    data
}

fn local() -> (RemoteEngine, TcpListener) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let engine = RemoteEngine::new(
        listener.local_addr().unwrap().port().try_into().unwrap(),
        None,
    );
    (engine, listener)
}

const READY: &str =
    r#"{"data":{"fields":["ready"],"values":[[{"$type":"Integer","_value":"1"}]]}}"#;

#[test]
fn reads_only_with_parameters_limits_and_no_local_fallback() {
    let (engine, listener) = local();
    let server = std::thread::spawn(move || {
        request(&listener, READY, "200 OK");
        let sent = request(
            &listener,
            r#"{"data":{"fields":["s"],"values":[[{"$type":"String","_value":"a"}],[{"$type":"String","_value":"b"}]]}}"#,
            "200 OK",
        );
        assert_eq!(sent["statement"], "RETURN $name AS s");
        assert_eq!(
            sent["parameters"]["name"],
            json!({"$type":"String","_value":"O'Brien"})
        );
    });
    let session = engine.connect(false).unwrap();
    assert_eq!(session.kind(), SessionKind::Remote);
    assert_eq!(session.store().form, StoreForm::Remote);
    assert!(session.store().location.as_path().is_none());
    let refused = session.enter_edit().unwrap_err();
    assert!(refused.reason.to_string().contains("local database"));
    let session = refused.reader.unwrap();
    let options = RunOptions {
        row_limit: Some(1),
        safe_mode: Some(false),
        ..Default::default()
    };
    for statement in ["CREATE (:No)", "PROFILE CREATE (:No)", "MATCH (n) DELETE n"] {
        assert!(matches!(
            session.run(statement, Params::new(), options).wait(),
            Err(SessionError::Rejected {
                reason: Rejection::ReadOnly,
                ..
            })
        ));
    }
    let result = session
        .run(
            "RETURN $name AS s",
            Params::from([("name".into(), Value::String("O'Brien".into()))]),
            options,
        )
        .wait()
        .unwrap();
    assert_eq!(result.rows, [[Value::String("a".into())]]);
    assert_eq!(result.total_rows, 2);
    assert!(result.truncated);
    server.join().unwrap();
    let err = session
        .run("RETURN 1", Params::new(), options)
        .wait()
        .unwrap_err();
    assert!(err.to_string().contains("endpoint is unavailable"));
}

#[test]
fn redirects_and_credentials_are_never_echoed() {
    for status in ["401 Unauthorized", "307 Temporary Redirect"] {
        let (mut engine, listener) = local();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let status = format!("{status}\r\nLocation: http://127.0.0.1:{port}/elsewhere");
            request(&listener, "not-for-display", &status);
        });
        engine.credential = Some(SecretValue::new("test:not-for-display"));
        let err = engine.connect(true).unwrap_err();
        assert!(!err.to_string().contains("not-for-display"));
        assert!(matches!(
            err,
            SessionError::Unsupported { .. } | SessionError::Engine { .. }
        ));
        server.join().unwrap();
    }
}

#[test]
fn cancellation_drops_the_outstanding_request() {
    let (engine, listener) = local();
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        request(&listener, READY, "200 OK");
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        tx.send(()).unwrap();
        let mut buf = Vec::new();
        let _ = stream.read_to_end(&mut buf);
    });
    let session = engine.connect(true).unwrap();
    let pending = session.run("RETURN 1", Params::new(), RunOptions::default());
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    pending.cancel_token().cancel();
    assert_eq!(pending.wait().unwrap_err(), SessionError::Cancelled);
    server.join().unwrap();
}

#[test]
#[ignore = "requires Relate 1.6.0 and built fixtures"]
fn real_http_sessions_preserve_types_against_a_separate_writer() {
    let status = serve::find_and_check();
    assert!(status.is_ready(), "{}", status.message());
    let program = serve::cli_program(&status).unwrap();
    for (name, queries) in [
        (
            "typed",
            vec![
                "MATCH p=(e:Event)-[r]->(n:Place) RETURN e.on,e.startsAt,n.location,e,r,n,p ORDER BY e.id LIMIT 3",
                "RETURN true, null, [1,2], {a:1}, time('13:45Z'), localtime('11:30'), localdatetime('2024-03-05T12:30'), duration('P2DT1S'), uuid('67e55044-10b1-426f-9247-bb680e5fe0c8')",
            ],
        ),
        ("vectors", vec!["MATCH (n) RETURN n ORDER BY id(n) LIMIT 8"]),
        (
            "basic",
            vec!["MATCH (p:Person) RETURN p ORDER BY id(p) LIMIT 4"],
        ),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let copy = scratch.path().join("copy.rl");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../fixtures/out/{name}.rl"));
        std::fs::copy(source, &copy).unwrap();
        let local = Session::open_snapshot(&RelateEngine, &Location::path(&copy)).unwrap();
        let expected: Vec<_> = queries
            .iter()
            .map(|q| {
                local
                    .run(*q, Params::new(), RunOptions::default())
                    .wait()
                    .unwrap()
            })
            .collect();
        drop(local);
        let port = TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let plan = ServePlan {
            http: Some(port),
            mode: ServeMode::ReadWrite,
            ..ServePlan::new(&copy)
        };
        let token = serve::generate_credential();
        let secret = SecretValue::new(format!("{}:{}", serve::SERVE_USER, token.expose()));
        let child = Supervisor::new();
        let id = child
            .start(program, &serve::command(&plan, &token))
            .unwrap();
        let start = Instant::now();
        while !serve::all_answer(&plan, serve::PROBE_TIMEOUT) {
            assert!(start.elapsed() < Duration::from_secs(10) && child.is_running(id));
            std::thread::sleep(Duration::from_millis(25));
        }
        let port = NonZeroU16::new(port).unwrap();
        assert!(matches!(
            Session::open_snapshot(&RelateEngine, &Location::path(&copy)),
            Err(SessionError::Locked { .. })
        ));
        let engine = RemoteEngine::new(port, Some(secret.clone()));
        let session = engine.connect(true).unwrap();
        for (statement, want) in queries.iter().zip(expected) {
            let actual = session
                .run(*statement, Params::new(), RunOptions::default())
                .wait()
                .unwrap();
            assert_eq!(actual.rows, want.rows, "{statement}");
            assert_eq!(actual.columns, want.columns, "{statement}");
        }
        if name == "typed" {
            let params = Params::from([(
                "input".into(),
                Value::Map(
                    [
                        (
                            "when".to_string(),
                            crate::query::parse_param(
                                crate::query::ParamKind::Datetime,
                                "2024-04-02T10:30:00+02:00",
                            )
                            .unwrap(),
                        ),
                        (
                            "members".into(),
                            Value::List(vec![Value::Integer(10), Value::String("Pat".into())]),
                        ),
                        (
                            "where".into(),
                            Value::Point(crate::result::Point {
                                srid: 4326,
                                x: -4.7,
                                y: 44.8,
                                z: None,
                            }),
                        ),
                        (
                            "embedding".into(),
                            Value::Vector(crate::result::Vector::float32(&[1.0, 2.0, 3.5])),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                ),
            )]);
            let out = session
                .run("RETURN $input", params.clone(), RunOptions::default())
                .wait()
                .unwrap();
            assert_eq!(out.rows[0][0], params["input"]);
        }
        let plan = session
            .explain("MATCH (p:Unknown) RETURN p LIMIT 1", Params::new())
            .wait()
            .unwrap();
        assert!(!plan.plan.root.children.is_empty());
        assert!(!plan.notifications.is_empty());
        // Test the HTTP READ gate independently from the local classifier
        // on this throwaway writer. No customer database is involved.
        let http = http::Connection::new(port, Some(secret)).unwrap();
        let err = http
            .query(
                "CREATE (:Refused)",
                &Params::new(),
                Duration::from_secs(3),
                &CancelToken::new(),
            )
            .unwrap_err();
        assert!(matches!(err, SessionError::Rejected { .. }), "{err}");
        let counts = session
            .run(
                "MATCH (r:Refused) RETURN count(r)",
                Params::new(),
                RunOptions::default(),
            )
            .wait()
            .unwrap();
        assert_eq!(counts.rows, [[Value::Integer(0)]]);
        child.stop(id, SHORT_GRACE);
        assert!(
            session
                .run("RETURN 1", Params::new(), RunOptions::default())
                .wait()
                .is_err()
        );
    }
}
