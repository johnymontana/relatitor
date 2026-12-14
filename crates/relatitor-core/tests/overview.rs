//! The Overview's numbers and findings against every fixture (issue #18).
//!
//! Each fixture, as a directory store and as a `.rl` file, is opened as a
//! snapshot with the app's default options (safe mode on), its catalog is
//! loaded, and the headline is compared with the table in
//! `fixtures/README.md`. When the `relate` CLI is installed, the headline is
//! also compared with `relate info` and with `SHOW INDEXES` and
//! `SHOW CONSTRAINTS` run by the CLI. A missing fixture skips with a message
//! unless `RELATITOR_REQUIRE_FIXTURES=1`, as in CI; a missing CLI skips the CLI
//! checks only.

mod support;

use std::path::Path;

use relatitor_core::catalog::{
    Catalog, CatalogSource, Count, FindingKind, FindingLimits, catalog_findings,
    catalog_findings_with_vectors, headline, size_on_disk, vector_dimensions,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{Location, RunOptions, Session, SnapshotFormat, StoreForm};
use support::builder::FIXTURES;
use support::{Counts, fixture, fixture_rl, fixtures_dir, info_counts, readme_counts, relate_cli};

fn readme() -> Vec<Counts> {
    let text =
        std::fs::read_to_string(fixtures_dir().join("README.md")).expect("read fixtures/README.md");
    readme_counts(&text)
}

fn open(store: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()))
}

/// The catalog under the app's default options: safe mode on, a timeout.
fn load(session: &Session) -> Catalog {
    let options = RunOptions::default();
    assert_eq!(options.safe_mode, Some(true));
    Catalog::load(session, options)
        .wait()
        .unwrap_or_else(|err| panic!("catalog: {err}"))
}

/// The stores of every fixture, with the README row each must match.
fn stores() -> Vec<(Counts, std::path::PathBuf)> {
    let rows = readme();
    let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(names, FIXTURES, "fixtures/README.md lists every fixture");
    rows.into_iter()
        .flat_map(|row| {
            [fixture(&row.name), fixture_rl(&row.name)]
                .into_iter()
                .flatten()
                .map(move |store| (row.clone(), store))
        })
        .collect()
}

#[test]
fn the_headline_matches_the_fixture_table() {
    for (row, store) in stores() {
        let at = store.display().to_string();
        let session = open(&store);
        let catalog = load(&session);
        let size = size_on_disk(&Location::path(&store));
        let head = headline(session.store(), &catalog, size);

        assert_eq!(head.nodes, Count::Known(row.nodes), "{at}");
        assert_eq!(head.relationships, Count::Known(row.relationships), "{at}");
        assert_eq!(head.indexes, Count::Known(row.indexes), "{at}");
        assert_eq!(head.constraints, Count::Known(row.constraints), "{at}");
        assert_eq!(
            head.labels,
            Count::Known(catalog.labels.len() as u64),
            "{at}"
        );
        assert_eq!(
            head.relationship_types,
            Count::Known(catalog.relationship_types.len() as u64),
            "{at}"
        );
        assert!(head.size_on_disk.is_some_and(|n| n > 0), "{at}");
        assert_eq!(head.snapshot_format, Some(SnapshotFormat::Parquet), "{at}");
        let form = if store.extension().is_some_and(|e| e == "rl") {
            StoreForm::Bundle
        } else {
            StoreForm::Directory
        };
        assert_eq!(head.form, form, "{at}");

        // Every count statement passed safe mode: the load turns a refused
        // count into Unknown, and there is none.
        for label in &catalog.labels {
            assert!(label.count.known().is_some(), "{at}: {}", label.name);
        }
        for rel in &catalog.relationship_types {
            assert!(rel.count.known().is_some(), "{at}: {}", rel.name);
        }

        // The cold headline of the same Parquet store has the same totals,
        // indexes and constraints, and no label counts yet.
        let cold = Catalog::cold(&RelateEngine, &Location::path(&store)).unwrap();
        assert_eq!(cold.source, CatalogSource::Cold);
        let cold_head = headline(session.store(), &cold, size);
        assert_eq!(cold_head.nodes, head.nodes, "{at}");
        assert_eq!(cold_head.relationships, head.relationships, "{at}");
        assert_eq!(cold_head.indexes, head.indexes, "{at}");
        assert_eq!(cold_head.constraints, head.constraints, "{at}");
        assert_eq!(cold_head.labels, Count::Unknown, "{at}");
    }
}

/// How many entries a `relate query --format json` result lists, leaving out
/// the built-in lookup indexes, as the catalog and `relate info` do.
fn listed(json: &str) -> u64 {
    let rows = json.matches("\"name\":").count();
    let lookups = json.matches("\"type\":\"LOOKUP\"").count();
    (rows - lookups) as u64
}

