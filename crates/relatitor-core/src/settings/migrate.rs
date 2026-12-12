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
pub(super) const MIGRATIONS: &[Step] = &[to_version_1, to_version_2, to_version_3, to_version_4];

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::RelateEngine;
    use crate::result::Value;
    use crate::session::{Location, Params, Session};
    use crate::settings::model::{Rows, read_version, run_options};

    #[test]
    fn the_schema_is_at_four() {
        assert_eq!(SCHEMA_VERSION, 4);
        assert!(statements(SCHEMA_VERSION, MIGRATIONS).is_empty());
        assert_eq!(statements(0, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(1, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(2, MIGRATIONS).len(), 1, "only the version");
        assert_eq!(statements(3, MIGRATIONS).len(), 1, "only the version");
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
