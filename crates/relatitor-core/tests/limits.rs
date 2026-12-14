//! Operate session limits against the pinned engine, using disposable stores.
use relatitor_core::{
    engine::RelateEngine,
    session::{LimitChoices, Location, Params, RunOptions, Session},
    settings::SettingsStore,
};

fn run(session: &Session) -> Result<(), String> {
    session
        .run(
            "MATCH (a)-[*1..3]->(b) RETURN b LIMIT 1",
            Params::new(),
            RunOptions::background(),
        )
        .wait()
        .map(|_| ())
        .map_err(|err| err.to_string())
}

#[test]
fn a_lower_bound_refuses_a_deep_query_and_a_failed_open_preserves_the_session() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["db", "db.rl"] {
        let path = dir.path().join(name);
        {
            let db = relate::Database::open(path.to_str().unwrap()).unwrap();
            db.connect()
                .unwrap()
                .query("CREATE (:Item)-[:NEXT]->(:Item)")
                .unwrap();
            db.checkpoint().unwrap();
        }
        let reader = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
        run(&reader).unwrap();
        let choices = LimitChoices::parse("128 MiB", "2", "16 MiB", "64 MiB").unwrap();
        reader.set_limits(choices).wait().unwrap();
        let limits = reader.open_limits().unwrap();
        assert_eq!(limits.traversal_depth.value, 2);
        assert_eq!(limits.graph_bytes.value, 128 << 20);
        assert_eq!(limits.expression_bytes.value, 16 << 20);
        assert_eq!(limits.workspace_bytes.value, 64 << 20);
        let reason = run(&reader).unwrap_err();
        assert!(
            reason.contains("up to 3 hops") && reason.contains("--max-traversal-depth"),
            "{reason}"
        );
        let before = reader.snapshot_time();
        let invalid = LimitChoices {
            traversal_depth: Some(0),
            ..choices
        };
        assert!(reader.set_limits(invalid).wait().is_err());
        assert_eq!(reader.snapshot_time(), before);
        assert_eq!(reader.limit_choices(), choices);
        assert_eq!(run(&reader).unwrap_err(), reason);
        reader.set_safe_mode(false).wait().unwrap();
        assert_eq!(reader.limit_choices(), choices);
        let writer = reader.enter_edit().unwrap();
        assert_eq!(writer.limit_choices(), choices);
        assert!(writer.set_limits(LimitChoices::default()).wait().is_err());
        let reader = writer.leave_edit().unwrap();
        assert_eq!(reader.limit_choices(), choices);
        reader.set_limits(LimitChoices::default()).wait().unwrap();
        assert!(!reader.safe_mode());
        run(&reader).unwrap();
    }
}

#[test]
fn blank_inherits_and_invalid_explicit_values_are_rejected() {
    assert_eq!(
        LimitChoices::parse("", " ", "", "").unwrap(),
        LimitChoices::default()
    );
    let choices = LimitChoices::parse("0", "2000", "none", "1 GB").unwrap();
    assert_eq!(choices.graph_bytes, Some(0));
    assert_eq!(choices.expression_bytes, Some(0));
    assert_eq!(choices.workspace_bytes, Some(1_000_000_000));
    assert!(LimitChoices::parse("", "2001", "", "").is_err());
    assert!(LimitChoices::parse("", "", "", "0").is_err());
    assert!(LimitChoices::parse("", "", "12K", "").is_err());
    assert!(LimitChoices::parse("invalid", "", "", "").is_err());
}

#[test]
fn defaults_survive_a_settings_round_trip_without_limiting_settings_itself() {
    let folder = tempfile::tempdir().unwrap();
    let values = LimitChoices::parse("1", "2", "0", "1024").unwrap();
    {
        let settings = SettingsStore::at(folder.path());
        settings.update_app(|app| app.default_limits = values);
        settings.flush().unwrap();
    }
    let reopened = SettingsStore::at(folder.path());
    assert_eq!(reopened.load_app().default_limits, values);
    assert!(reopened.notice().is_none());
}
