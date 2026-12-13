//! Relate's `SHOW` commands (issue #35), as Relate 1.6.0 returns them: the
//! columns of each, the namespaces `SHOW DATABASES` lists with and without
//! the ontology preview, and the namespace load. An engine upgrade that
//! changes one fails here (ADR-0045).
//!
//! Each test builds its own small store in a temporary folder with the
//! embedded engine, so it runs on every platform with no fixture.

use std::path::Path;

use relate::Database;
use relatitor_core::engine::RelateEngine;
use relatitor_core::query::show::{
    self, EngineSetting, NamespaceEntry, ONTOLOGY_PREVIEW, ShowCommand,
};
use relatitor_core::result::ResultSet;
use relatitor_core::session::{
    Location, Namespace, OpenConfig, Params, RunOptions, Session, SessionKind,
};

fn build_store(path: &Path) {
    let db = Database::open(path.to_str().expect("UTF-8 path")).expect("create the store");
    let mut conn = db.connect().expect("connect");
    for statement in [
        "CREATE (:Person {id: 1, name: 'Ada'}), (:Company {name: 'Acme'})",
        "CREATE INDEX company_name FOR (c:Company) ON (c.name)",
        "CREATE CONSTRAINT person_id FOR (p:Person) REQUIRE p.id IS UNIQUE",
    ] {
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
}

/// A snapshot of a new store, with the ontology preview on or off.
fn open(preview: bool) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = dir.path().join("store");
    build_store(&path);
    let config = OpenConfig::new(SessionKind::Snapshot).with_ontology_preview(preview);
    let session = Session::open(&RelateEngine, &Location::path(&path), config).expect("open");
    (dir, session)
}

/// The app's default options (safe mode on, a timeout, a row limit), in
/// `namespace`.
fn options(namespace: Namespace) -> RunOptions {
    RunOptions {
        namespace,
        ..RunOptions::default()
    }
}

fn run(session: &Session, command: ShowCommand, namespace: Namespace) -> ResultSet {
    session
        .run(command.statement(), Params::new(), options(namespace))
        .wait()
        .unwrap_or_else(|err| panic!("{} in {namespace:?}: {err}", command.statement()))
}

fn columns(result: &ResultSet) -> Vec<&str> {
    result.columns.iter().map(|c| c.name.as_str()).collect()
}

fn names(entries: &[NamespaceEntry]) -> Vec<&str> {
    entries.iter().map(|e| e.name.as_str()).collect()
}

#[test]
fn every_show_command_runs_under_the_default_guardrails_with_these_columns() {
    let (_dir, session) = open(true);
    let expected: [(ShowCommand, &[&str]); 6] = [
        (
            ShowCommand::Databases,
            &[
                "name",
                "type",
                "aliases",
                "access",
                "address",
                "role",
                "writer",
                "requestedStatus",
                "currentStatus",
                "statusMessage",
                "default",
                "home",
                "constituents",
            ],
        ),
        (
            ShowCommand::Settings,
            &["name", "value", "isDynamic", "defaultValue", "description"],
        ),
        (
            ShowCommand::Indexes,
            &[
                "id",
                "name",
                "state",
                "populationPercent",
                "type",
                "entityType",
                "labelsOrTypes",
                "properties",
                "indexProvider",
                "owningConstraint",
                "lastRead",
                "readCount",
            ],
        ),
        (
            ShowCommand::Constraints,
            &[
                "id",
                "name",
                "type",
                "entityType",
                "labelsOrTypes",
                "properties",
                "ownedIndex",
                "propertyType",
                "enforcedLabel",
            ],
        ),
        (ShowCommand::Functions, &["name", "category", "description"]),
        (
            ShowCommand::Procedures,
            &["name", "description", "mode", "worksOnSystem"],
        ),
    ];
    for (command, want) in expected {
        let result = run(&session, command, Namespace::Data);
        assert_eq!(columns(&result), want, "{}", command.statement());
        assert!(
            !result.rows.is_empty(),
            "{} returns rows",
            command.statement()
        );
        assert!(!result.query_kind.writes(), "{} reads", command.statement());
    }
}

#[test]
fn the_ontologies_namespace_is_listed_only_with_the_preview() {
    let (_dir, with) = open(true);
    let entries = show::namespaces_from(&run(&with, ShowCommand::Databases, Namespace::Data));
    assert_eq!(names(&entries), ["neo4j", "system", "system_ontologies"]);
    assert!(entries[0].default);
    assert!(entries.iter().skip(1).all(|e| !e.default));
    assert!(entries.iter().all(|e| e.status == "online"));
    assert_eq!(
        entries.iter().map(|e| e.namespace).collect::<Vec<_>>(),
        Namespace::ALL.map(Some)
    );

    let (_dir, without) = open(false);
    let entries = show::namespaces_from(&run(&without, ShowCommand::Databases, Namespace::Data));
    assert_eq!(names(&entries), ["neo4j", "system"]);
}

