use relatitor_core::{
    cli::{CliCommand, CliError, CliOutput, CliRunner, CliStatus, SystemCli},
    operate::sync::{Login, Pull, PushPlan},
    settings::{MemorySecrets, SecretValue, Secrets},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

fn login(uri: &str) -> Login {
    Login::new(
        "Test",
        uri,
        "neo4j",
        "neo4j",
        false,
        SecretValue::new("local-test-marker"),
    )
    .unwrap()
}

#[test]
fn credentials_are_separated_and_http_is_opt_in() {
    let mut l = Login::new(
        "Test",
        "https://alice:a%40secret@example.org",
        "ignored",
        "",
        false,
        SecretValue::new(""),
    )
    .unwrap();
    assert_eq!(l.connection().uri(), "https://example.org");
    assert_eq!(l.connection().username(), "alice");
    assert!(!format!("{l:?}").contains("secret"));
    let keys = MemorySecrets::new();
    l.save(&keys).unwrap();
    assert_eq!(l.connection().password(&keys).unwrap().expose(), "a@secret");
    let key = l.connection().key();
    assert!(!key.account().contains("alice"));
    l.connection().forget(&keys).unwrap();
    assert_eq!(keys.get(key).unwrap(), None);
    for uri in [
        "http://example.org",
        "https://example.org/?password=x",
        "file:///tmp/file",
        "https://example.org/path",
        "neo4j://example.org",
    ] {
        assert!(Login::new("Test", uri, "neo4j", "", false, SecretValue::new("value")).is_err());
    }
    assert!(
        Login::new(
            "Test",
            "http://example.org",
            "neo4j",
            "",
            true,
            SecretValue::new("value")
        )
        .unwrap()
        .connection()
        .plain()
    );
    assert!(
        !login("neo4j+s://demo.databases.neo4j.io")
            .connection()
            .plain()
    );
}

#[derive(Default)]
struct Recorder(Mutex<Vec<CliCommand>>);
impl CliRunner for Recorder {
    fn status(&self) -> CliStatus {
        CliStatus::Ready {
            program: "test-relate".into(),
            version: "1.6.0".into(),
        }
    }
    fn run(&self, cmd: &CliCommand, _: Duration) -> Result<CliOutput, CliError> {
        self.0.lock().unwrap().push(cmd.clone());
        let dry = cmd.arguments().iter().any(|a| a == "--dry-run");
        Ok(CliOutput{code:Some(0),stdout:serde_json::json!({"dryRun":dry,"statementsSent":if dry{0}else{1},"rowsSent":if dry{0}else{3},"entities":[{"entity":"Person","kind":"node","total":3,"mergeKey":["id"],"statement":"MERGE","batches":1,"skipped":{"unkeyed":0}}]}).to_string(),stderr:String::new()})
    }
}
fn basic() -> Option<PathBuf> {
    let db = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/basic");
    if db.is_dir() {
        Some(db)
    } else {
        assert!(std::env::var_os("RELATITOR_REQUIRE_FIXTURES").is_none());
        None
    }
}
#[test]
fn plan_is_local_and_the_only_push_command_follows_confirmation() {
    let Some(db) = basic() else { return };
    let runner = Recorder::default();
    let plan = PushPlan::review(&db, login("https://example.org"), &runner).unwrap();
    assert_eq!(plan.preview().entities[0].merge_key, ["id"]);
    assert!(!plan.command().contains("local-test-marker"));
    assert!(!format!("{plan:?}").contains("local-test-marker"));
    {
        let calls = runner.0.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].arguments().iter().any(|a| a == "--dry-run"));
        assert!(
            calls[0]
                .child_env()
                .set_names()
                .any(|s| s == "NEO4J_PASSWORD")
        );
    }
    let report = plan.confirm(&runner).unwrap();
    assert_eq!(report.rows_sent, 3);
    let calls = runner.0.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(!calls[1].arguments().iter().any(|a| a == "--dry-run"));
    assert_eq!(
        &calls[0].arguments()[..calls[1].arguments().len()],
        calls[1].arguments()
    );
}
#[test]
fn real_dry_run_never_contacts_the_endpoint() {
    let cli = SystemCli::find();
    if !cli.status().is_ready() {
        eprintln!("Matching CLI unavailable.");
        return;
    }
    let Some(db) = basic() else { return };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    server.set_nonblocking(true).unwrap();
    let plan = PushPlan::review(
        &db,
        login(&format!("http://{}", server.local_addr().unwrap())),
        &cli,
    )
    .unwrap();
    assert!(plan.preview().dry_run);
    assert!(!plan.preview().entities.is_empty());
    assert_eq!(plan.preview().statements_sent, 0);
    assert_eq!(
        server.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn pull_from_a_loopback_query_api_publishes_a_verified_bundle() {
    let cli = SystemCli::find();
    if !cli.status().is_ready() {
        eprintln!("Matching CLI unavailable.");
        return;
    }
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = server.local_addr().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let target = tmp.path().join("pulled.rl");
    let plan = Pull {
        target: target.clone(),
        labels: vec!["Person".into()],
        limit: Some(2),
    }
    .prepare(login(&format!("http://{addr}")), &cli)
    .unwrap();
    assert!(!target.exists());
    assert!(!plan.command().contains("local-test-marker"));
    let worker = std::thread::spawn(move || {
        server.set_nonblocking(true).unwrap();
        let started = Instant::now();
        for i in 0..3 {
            let mut stream = loop {
                if let Ok((s, _)) = server.accept() {
                    break s;
                }
                assert!(started.elapsed() < Duration::from_secs(20));
                std::thread::sleep(Duration::from_millis(5));
            };
            stream
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut input = BufReader::new(&stream);
            let mut len = 0;
            loop {
                let mut line = String::new();
                assert!(input.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse::<usize>().unwrap()
                }
            }
            let mut body = vec![0; len];
            input.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let (format, reply) = if i == 0 {
                assert!(request["statement"].as_str().unwrap().contains("$labels"));
                assert!(request["parameters"].get("labels").is_some());
                (
                    "application/vnd.neo4j.query",
                    serde_json::json!({"data":{"fields":["n","r","m"],"values":[[{"$type":"Node","_value":{"_element_id":"A","_labels":["Person"],"_properties":{"name":{"$type":"String","_value":"A"}}}},{"$type":"Null","_value":null},{"$type":"Null","_value":null}]]},"bookmarks":[]}),
                )
            } else {
                (
                    "application/json",
                    serde_json::json!({"data":{"fields":[],"values":[]},"bookmarks":[]}),
                )
            };
            let text = reply.to_string();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {format}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",text.len()).unwrap();
        }
    });
    let counts = plan.confirm(&cli).unwrap();
    worker.join().unwrap();
    assert!(target.is_file());
    assert_eq!(counts.nodes, 1);
    assert_eq!(counts.relationships, 0);
    assert!(
        Pull {
            target,
            labels: Vec::new(),
            limit: None
        }
        .prepare(login("https://example.org"), &cli)
        .is_err()
    );
}

#[test]
fn only_connection_metadata_round_trips_through_settings() {
    use relatitor_core::settings::SettingsStore;
    let dir = tempfile::tempdir().unwrap();
    let keys = MemorySecrets::new();
    let mut saved = login("https://example.org");
    saved.save(&keys).unwrap();
    let session = login("http://localhost:7474");
    let expected = vec![saved.connection().clone(), session.connection().clone()];
    {
        let store = SettingsStore::at(dir.path());
        store.update_app(|app| app.connections = expected.clone());
        store.flush().unwrap();
    }
    let store = SettingsStore::at(dir.path());
    let loaded = store.load_app().connections;
    assert_eq!(loaded, expected);
    assert_eq!(
        loaded[0].password(&keys).unwrap().expose(),
        "local-test-marker"
    );
    assert!(loaded[1].password(&keys).is_err());
    let bytes = std::fs::read(dir.path().join("settings.rl")).unwrap();
    let marker = b"local-test-marker";
    assert!(!bytes.windows(marker.len()).any(|w| w == marker));
    loaded[0].forget(&keys).unwrap();
    store.update_app(|app| {
        app.connections.remove(0);
    });
    store.flush().unwrap();
    assert_eq!(
        SettingsStore::at(dir.path()).load_app().connections,
        vec![loaded[1].clone()]
    );
}

#[test]
fn aura_download_is_read_once_without_recording_its_path() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("download-credentials.txt");
    std::fs::write(&file,"# only data\nNEO4J_URI=neo4j+s://test.example.org\nNEO4J_USERNAME=neo4j\nNEO4J_PASSWORD='secret=test'\nNEO4J_DATABASE=graph\nAURA_INSTANCENAME=Pets\n").unwrap();
    let mut login = Login::from_download(&file).unwrap();
    assert!(!format!("{login:?}").contains("secret=test"));
    assert!(!format!("{login:?}").contains("download-credentials"));
    let keys = MemorySecrets::new();
    login.save(&keys).unwrap();
    assert_eq!(
        login.connection().password(&keys).unwrap().expose(),
        "secret=test"
    );
    assert_eq!(login.connection().name(), "Pets");
    assert_eq!(login.connection().database(), Some("graph"));
    assert!(file.exists());
}
