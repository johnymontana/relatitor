//! The settings schema version and the migration chain.
//!
//! A store carries its version on its one `SettingsSchema` node. A store with
//! no such node, such as a new one, is at version 0. Step `i` of
//! [`MIGRATIONS`] takes a store from version `i` to `i + 1`; the steps a store
//! needs and the new version are written in one transaction, so a store is
//! never left half migrated. A store above [`SCHEMA_VERSION`] was written by a
//! newer app and is left untouched.

use super::model::{self, Statement};

/// The settings schema version this build reads and writes.
pub const SCHEMA_VERSION: u64 = MIGRATIONS.len() as u64;

/// One migration step: the statements that take a store up one version.
pub(super) type Step = fn() -> Vec<Statement>;

/// The chain, oldest first.
pub(super) const MIGRATIONS: &[Step] = &[
    to_version_1,
    to_version_2,
    to_version_3,
    to_version_4,
    to_version_5,
    to_version_6,
    to_version_7,
    to_version_8,
    to_version_9,
    to_version_10,
    to_version_11,
    to_version_12,
    to_version_13,
    to_version_14,
];

/// Version 0 to 1: the first shape of the settings graph. A store at version
/// 0 is new or empty, so there is nothing to change; the version is set.
fn to_version_1() -> Vec<Statement> {
    Vec::new()
}

/// Version 1 to 2 (issue #30): `LabelStyle` nodes gain the optional `size`
/// and `neutral`, and `RelationshipStyle` nodes the optional `width`. A store
/// at version 1 has none of them, and an absent property reads as its
/// default, so nothing changes; the version is set. The new version means a
/// build that knows only version 1 leaves the store alone rather than saving
/// over the new properties.
fn to_version_2() -> Vec<Statement> {
    Vec::new()
}

/// Version 2 to 3 (issue #276): `Database` nodes gain a `QueryGuardrails`
/// node by `HAS_GUARDRAILS`, the guardrail pills last chosen for that
/// database. A store at version 2 has none, and a database with none starts
/// from the defaults, so nothing changes; the version is set. The new version
/// keeps a build that knows only version 2 from saving over them.
fn to_version_3() -> Vec<Statement> {
    Vec::new()
}

/// Version 3 to 4 (issue #321): the properties of `QueryGuardrails` each
/// become optional. A pill is stored once it is changed for that database,
/// and an absent one follows the defaults. A store at version 3 holds all
/// three for every database it saved guardrails for, and which of them were
/// chosen is not known: they are read as chosen, so those databases keep
/// what they showed, and nothing changes; the version is set. The new version
/// keeps a build that knows only version 3, which reads a node missing a
/// pill as nothing saved and would write all three back, from saving over it.
fn to_version_4() -> Vec<Statement> {
    Vec::new()
}

/// Version 4 to 5 (issue #54): the library of saved queries, top-level
/// `LibraryQuery` nodes with their `SavedParameter` nodes by `HAS_PARAMETER`,
/// and an optional `description` on `SavedQuery` and `LibraryQuery` nodes. A
/// store at version 4 has no library, which reads as empty, and no
/// description, which reads as empty, so nothing changes; the version is
/// set. The new version keeps a build that knows only version 4, which would
/// drop the descriptions when it saves a database's preferences, from saving
/// over them.
fn to_version_5() -> Vec<Statement> {
    Vec::new()
}

/// Version 5 to 6 (issue #64). A database without HAS_ONTOLOGY_VERSION
/// edges has no archived documents. No backfill is needed.
fn to_version_6() -> Vec<Statement> {
    Vec::new()
}

/// Version 6 to 7 (issue #76). A missing list of fleet tags reads as empty.
fn to_version_7() -> Vec<Statement> {
    Vec::new()
}

/// Version 13 to 14 (graph composition). A store without `Composition`
/// nodes has no accepted matches. The version keeps a version-13 build from
/// saving over them.
fn to_version_14() -> Vec<Statement> {
    Vec::new()
}

/// The statements that take a store at `from` to the end of `steps`, ending
/// with the version, or nothing if it is already there.
pub(super) fn statements(from: u64, steps: &[Step]) -> Vec<Statement> {
    let target = steps.len() as u64;
    if from >= target {
        return Vec::new();
    }
    let mut statements: Vec<Statement> = steps[from as usize..]
        .iter()
        .flat_map(|step| step())
        .collect();
    statements.push(model::set_version(target));
    statements
}

/// Neo4j connection profiles (#86). Existing stores have no profiles.
fn to_version_8() -> Vec<Statement> {
    Vec::new()
}

/// Version 8 to 9 (issue #98). Absent dismissal lists mean show every finding.
fn to_version_9() -> Vec<Statement> {
    Vec::new()
}

