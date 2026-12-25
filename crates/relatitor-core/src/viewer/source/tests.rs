use super::*;
use crate::result::{Column, ColumnType, QueryKind, Value};
use serde_json::{from_str, to_string};

const ONE: NonZeroU32 = NonZeroU32::MIN;

fn ticket(source: Source) -> Request {
    Request {
        source,
        run: ONE,
        request: ONE,
        operation: Operation::Query,
    }
}

fn reply(ticket: Request) -> Reply {
    Reply {
        ticket,
        elapsed_ms: 13,
        outcome: Outcome::Error("timeout".into()),
    }
}

#[test]
fn names_are_never_keys_and_endpoints_belong_to_their_source() {
    let edge = Relationship {
        id: 0,
        start: 0,
        end: i64::MAX,
        rel_type: "R".into(),
        properties: Default::default(),
    };
    let mut selected = BTreeMap::new();
    for id in 1..=2 {
        let source = Source::new(NonZeroU32::new(id).unwrap());
        let [from, rel, to] = source.relationship(&edge);
        assert_eq!(from, source.node(0));
        assert_eq!(to, source.node(i64::MAX));
        for element in [from, rel] {
            assert!(element.selection(source.reopened().unwrap()).is_none());
            selected.insert(element, "books.rl");
        }
        let json = to_string(&to).unwrap();
        assert!(json.contains(r#""id":"9223372036854775807""#));
        assert_eq!(from_str::<Element>(&json).unwrap(), to);
        assert_eq!(to.selection(source).unwrap().nodes, [i64::MAX.to_string()]);
    }
    assert_eq!(selected.len(), 4);
}

#[test]
fn withdrawn_obsolete_and_duplicate_outcomes_do_not_consume_another_ticket() {
    let old = Source::new(ONE);
    let current = old.reopened().unwrap();
    let request = ticket(current);
    let mut reads = Reads::new(current);
    assert!(reads.begin(request));
    assert!(!reads.begin(request));
    for wrong in [
        ticket(old),
        ticket(Source::new(NonZeroU32::new(2).unwrap())),
        Request {
            operation: Operation::Sample,
            ..request
        },
        Request {
            run: ONE.checked_add(1).unwrap(),
            ..request
        },
    ] {
        assert!(!reads.withdraw(wrong));
        for outcome in [Outcome::Rows("stale".into()), Outcome::Error("late".into())] {
            assert!(
                reads
                    .finish(Reply {
                        outcome,
                        ..reply(wrong)
                    })
                    .unwrap()
                    .is_none()
            );
        }
    }
    assert!(
        reads
            .finish(reply(request))
            .unwrap()
            .unwrap()
            .result
            .is_err()
    );
    assert!(reads.finish(reply(request)).unwrap().is_none());
    let next = Request {
        request: ONE.checked_add(1).unwrap(),
        ..request
    };
    assert!(reads.begin(next));
    assert!(reads.withdraw(next));
    assert!(!reads.begin(next));
    assert!(reads.finish(reply(next)).unwrap().is_none());
    let mut independent = Reads::new(old);
    assert!(independent.begin(ticket(old)));
    assert!(independent.begin(Request {
        run: ONE.checked_add(1).unwrap(),
        ..ticket(old)
    }));
    assert!(independent.finish(reply(ticket(old))).unwrap().is_none());
}

#[test]
fn invalid_payloads_leave_the_current_read_intact() {
    let request = ticket(Source::new(ONE));
    let mut gate = Reads::new(request.source);
    gate.begin(request);
    let json = to_string(&reply(request)).unwrap();
    for bad in [
        json.replace("query", "write"),
        json.replace("\"run\":1", "\"run\":0"),
        json.replace("\"elapsedMs\"", "\"other\""),
    ] {
        assert!(from_str::<Reply>(&bad).is_err());
    }
    let mut rows = ResultSet {
        columns: vec![Column {
            name: "n".into(),
            column_type: ColumnType::Integer,
        }],
        rows: vec![vec![Value::Integer(9007199254740993)]],
        total_rows: 2,
        kept_rows: 1,
        truncated: false,
        query_kind: QueryKind::Read,
        timings: Default::default(),
        plan: None,
        notifications: vec![],
    };
    let message = |result: &ResultSet| {
        let msg = Reply {
            outcome: Outcome::Rows(to_string(result).unwrap()),
            ..reply(request)
        };
        from_str(&to_string(&msg).unwrap()).unwrap()
    };
    assert!(gate.finish(message(&rows)).is_err());
    rows.truncated = true;
    let completed = gate.finish(message(&rows)).unwrap().unwrap();
    assert_eq!(completed.elapsed_ms, 13);
    assert_eq!(completed.result.unwrap(), rows);
}
