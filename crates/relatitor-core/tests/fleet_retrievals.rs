//! Run evidence is a directed event in exactly the source snapshot reviewed.
//! These local stores have no provider, settings, or ontology prerequisites.
#[path = "support/fleet.rs"]
mod fleet;
#[path = "support/store.rs"]
mod store;

use relatitor_core::{
    fleet::{
        Registry, Row, Sources,
        references::RecordRef,
        retrievals::{Coverage, MAX_LINKS, Mapping, Report, read},
    },
    session::CancelToken,
};

const DECISION: &str = "MATCH (d:Decision {id:'D-17'}) RETURN d LIMIT 1";

struct Context {
    _folder: tempfile::TempDir,
    row: Row,
    decision: RecordRef,
}

impl Context {
    fn new(script: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("agent.rl");
        store::build(&path, "local run recordings", script, None).unwrap();
        let row = Registry::default()
            .scan(&Sources {
                recents: vec![path.clone()],
                ..Sources::default()
            })
            .rows
            .pop()
            .unwrap();
        let decision = fleet::node(&fleet::open(&path), DECISION, "Decision");
        Self {
            _folder: folder,
            row,
            decision,
        }
    }

    fn check(&self) -> Result<Report, &'static str> {
        read(
            &self.row,
            self.decision.clone(),
            Mapping::default(),
            None,
            &CancelToken::new(),
        )
    }
}

const RECORDS: &str = "CREATE (d:Decision {id:'D-17'}), (other:Decision {id:'D-18'}),
    (a:Retrieval {id:'evt-1',run_id:'run-1',timestamp:'2026-12-20T13:05:00Z'}),
    (b:Retrieval {id:'evt-2',run_id:'run-2',timestamp:'2026-12-20T13:10:00Z'}),
    (a)-[:RETRIEVED]->(d), (a)-[:RETRIEVED]->(d),
    (b)-[:CITES]->(d), (b)-[:MENTIONS]->(d), (d)-[:RETRIEVED]->(b),
    (b)-[:RETRIEVED]->(other)";

#[test]
fn equal_search_text_keeps_distinct_run_types() {
    let c = Context::new(
        "CREATE (d:Decision {id:'D-17'}),
        (:Retrieval {run_id:42,timestamp:123})-[:RETRIEVED]->(d),
        (:Retrieval {run_id:'42',timestamp:123})-[:RETRIEVED]->(d)",
    );
    let report = c.check().unwrap();
    let mut labels = report
        .events
        .iter()
        .map(|e| {
            assert_eq!(e.run, "42");
            e.run_label()
        })
        .collect::<Vec<_>>();
    labels.sort();
    assert_eq!(labels, ["42 (INTEGER)", "42 (STRING)"]);
}

#[test]
fn only_the_recorded_run_and_verified_event_are_shown() {
    let c = Context::new(RECORDS);
    let before = std::fs::read(&c.row.path).unwrap();
    let report = c.check().unwrap();
    assert_eq!(report.coverage, Coverage::Complete);
    let [event] = report.events.as_slice() else {
        panic!("one recorded event, even with two links")
    };
    assert_eq!(event.run, "run-1");
    assert_eq!(event.timestamp, "2026-12-20T13:05:00Z");
    let route = event.path(&report.mapping, "D-17");
    assert!(route.contains("evt-1") && route.contains("RETRIEVED") && route.ends_with("D-17"));
    assert!(report.query.contains("id(d) = $target"));
    assert!(!report.query.contains("D-17"));
    assert!(report.probe.is_none());
    let session = fleet::open(&c.row.path);
    event
        .resolve(&session, &c.decision, &report.mapping)
        .wait()
        .unwrap()
        .unwrap();
    let other = fleet::node(
        &session,
        "MATCH (d:Decision {id:'D-18'}) RETURN d LIMIT 1",
        "Decision",
    );
    assert!(
        event
            .resolve(&session, &other, &report.mapping)
            .wait()
            .unwrap()
            .is_err()
    );
    drop(session);
    assert_eq!(std::fs::read(&c.row.path).unwrap(), before);
}

#[test]
fn empty_unobserved_incomplete_and_unavailable_are_distinct() {
    let c = Context::new(
        "CREATE (d:Decision {id:'D-17'}), (o:Decision {id:'D-18'}),
        (e:Retrieval {run_id:'run-a',timestamp:123}), (e)-[:RETRIEVED]->(o), (e)-[:CITES]->(d)",
    );
    let empty = c.check().unwrap();
    assert!(empty.events.is_empty() && empty.probe.is_some());
    assert_eq!(empty.coverage, Coverage::Complete);

    let other = Context::new(
        "CREATE (:Retrieval {run_id:'run-b',timestamp:321})-[:CITES]->(:Decision {id:'D-17'})",
    );
    let absent = other.check().unwrap();
    assert_eq!(absent.coverage, Coverage::Unobserved);
    assert!(absent.events.is_empty());
    assert!(
        read(
            &other.row,
            c.decision.clone(),
            Mapping::default(),
            None,
            &CancelToken::new()
        )
        .is_err()
    );

    let incomplete = Context::new(
        "CREATE (d:Decision {id:'D-17'}),
        (:Retrieval {run_id:'run-a'})-[:RETRIEVED]->(d),
        (:Retrieval {run_id:'',timestamp:123})-[:RETRIEVED]->(d),
        (:Retrieval {run_id:'run-b',timestamp:321})-[:RETRIEVED]->(d)",
    )
    .check()
    .unwrap();
    assert_eq!(incomplete.coverage, Coverage::Partial);
    assert_eq!(incomplete.invalid, 2);
    assert_eq!(incomplete.events[0].run, "run-b");

    let stop = CancelToken::new();
    stop.cancel();
    assert!(read(&c.row, c.decision.clone(), Mapping::default(), None, &stop).is_err());
    let writer = relate::Database::open(c.row.path.to_str().unwrap()).unwrap();
    assert!(c.check().is_err());
    drop(writer);
}

#[test]
fn custom_roles_are_explicit_and_ordinary_citations_are_refused() {
    let c = Context::new(
        "CREATE (:Fetch {session:'local-run',at:123})-[:LOOKED_UP]->(:Decision {id:'D-17'})",
    );
    let mapping = Mapping {
        event: "Fetch".into(),
        run: "session".into(),
        timestamp: "at".into(),
        link: "LOOKED_UP".into(),
    };
    let report = read(
        &c.row,
        c.decision.clone(),
        mapping.clone(),
        None,
        &CancelToken::new(),
    )
    .unwrap();
    assert_eq!(report.events[0].run, "local-run");
    assert_eq!(report.events[0].timestamp, "123");
    assert_eq!(c.check().unwrap().coverage, Coverage::Unobserved);
    for link in ["CITES", "mentions", "", "REFERENCES"] {
        assert!(
            Mapping {
                link: link.into(),
                ..mapping.clone()
            }
            .validate()
            .is_err()
        );
    }
    assert!(
        Mapping {
            timestamp: mapping.run.clone(),
            ..mapping
        }
        .validate()
        .is_err()
    );
}

#[test]
fn the_link_limit_cannot_be_presented_as_a_complete_search() {
    let c = Context::new("CREATE (:Decision {id:'D-17'});
        MATCH (d:Decision) UNWIND range(1,110) AS i CREATE (:Retrieval {run_id:'run-a',timestamp:i})-[:RETRIEVED]->(d);");
    let report = c.check().unwrap();
    assert_eq!(report.events.len(), MAX_LINKS);
    assert_eq!(report.coverage, Coverage::Partial);
    assert!(report.capped);
}
