//! Decision impact, using only verified snapshots of temporary stores.
#[path = "support/fleet.rs"]
mod fleet;
#[path = "support/store.rs"]
mod store;

use std::{fs, path::Path};

use relatitor_core::{
    fleet::{
        Registry, Row, Sources, Status,
        impact::{Category, Report, find},
        references::RecordRef,
    },
    session::CancelToken,
};

const OLD: &str = "MATCH (d:Decision {id:'D-17'}) RETURN d LIMIT 1";
const SOURCE: &str =
    "CREATE (d:Decision {id:'D-17', text:'Keep export', project:'Exporter', release:'2.4'}),
    (r:Decision {id:'D-18', text:'Retire export', project:'Exporter', release:'2.5'}),
    (r)-[:SUPERSEDES]->(d)";
const CITES: &str =
    "CREATE (d:Decision {id:'D-17', text:'Keep export', project:'Exporter', release:'2.4'}),
    (t:Task {id:'T-42', title:'Act on D-17', project:'Exporter', release:'2.5', status:'Open'}),
    (t)-[:CITES]->(d)";

fn create(root: &Path, file: &str, script: &str) -> Row {
    let path = root.join(file);
    store::build(&path, file, script, None).unwrap();
    Registry::default()
        .scan(&Sources {
            recents: vec![path],
            ..Default::default()
        })
        .rows
        .pop()
        .unwrap()
}

fn selected(row: &Row) -> RecordRef {
    fleet::node(&fleet::open(&row.path), OLD, "Decision")
}

fn run(rows: &[Row]) -> Report {
    find(&selected(&rows[0]), rows, &[], None, &CancelToken::new()).unwrap()
}

#[test]
fn task_impact_requires_an_exact_scoped_citation_and_a_directed_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let row = |name: &str, script: &str| create(dir.path(), name, script);
    let docs = row("docs.rl", SOURCE);
    let coding = row("coding.rl", &format!("{CITES},
        (t)-[:EXTRACTED_FROM]->(:Message {{id:'M-8'}})-[:CITES]->(d),
        (:Task {{id:'Closed', project:'Exporter', release:'2.5', status:'Closed'}})-[:CITES]->(d),
        (:Task {{id:'Exception', project:'Exporter', release:'2.5', status:'Open', exception:'approved'}})-[:CITES]->(d),
        (:Task {{id:'Future', project:'Exporter', release:'2.6', status:'Open'}})-[:CITES]->(d),
        (:Task {{id:'NoRelease', project:'Exporter', status:'Open'}})-[:CITES]->(d),
        (:Task {{id:'Mention', text:'Read D-17'}})-[:MENTIONS]->(d),
        (d)-[:CITES]->(:Task {{id:'Wrong way', project:'Exporter', release:'2.5', status:'Open'}})"));
    let unrelated = row("other.rl", &CITES.replace("Exporter", "Unrelated"));
    let reworded = row("other2.rl", &CITES.replace("Keep export", "Changed"));
    let rows = [docs, coding, unrelated, reworded];
    let bytes = || rows.each_ref().map(|row| fs::read(&row.path).unwrap());
    let before = bytes();
    let report = run(&rows);
    assert_eq!(bytes(), before);
    assert!(!report.incomplete(), "{report:?}");
    assert_eq!(report.active(), 1);
    assert!(report.reference.contains("D-17"));
    let [replacement] = report.replacements.as_slice() else {
        panic!("{report:?}")
    };
    assert!(replacement.contains("D-18") && replacement.contains("Release 2.5"));
    assert!(replacement.contains("SUPERSEDES"));
    let tasks = &report.contexts[1].tasks;
    assert_eq!(
        tasks.iter().map(|t| t.category).collect::<Vec<_>>(),
        [
            Category::Active,
            Category::Uncertain,
            Category::Historical,
            Category::Exception,
            Category::OutsideScope,
            Category::Mention,
        ]
    );
    assert!(tasks[0].title.contains("T-42"));
    assert_eq!(tasks[0].paths.len(), 2);
    assert!(tasks[0].paths[0].contains("CITES"));
    assert!(tasks[0].paths[1].contains("EXTRACTED_FROM"));
    assert!(tasks[5].paths.is_empty());
    for group in &report.contexts[2..] {
        assert_eq!(group.tasks[0].category, Category::Unverified);
    }
}

#[test]
fn a_status_or_another_sources_supersession_cannot_supply_the_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let source = create(
        dir.path(),
        "docs",
        &CITES.replace("id:'D-17'", "id:'D-17', status:'superseded'"),
    );
    let other = create(dir.path(), "other", SOURCE);
    let report = run(&[source, other]);
    assert!(report.replacements.is_empty());
    assert_eq!(report.active(), 0);
    assert_eq!(report.contexts[0].tasks[0].category, Category::Uncertain);
}