#[test]
fn the_ontology_preview_has_a_setting_only_when_it_is_on() {
    let (_dir, with) = open(true);
    let settings = show::settings_from(&run(&with, ShowCommand::Settings, Namespace::Data));
    assert_eq!(settings.len(), 16);
    let preview: Vec<&EngineSetting> = settings.iter().filter(|s| s.preview).collect();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].name, ONTOLOGY_PREVIEW);
    assert_eq!(preview[0].value, "true");
    assert_eq!(preview[0].default_value, "false");

    let (_dir, without) = open(false);
    let settings = show::settings_from(&run(&without, ShowCommand::Settings, Namespace::Data));
    assert_eq!(settings.len(), 15);
    assert!(settings.iter().all(|s| !s.preview));
    assert!(!settings.iter().any(|s| s.name == ONTOLOGY_PREVIEW));
}

/// The Operate tab's headline settings (issue #232) are all ones Relate
/// 1.6.0 reports, with these values on a new store, and the preview features
/// follow the open options. The settings-only load keeps no row limit.
#[test]
fn the_headline_settings_and_preview_features_come_from_a_real_store() {
    let (_dir, with) = open(true);
    let options = RunOptions {
        safe_mode: with.safe_mode(),
        row_limit: Some(1),
        ..RunOptions::default()
    };
    let settings = show::load_settings(&with, options).wait().expect("load");
    assert_eq!(settings.len(), 16, "no row limit");
    let headline: Vec<(&str, &str, &str)> = show::headline_settings(&settings)
        .into_iter()
        .map(|(words, s)| (words, s.name.as_str(), s.value.as_str()))
        .collect();
    assert_eq!(
        headline,
        [
            ("Checkpoints", "db.checkpoint", "PERIODIC"),
            (
                "Checkpoint after time",
                "db.checkpoint.interval.time",
                "15m"
            ),
            (
                "Checkpoint after transactions",
                "db.checkpoint.interval.tx",
                "100000"
            ),
            (
                "Checkpoint after log volume",
                "db.checkpoint.interval.volume",
                "250.00MiB"
            ),
            ("Store format", "db.format", "block"),
        ],
        "every headline setting is reported"
    );
    assert_eq!(show::preview_features_on(&settings), ["ontology"]);

    let (_dir, without) = open(false);
    let settings = show::load_settings(&without, RunOptions::default())
        .wait()
        .expect("load");
    assert_eq!(settings.len(), 15);
    assert_eq!(
        show::headline_settings(&settings).len(),
        show::HEADLINE_SETTINGS.len()
    );
    assert!(show::preview_features_on(&settings).is_empty());
}

/// The acceptance check of issue #35 in the core: in the system namespace,
/// `SHOW DATABASES` returns rows.
#[test]
fn show_databases_returns_rows_in_the_system_namespace() {
    let (_dir, session) = open(true);
    let entries = show::namespaces_from(&run(&session, ShowCommand::Databases, Namespace::System));
    assert_eq!(names(&entries), ["neo4j", "system", "system_ontologies"]);
}

#[test]
fn the_load_reads_namespaces_and_settings_in_one_job() {
    let (_dir, session) = open(true);
    let options = RunOptions {
        safe_mode: session.safe_mode(),
        row_limit: Some(1),
        namespace: Namespace::System,
        ..RunOptions::default()
    };
    let (entries, settings) = show::load(&session, options).wait().expect("load");
    // No row limit: every namespace and every setting.
    assert_eq!(names(&entries), ["neo4j", "system", "system_ontologies"]);
    assert_eq!(settings.len(), 16);
    let choices = show::namespace_choices(Some(&entries), &settings);
    assert_eq!(choices.len(), 3);
    assert_eq!(choices[2].note, Some("ontology preview on"));

    let (_dir, without) = open(false);
    let (entries, settings) = show::load(&without, RunOptions::default())
        .wait()
        .expect("load");
    let choices = show::namespace_choices(Some(&entries), &settings);
    assert_eq!(
        choices.iter().map(|c| c.namespace).collect::<Vec<_>>(),
        [Namespace::Data, Namespace::System]
    );
    assert!(choices.iter().all(|c| c.note.is_none()));
}
