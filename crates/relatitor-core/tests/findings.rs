//! Findings, evidence, dismissal and deadline acceptance (#98).
mod support;
use relatitor_core::catalog::{
    Catalog, FINDINGS_BUDGET, FindingKind, FindingsReport, scan_findings,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{Location, RunOptions, Session};
use relatitor_core::settings::{DatabasePreferences, SettingsStore, StoreIdentity};
use std::path::Path;
use std::time::{Duration, Instant};

fn load(path: &Path) -> (Session, Catalog) {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let catalog = Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap();
    (session, catalog)
}

fn report(path: &Path) -> FindingsReport {
    let (session, catalog) = load(path);
    let report = scan_findings(&session, &catalog, RunOptions::default(), FINDINGS_BUDGET)
        .wait()
        .unwrap();
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    for hit in &report.findings {
        let rows = session
            .run(
                hit.evidence.statement.clone(),
                hit.evidence.params.clone(),
                RunOptions::default(),
            )
            .wait()
            .unwrap_or_else(|err| panic!("{:?} {err}", hit.evidence));
        if hit.examples().next().is_some() {
            assert_eq!(rows.rows.len(), hit.count.unwrap().min(25) as usize);
        }
    }
    report
}

#[test]
fn fixture_findings_and_safe_evidence() {
    for (store, kind, property, count) in [
        ("typed", FindingKind::TextDate, "reported", 20),
        ("vectors", FindingKind::ZeroVector, "embedding", 1),
        ("vectors", FindingKind::SparseVector, "embedding", 1),
        ("vectors", FindingKind::Isolated, "", 20),
        (
            "findings",
            FindingKind::VectorDimensionMismatch,
            "sensor_embedding",
            2,
        ),
    ] {
        let Some(path) = support::fixture_rl(store) else {
            continue;
        };
        let report = report(&path);
        assert!(
            report
                .findings
                .iter()
                .any(|hit| hit.kind == kind && hit.subject == property && hit.count == Some(count)),
            "{kind:?} {report:?}"
        );
        if store == "vectors" {
            assert!(report.findings.iter().any(|hit| hit.kind==FindingKind::IdenticalVectors && hit.count.unwrap()>=2));
        }
    }
}

fn build(path: &Path, statements: &[&str]) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    let mut conn = db.connect().unwrap();
    for q in statements {
        conn.query(q).unwrap_or_else(|err| panic!("{q} {err}"));
    }
    drop(conn);
    db.checkpoint().unwrap();
}

#[test]
fn names_points_dates_health_and_structure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("places.rl");
    build(&path, &[
        "CREATE (p:Parent), (s:Station)-[:ONCE]->(p)",
        "MATCH (p:Parent) UNWIND [
        ['East One',179.9,20.0,'2025-01-01'], ['East One',-179.9,20.0,'2025-11-28'],
        ['  eAst   ONE  ',-60.0,-10.0,'2024-02-20'],['Zero',0.0,0.0,'1789-01-01']
        ] AS row CREATE (:Place {name:row[0], position:point({longitude:row[1],latitude:row[2]}), at:date(row[3])})-[:IN]->(p)",
        "MATCH (x:Place {name:'Zero'}) SET x.rare = true",
        "CREATE INDEX unused FOR (x:Place) ON (x.unused)",
        "CREATE (:Orphan)",
    ]);
    let found = report(&path).findings;
    for (kind, count) in [
        (FindingKind::DuplicateName, 2),
        (FindingKind::NameVariant, 3),
        (FindingKind::OriginPoint, 1),
        (FindingKind::DistantPoint, 1),
        (FindingKind::OutlyingDate, 1),
        (FindingKind::MissingProperty, 3),
        (FindingKind::IndexWithoutValues, 0),
        (FindingKind::SingletonLabel, 1),
        (FindingKind::SingletonType, 1),
        (FindingKind::Isolated, 1),
    ] {
        assert!(
            found
                .iter()
                .any(|hit| hit.kind == kind && hit.count == Some(count)),
            "{kind:?} {found:?}"
        );
    }
}

#[test]
fn dismissals_survive_restart_are_scoped_and_can_be_restored() {
    let Some(path) = support::fixture_rl("vectors") else {
        return;
    };
    let report = report(&path);
    let id = StoreIdentity::from_path(&path, None);
    let other = StoreIdentity::new("somewhere else", None);
    let dir = tempfile::tempdir().unwrap();
    let key = report
        .findings
        .iter()
        .find(|f| f.kind == FindingKind::ZeroVector)
        .unwrap()
        .dismissal_id();
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|f| f.dismissal_id() == key)
            .count(),
        1
    );
    {
        let store = SettingsStore::at(dir.path());
        let mut prefs = DatabasePreferences::default();
        prefs.dismissed_findings.insert(key.clone());
        store.save_database(&id, &prefs);
        store.flush().unwrap();
    }
    {
        let store = SettingsStore::at(dir.path());
        let mut prefs = store.load_database(&id).unwrap();
        assert!(prefs.dismissed_findings.contains(&key));
        assert!(
            store
                .load_database(&other)
                .unwrap()
                .dismissed_findings
                .is_empty()
        );
        prefs.dismissed_findings.clear();
        store.save_database(&id, &prefs);
        store.flush().unwrap();
    }
    assert!(
        SettingsStore::at(dir.path())
            .load_database(&id)
            .unwrap()
            .dismissed_findings
            .is_empty()
    );
}

#[test]
fn one_budget_for_every_statement_names_skipped_checks_even_on_large_stores() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.rl");
    build(
        &path,
        &[
            "UNWIND range(1, 10050) AS i CREATE (:Large {name:toString(i)})",
            "CREATE (:Second), (:Third)",
        ],
    );
    let (session, catalog) = load(&path);
    let start = Instant::now();
    let report = scan_findings(
        &session,
        &catalog,
        RunOptions::default(),
        Duration::from_micros(1),
    )
    .wait()
    .unwrap();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(
        report
            .findings
            .iter()
            .any(|hit| hit.kind == FindingKind::UnindexedLargeLabel)
    );
    for label in ["Large", "Second", "Third"] {
        assert!(
            report
                .skipped
                .iter()
                .any(|s| s.contains(label) && s.contains("time limit")),
            "{report:?}"
        );
    }
}