#[test]
fn replacement_must_be_unambiguous_and_acyclic() {
    let dir = tempfile::tempdir().unwrap();
    let coding = create(dir.path(), "coding.rl", CITES);
    let competing = "(:Decision {id:'D-19', project:'Exporter', release:'2.5'})-[:SUPERSEDES]->(d)";
    let cases = [
        format!("{SOURCE}, (d)-[:SUPERSEDES]->(r)"),
        format!("{SOURCE}, (:Decision {{id:'D-18', project:'Exporter'}})"),
        format!("{SOURCE}, {competing}"),
        SOURCE.replace(", release:'2.5'", ""),
        SOURCE.replace("'Exporter', release:'2.5'", "'Other', release:'2.5'"),
    ];
    for (n, script) in cases.into_iter().enumerate() {
        let source = create(dir.path(), &format!("docs{n}"), &script);
        let report = run(&[source, coding.clone()]);
        assert!(
            report.incomplete() && report.replacements.is_empty(),
            "{script}\n{report:?}"
        );
        assert_eq!(report.active(), 0);
        assert_eq!(report.contexts[1].tasks[0].category, Category::Uncertain);
    }
}

#[test]
fn withdrawn_duplicate_busy_and_changed_stores_cannot_lend_a_vote() {
    let dir = tempfile::tempdir().unwrap();
    let row = |name: &str, script: &str| create(dir.path(), name, script);
    let docs = row("docs.rl", SOURCE);
    let coding = row("coding.rl", CITES);
    let mut busy = row("busy.rl", CITES);
    busy.status = Status::WriterActive;
    let gone = row("gone.rl", CITES);
    let old = dir.path().join("before.rl");
    fs::rename(&gone.path, &old).unwrap();
    fs::copy(old, &gone.path).unwrap();
    let withdrawn = row("withheld.rl", CITES);
    let ambiguous = row(
        "ambiguous.rl",
        &format!("{CITES}, (:Decision {{id:'D-17'}})"),
    );
    let rows = [
        coding.clone(),
        docs,
        busy,
        gone,
        withdrawn,
        coding,
        ambiguous,
    ];
    let decision = selected(&rows[1]);
    let report = find(&decision, &rows, &[4], None, &CancelToken::new()).unwrap();
    assert!(report.incomplete());
    assert_eq!(report.active(), 1);
    for (i, context) in report.contexts.iter().enumerate().take(6).skip(2) {
        assert_eq!(context.index, i);
        assert!(context.issue.is_some());
        assert!(context.tasks.is_empty());
    }
    assert_eq!(report.contexts[6].tasks[0].category, Category::Unverified);
    let cancel = CancelToken::new();
    assert!(find(&decision, &rows, &[1], None, &cancel).is_err());
    assert!(find(&decision, &rows[2..], &[], None, &cancel).is_err());
    let previous = dir.path().join("original.rl");
    fs::rename(&rows[1].path, &previous).unwrap();
    fs::copy(previous, &rows[1].path).unwrap();
    assert!(find(&decision, &rows, &[], None, &cancel).is_err());
    cancel.cancel();
    assert!(
        find(&decision, &rows, &[], None, &cancel)
            .unwrap_err()
            .contains("stopped")
    );
}

#[test]
fn bounded_paths_report_partial_coverage_and_keep_each_task_once() {
    let dir = tempfile::tempdir().unwrap();
    let source = create(dir.path(), "docs", SOURCE);
    let tasks = create(
        dir.path(),
        "tasks",
        &format!(
            "{CITES}; MATCH (t:Task),(d:Decision)
        UNWIND range(1,260) AS i CREATE (t)-[:CITES {{n:i}}]->(d);
        MATCH (d:Decision) CREATE (:Task {{title:'Check D-17'}})-[:CITES]->(d)"
        ),
    );
    let report = run(&[source, tasks]);
    assert!(report.incomplete());
    assert_eq!(report.active(), 1);
    assert_eq!(report.contexts[1].tasks[0].paths.len(), 256);
    // The second task really cites D-17, but that path is beyond the cap.
    // The independent text scan cannot establish absence of a citation.
    let later = &report.contexts[1].tasks[1];
    assert_eq!(later.category, Category::Mention);
    assert_eq!(later.category.label(), "Text match");
    assert!(later.detail.contains("Citation unverified"));
}

#[test]
fn release_demo_has_a_cited_message_but_no_task_impact_or_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let originals = store::agent_context(&dir.path().join("demo")).unwrap();
    let rows = Registry::default()
        .scan(&Sources {
            recents: vec![
                originals.docs.clone(),
                originals.coding,
                originals.compatibility,
            ],
            ..Sources::default()
        })
        .rows;
    let decision = fleet::node(&fleet::open(&originals.docs), OLD, "Decision");
    let report = find(&decision, &rows, &[], None, &CancelToken::new()).unwrap();
    assert!(!report.incomplete(), "{report:?}");
    assert!(report.replacements.is_empty());
    assert!(report.contexts.iter().all(|c| c.tasks.is_empty()));
    assert_eq!(report.active(), 0);
}