fn cli_query(store: &Path, statement: &str) -> Option<String> {
    let mut relate = relate_cli()?;
    let output = relate
        .args([
            "query",
            "--read-only",
            "--safe",
            "--format",
            "json",
            "--database",
        ])
        .arg(store)
        .arg(statement)
        .output()
        .expect("run relate query");
    assert!(
        output.status.success(),
        "relate query {statement} failed on {}: {}",
        store.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8(output.stdout).expect("UTF-8 output"))
}

#[test]
fn the_headline_matches_relate_info_and_show_indexes() {
    for (row, store) in stores() {
        let at = store.display().to_string();
        let Some(mut relate) = relate_cli() else {
            return;
        };
        let output = relate
            .args(["info", "--json", "--database"])
            .arg(&store)
            .output()
            .expect("run relate info");
        assert!(output.status.success(), "relate info failed on {at}");
        let info = info_counts(&row.name, &String::from_utf8_lossy(&output.stdout));

        let session = open(&store);
        let catalog = load(&session);
        let head = headline(session.store(), &catalog, None);
        assert_eq!(head.nodes, Count::Known(info.nodes), "{at}");
        assert_eq!(head.relationships, Count::Known(info.relationships), "{at}");
        assert_eq!(head.indexes, Count::Known(info.indexes), "{at}");
        assert_eq!(head.constraints, Count::Known(info.constraints), "{at}");

        let indexes = cli_query(&store, "SHOW INDEXES").expect("the CLI is installed");
        assert_eq!(head.indexes, Count::Known(listed(&indexes)), "{at}");
        let constraints = cli_query(&store, "SHOW CONSTRAINTS").expect("the CLI is installed");
        assert_eq!(head.constraints, Count::Known(listed(&constraints)), "{at}");
    }
}

#[test]
fn the_findings_fixture_shows_its_findings() {
    for store in [fixture("findings"), fixture_rl("findings")]
        .into_iter()
        .flatten()
    {
        let at = store.display().to_string();
        let session = open(&store);
        let catalog = load(&session);

        let found: Vec<(FindingKind, String, String)> =
            catalog_findings(&catalog, &FindingLimits::default())
                .into_iter()
                .map(|f| (f.kind, f.subject, f.label))
                .collect();
        assert_eq!(
            found,
            [
                (
                    FindingKind::IndexOnEmptyLabel,
                    "ghost_name".to_owned(),
                    "Ghost".to_owned()
                ),
                (
                    FindingKind::ConstraintOnEmptyLabel,
                    "phantom_id_exists".to_owned(),
                    "Phantom".to_owned()
                ),
            ],
            "{at}"
        );

        let vectors = vector_dimensions(&session, &catalog, RunOptions::default())
            .wait()
            .unwrap_or_else(|err| panic!("{at}: {err}"));
        assert_eq!(vectors.len(), 1, "{at}");
        assert_eq!(vectors[0].declared, 4, "{at}");
        assert_eq!(vectors[0].found, [(3, 2), (4, 4)], "{at}");

        let limits = FindingLimits {
            unindexed_label_nodes: 25,
        };
        let findings = catalog_findings_with_vectors(&catalog, &limits, &vectors);
        let summary: Vec<(FindingKind, &str, Option<u64>)> = findings
            .iter()
            .map(|f| (f.kind, f.subject.as_str(), f.count))
            .collect();
        assert_eq!(
            summary,
            [
                (FindingKind::IndexOnEmptyLabel, "ghost_name", Some(0)),
                (
                    FindingKind::ConstraintOnEmptyLabel,
                    "phantom_id_exists",
                    Some(0)
                ),
                (
                    FindingKind::VectorDimensionMismatch,
                    "sensor_embedding",
                    Some(2)
                ),
                (FindingKind::UnindexedLargeLabel, "Reading", Some(30)),
            ],
            "{at}"
        );

        // Each evidence statement runs as the Query tab runs it: safe mode on.
        for finding in &findings {
            let result = session
                .run(
                    finding.evidence.statement.clone(),
                    finding.evidence.params.clone(),
                    RunOptions::default(),
                )
                .wait()
                .unwrap_or_else(|err| panic!("{}: {err}", finding.evidence.statement));
            let rows = result.rows.len() as u64;
            match finding.kind {
                FindingKind::VectorDimensionMismatch => assert_eq!(rows, 2),
                _ => assert_eq!(rows, 1, "a count: {}", finding.evidence.statement),
            }
        }
    }
}

#[test]
fn the_other_fixtures_have_no_findings_by_default() {
    for name in FIXTURES.iter().filter(|name| **name != "findings") {
        let Some(store) = fixture(name) else {
            continue;
        };
        let session = open(&store);
        let catalog = load(&session);
        let vectors = vector_dimensions(&session, &catalog, RunOptions::default())
            .wait()
            .unwrap();
        let findings = catalog_findings_with_vectors(&catalog, &FindingLimits::default(), &vectors);
        assert!(findings.is_empty(), "{name}: {findings:?}");
    }
}