/// Version 9 to 10 (issue #99). Missing remote image permissions default to off.
fn to_version_10() -> Vec<Statement> {
    Vec::new()
}

/// Version 10 to 11 (issue #97). Without overrides every matching place uses its outline.
fn to_version_11() -> Vec<Statement> {
    Vec::new()
}

/// Version 11 to 12 (issue #88). Missing resource limits use the engine defaults.
fn to_version_12() -> Vec<Statement> {
    Vec::new()
}

/// Version 12 to 13 (AF1, AF22, AF18). Without Fleet preferences the
/// filename suggestion stands, the ontology is unchecked and no roles are saved.
fn to_version_13() -> Vec<Statement> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RelateEngine;
    use crate::result::Value;
    use crate::session::{Location, Params, Session};
    use crate::settings::model::{Rows, read_version, run_options};

    #[test]
    fn the_schema_is_at_fourteen() {
        assert_eq!(SCHEMA_VERSION, 14);
        assert_eq!(statements(13, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(12, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(11, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(10, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(9, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(8, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(7, MIGRATIONS).len(), 1, "only the version");
        assert!(statements(SCHEMA_VERSION, MIGRATIONS).is_empty());
        assert_eq!(statements(0, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(1, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(2, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(3, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(4, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(5, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(6, MIGRATIONS).len(), 1, "only the version");
    }

    /// A made-up second version that renames a property, to show the chain
    /// running more than one step in one transaction.
    fn rename_theme() -> Vec<Statement> {
        vec![(
            "MATCH (a:AppSettings) WHERE a.colour_scheme IS NOT NULL \
             SET a.theme = a.colour_scheme REMOVE a.colour_scheme"
                .to_owned(),
            Params::new(),
        )]
    }

    #[test]
    fn a_store_at_an_older_version_is_migrated_in_one_transaction() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.rl");
        let session = Session::create_writer(&RelateEngine, &path, false).unwrap();
        // A store as an imagined older build wrote it: no schema node, and the
        // theme under an older name.
        session
            .run_in_transaction(
                vec![(
                    "CREATE (:AppSettings {colour_scheme: $theme})".to_owned(),
                    Params::from([("theme".to_owned(), Value::String("dark".into()))]),
                )],
                run_options(),
            )
            .wait()
            .unwrap();
        assert_eq!(read_version(&session).unwrap(), 0);

        let chain: &[Step] = &[to_version_1, rename_theme];
        let steps = statements(0, chain);
        session
            .run_in_transaction(steps, run_options())
            .wait()
            .unwrap();
        drop(session);

        let snapshot = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        assert_eq!(read_version(&snapshot).unwrap(), 2);
        let rows = snapshot
            .rows(
                "MATCH (a:AppSettings) RETURN a.theme, a.colour_scheme",
                Params::new(),
            )
            .unwrap();
        assert_eq!(rows, [[Value::String("dark".into()), Value::Null]]);
    }

    /// A store as a build at version 4 wrote it: a database with two saved
    /// queries (one keeping its value, one its name alone), guardrails and a
    /// history entry, and no description or library anywhere.
    fn version_4_store(path: &std::path::Path, id: &crate::settings::StoreIdentity) {
        let writer = Session::create_writer(&RelateEngine, path, false).unwrap();
        let params = Params::from([
            ("key".to_owned(), Value::String(id.key())),
            (
                "path".to_owned(),
                Value::String(id.path.to_string_lossy().into_owned()),
            ),
            ("store_id".to_owned(), Value::String("store-1".into())),
            (
                "min".to_owned(),
                Value::String(crate::settings::model::value_json(&Value::Integer(20))),
            ),
        ]);
        writer
            .run_in_transaction(
                vec![
                    (
                        "CREATE (:SettingsSchema {version: 4})".to_owned(),
                        Params::new(),
                    ),
                    (
                        "CREATE (d:Database {key: $key, path: $path, store_id: $store_id}) \
                         CREATE (d)-[:HAS_SAVED_QUERY]->(q:SavedQuery {name: 'Adults', \
                         statement: 'MATCH (p:Person) WHERE p.age > $min RETURN p LIMIT 5', \
                         order: 0, keeps_values: true}) \
                         CREATE (q)-[:HAS_PARAMETER]->(:SavedParameter {name: 'min', \
                         value_json: $min, order: 0}) \
                         CREATE (d)-[:HAS_SAVED_QUERY]->(n:SavedQuery {name: 'Names', \
                         statement: 'RETURN $token AS t', order: 1, keeps_values: false}) \
                         CREATE (n)-[:HAS_PARAMETER]->(:SavedParameter {name: 'token', order: 0}) \
                         CREATE (d)-[:HAS_GUARDRAILS]->(:QueryGuardrails {timeout_ms: 45000, \
                         safe_mode: false}) \
                         CREATE (d)-[:HAS_HISTORY]->(:HistoryEntry {seq: 1, \
                         statement: 'RETURN 1 AS one', at_ms: 1000, duration_ms: 5, rows: 1, \
                         outcome: 'succeeded', parameter_names: []})"
                            .to_owned(),
                        params,
                    ),
                ],
                run_options(),
            )
            .wait()
            .unwrap();
    }

    #[test]
    fn a_version_4_store_migrates_keeping_saved_queries() {
        use crate::settings::{
            DatabaseGuardrails, STORE_FILE, SavedParameter, SavedQuery, SettingsStore,
            StoreIdentity,
        };
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STORE_FILE);
        let id = StoreIdentity::new(
            dir.path().join("people.rl").to_string_lossy().into_owned(),
            Some("store-1".into()),
        );
        version_4_store(&path, &id);

        let store = SettingsStore::at(dir.path());
        assert_eq!(store.notice(), None);
        let snapshot = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        assert_eq!(read_version(&snapshot).unwrap(), SCHEMA_VERSION, "migrated");
        drop(snapshot);

        assert!(store.ontology_versions(&id).unwrap().is_empty());
        let prefs = store.load_database(&id).unwrap();
        assert_eq!(
            prefs.saved_queries,
            [
                SavedQuery {
                    name: "Adults".into(),
                    description: String::new(),
                    statement: "MATCH (p:Person) WHERE p.age > $min RETURN p LIMIT 5".into(),
                    parameters: vec![SavedParameter {
                        name: "min".into(),
                        value: Value::Integer(20),
                    }],
                    keeps_values: true,
                    parameter_names: Vec::new(),
                },
                SavedQuery {
                    name: "Names".into(),
                    description: String::new(),
                    statement: "RETURN $token AS t".into(),
                    parameters: Vec::new(),
                    keeps_values: false,
                    parameter_names: vec!["token".into()],
                },
            ],
            "kept, with no description"
        );
        assert_eq!(
            store.load_guardrails(&id).unwrap(),
            Some(DatabaseGuardrails {
                timeout: Some(Duration::from_secs(45)),
                safe_mode: Some(false),
                row_limit: None,
            })
        );
        let history = store.history(&id).unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].statement, "RETURN 1 AS one");
        assert!(store.load_library().unwrap().is_empty(), "no library yet");

        // The migrated store takes a library and a description.
        let mut described = prefs.clone();
        described.saved_queries[0].description = "Older than the minimum".into();
        store.save_database(&id, &described);
        store.save_library(&prefs.saved_queries[1..]);
        store.flush().unwrap();
        let again = SettingsStore::at(dir.path());
        assert_eq!(
            again.load_database(&id).unwrap().saved_queries,
            described.saved_queries
        );
        assert_eq!(again.load_library().unwrap(), prefs.saved_queries[1..]);
    }

    #[test]
    fn a_store_from_a_newer_schema_is_still_left_untouched() {
        use crate::settings::{STORE_FILE, SettingsError, SettingsNotice, SettingsStore};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(STORE_FILE);
        let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
        writer
            .run_in_transaction(
                vec![(
                    "CREATE (:SettingsSchema {version: $future})".to_owned(),
                    Params::from([("future".into(), Value::Integer((SCHEMA_VERSION + 1) as i64))]),
                )],
                run_options(),
            )
            .wait()
            .unwrap();
        drop(writer);
        let bytes = std::fs::read(&path).unwrap();

        let store = SettingsStore::at(dir.path());
        assert!(matches!(
            store.notice(),
            Some(SettingsNotice::NewerApp {
                found,
                supported: SCHEMA_VERSION
            }) if found == SCHEMA_VERSION + 1
        ));
        assert!(store.load_library().unwrap().is_empty());
        store.save_library(&[]);
        assert!(matches!(
            store.flush(),
            Err(SettingsError::Unavailable(SettingsNotice::NewerApp { .. }))
        ));
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "untouched");
    }

    #[test]
    fn a_failing_step_leaves_the_version_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.rl");
        let session = Session::create_writer(&RelateEngine, &path, false).unwrap();
        fn broken() -> Vec<Statement> {
            vec![("RETURN 1 / 0 AS boom".to_owned(), Params::new())]
        }
        let chain: &[Step] = &[to_version_1, broken];
        assert!(
            session
                .run_in_transaction(statements(0, chain), run_options())
                .wait()
                .is_err()
        );
        assert_eq!(read_version(&session).unwrap(), 0);
    }
}
