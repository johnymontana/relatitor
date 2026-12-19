//! The inspector's pure parts: ids, the statements, type details from a
//! catalog, and what the copy buttons give. Running the statements against a
//! store is in `tests/inspect.rs`.

use super::*;
use crate::catalog::{CatalogSource, ConstraintKind, IndexKind, LabelEntry, RelationshipTypeEntry};
use crate::result::Map;

#[test]
fn element_ids_are_integers() {
    assert_eq!(parse_element_id("42"), Some(42));
    assert_eq!(
        parse_element_id(" 9007199254740993 "),
        Some(9_007_199_254_740_993)
    );
    assert_eq!(parse_element_id("-1"), Some(-1));
    assert_eq!(parse_element_id("n1"), None);
    assert_eq!(parse_element_id(""), None);
}

#[test]
fn every_statement_is_bounded_and_takes_its_values_as_parameters() {
    for statement in [NODE_BY_ID, RELATIONSHIP_BY_ID, NEIGHBOUR_GROUPS, NEIGHBOURS] {
        assert!(statement.contains("LIMIT"), "{statement} has a LIMIT");
        assert!(statement.contains("$id"), "{statement} takes the id");
        assert!(
            !statement.chars().any(|c| c.is_ascii_digit() && c != '1'),
            "{statement} writes no value but LIMIT 1"
        );
    }
    assert!(NEIGHBOUR_GROUPS.contains("LIMIT $groups"));
    assert!(NEIGHBOURS.contains("SKIP $skip LIMIT $limit"));
    assert!(NEIGHBOURS.contains("$type") && NEIGHBOURS.contains("$outgoing"));
}

#[test]
fn options_keep_safe_mode_and_always_have_a_timeout() {
    let options = inspect_options(RunOptions {
        timeout: None,
        row_limit: Some(10),
        safe_mode: Some(true),
        namespace: Namespace::System,
    });
    assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
    assert_eq!(options.row_limit, None);
    assert_eq!(options.safe_mode, Some(true));
    assert_eq!(options.namespace, Namespace::Data);
    let set = inspect_options(RunOptions {
        timeout: Some(std::time::Duration::from_secs(5)),
        ..RunOptions::default()
    });
    assert_eq!(set.timeout, Some(std::time::Duration::from_secs(5)));
}

#[test]
fn match_statement_keeps_the_id_a_parameter() {
    let (statement, params) = match_statement(&Selected::Node("7".into())).unwrap();
    assert_eq!(statement, "MATCH (n) WHERE id(n) = $id RETURN n");
    assert_eq!(params.get("id"), Some(&Value::Integer(7)));
    let (statement, params) = match_statement(&Selected::Relationship("12".into())).unwrap();
    assert_eq!(statement, "MATCH ()-[r]->() WHERE id(r) = $id RETURN r");
    assert_eq!(params.get("id"), Some(&Value::Integer(12)));
    assert_eq!(match_statement(&Selected::Label("Person".into())), None);
    assert_eq!(match_statement(&Selected::Node("x".into())), None);
}

#[test]
fn copy_cypher_writes_the_integer_id_in() {
    assert_eq!(
        cypher_to_copy(&Selected::Node("7".into())).as_deref(),
        Some("MATCH (n) WHERE id(n) = 7 RETURN n LIMIT 1")
    );
    assert_eq!(
        cypher_to_copy(&Selected::Relationship("12".into())).as_deref(),
        Some("MATCH ()-[r]->() WHERE id(r) = 12 RETURN r LIMIT 1")
    );
    // The id is parsed and formatted again, never copied as it came.
    assert_eq!(
        cypher_to_copy(&Selected::Node(" 7 ".into())).as_deref(),
        Some("MATCH (n) WHERE id(n) = 7 RETURN n LIMIT 1")
    );
    assert_eq!(
        cypher_to_copy(&Selected::Node("-3".into())).as_deref(),
        Some("MATCH (n) WHERE id(n) = -3 RETURN n LIMIT 1")
    );
    assert_eq!(
        cypher_to_copy(&Selected::Relationship(i64::MAX.to_string().into())).as_deref(),
        Some("MATCH ()-[r]->() WHERE id(r) = 9223372036854775807 RETURN r LIMIT 1")
    );
    // An id that is not an integer gives nothing to copy.
    for id in [
        "x",
        "7; DETACH DELETE n",
        "7 OR true",
        "",
        "1e3",
        "99999999999999999999",
    ] {
        assert_eq!(cypher_to_copy(&Selected::Node(id.into())), None, "{id:?}");
        assert_eq!(
            cypher_to_copy(&Selected::Relationship(id.into())),
            None,
            "{id:?}"
        );
    }
    assert_eq!(cypher_to_copy(&Selected::Label("Person".into())), None);
    assert_eq!(
        cypher_to_copy(&Selected::RelationshipType("KNOWS".into())),
        None
    );
}

#[test]
fn copy_as_json_is_the_typed_form() {
    let node = Value::Node(Node {
        id: 3,
        labels: vec!["Person".into()],
        properties: Map::from([("name".to_owned(), Value::String("Ada".into()))]),
    });
    let json: serde_json::Value = serde_json::from_str(&element_json(&node)).unwrap();
    assert_eq!(json["type"], "NODE");
    assert_eq!(json["value"]["id"], 3);
    assert_eq!(json["value"]["labels"][0], "Person");
    assert_eq!(json["value"]["properties"]["name"]["type"], "STRING");
    assert_eq!(json["value"]["properties"]["name"]["value"], "Ada");
}

fn catalog() -> Catalog {
    let property = |name: &str, types: &[&str], mandatory| PropertyEntry {
        name: name.into(),
        types: types.iter().map(|t| (*t).to_owned()).collect(),
        mandatory,
    };
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(4),
        relationships: Count::Known(2),
        labels: vec![
            LabelEntry {
                name: "Company".into(),
                count: Count::Known(1),
                properties: vec![property("name", &["STRING NOT NULL"], Some(true))],
            },
            LabelEntry {
                name: "Person".into(),
                count: Count::Known(3),
                properties: vec![
                    property("id", &["INTEGER NOT NULL"], Some(true)),
                    property("nick", &["STRING NOT NULL"], Some(false)),
                ],
            },
        ],
        relationship_types: vec![RelationshipTypeEntry {
            name: "KNOWS".into(),
            count: Count::Known(2),
            properties: vec![property("since", &["INTEGER NOT NULL"], None)],
        }],
        indexes: vec![
            IndexEntry {
                name: "company_name".into(),
                kind: IndexKind::Range,
                entity: EntityKind::Node,
                labels_or_types: vec!["Company".into()],
                properties: vec!["name".into()],
            },
            IndexEntry {
                name: "knows_since".into(),
                kind: IndexKind::Range,
                entity: EntityKind::Relationship,
                labels_or_types: vec!["KNOWS".into()],
                properties: vec!["since".into()],
            },
        ],
        constraints: vec![ConstraintEntry {
            name: "person_id".into(),
            kind: ConstraintKind::Unique,
            entity: EntityKind::Node,
            label_or_type: "Person".into(),
            properties: vec!["id".into()],
        }],
    }
}

#[test]
fn a_label_shows_its_count_properties_indexes_and_constraints() {
    let catalog = catalog();
    let person = type_details(&catalog, &Selected::Label("Person".into())).unwrap();
    assert_eq!(person.count, Count::Known(3));
    assert_eq!(person.properties.len(), 2);
    assert!(person.indexes.is_empty());
    assert_eq!(person.constraints[0].name, "person_id");

    let company = type_details(&catalog, &Selected::Label("Company".into())).unwrap();
    assert_eq!(company.indexes[0].name, "company_name");
    assert!(company.constraints.is_empty());

    let knows = type_details(&catalog, &Selected::RelationshipType("KNOWS".into())).unwrap();
    assert_eq!(knows.count, Count::Known(2));
    assert_eq!(knows.indexes[0].name, "knows_since");
    // A relationship type's index is not a label's, even with the same name.
    assert!(type_details(&catalog, &Selected::Label("KNOWS".into())).is_none());

    assert!(type_details(&catalog, &Selected::Label("Nobody".into())).is_none());
    assert!(type_details(&catalog, &Selected::Node("1".into())).is_none());

    let json: serde_json::Value = serde_json::from_str(&type_json(&person)).unwrap();
    assert_eq!(json["kind"], "Label");
    assert_eq!(json["name"], "Person");
    assert_eq!(json["count"], 3);
    assert_eq!(json["constraints"][0]["kind"], "unique");
}

/// An engine that answers the node's statements from a fixed node with one
/// group of two relationships, and records what it was asked, in order.
struct Recording {
    /// What `begin_read` answers: `true` holds one state, `false` cannot.
    can_read: bool,
    /// A statement that times out when it runs.
    fail_on: Option<&'static str>,
    calls: Vec<String>,
}

impl Recording {
    fn new(can_read: bool) -> Self {
        Self {
            can_read,
            fail_on: None,
            calls: Vec::new(),
        }
    }

    fn rows(rows: Vec<Vec<Value>>) -> ResultSet {
        let n = rows.len() as u64;
        ResultSet {
            columns: Vec::new(),
            rows,
            truncated: false,
            kept_rows: n,
            total_rows: n,
            query_kind: crate::result::QueryKind::Read,
            timings: crate::result::Timings::default(),
            plan: None,
            notifications: Vec::new(),
        }
    }

    fn node(id: i64) -> Value {
        Value::Node(Node {
            id,
            labels: vec!["Hub".into()],
            properties: Map::new(),
        })
    }

    fn rel(id: i64) -> Value {
        Value::Relationship(Relationship {
            id,
            start: 1,
            end: 2,
            rel_type: "LINKS".into(),
            properties: Map::new(),
        })
    }
}

impl EngineSession for Recording {
    fn safe_mode(&self) -> bool {
        true
    }

    fn loaded_at(&self) -> std::time::SystemTime {
        std::time::SystemTime::UNIX_EPOCH
    }

    fn reopen(&mut self, _safe_mode: bool) -> Result<(), SessionError> {
        Ok(())
    }

    fn run(
        &mut self,
        statement: &str,
        _params: &Params,
        _options: &RunOptions,
        _cancel: &CancelToken,
    ) -> Result<ResultSet, SessionError> {
        self.calls.push(statement.to_owned());
        if self.fail_on == Some(statement) {
            return Err(SessionError::TimedOut {
                limit: DEFAULT_TIMEOUT,
            });
        }
        Ok(match statement {
            NODE_BY_ID => Self::rows(vec![vec![Self::node(1)]]),
            NEIGHBOUR_GROUPS => Self::rows(vec![vec![
                Value::String("LINKS".into()),
                Value::Boolean(true),
                Value::Integer(2),
            ]]),
            NEIGHBOURS => Self::rows(vec![
                vec![Self::rel(10), Self::node(2)],
                vec![Self::rel(11), Self::node(2)],
            ]),
            other => panic!("unexpected statement {other}"),
        })
    }

    fn explain(
        &mut self,
        _statement: &str,
        _params: &Params,
        _namespace: Namespace,
    ) -> Result<crate::session::Explained, SessionError> {
        unreachable!("the inspector does not plan")
    }

    fn run_in_transaction(
        &mut self,
        _statements: &[(String, Params)],
        _options: &RunOptions,
    ) -> Result<(), SessionError> {
        unreachable!("the inspector does not write")
    }

    fn begin_read(&mut self, options: &RunOptions) -> Result<bool, SessionError> {
        assert_eq!(options.namespace, Namespace::Data);
        self.calls.push("begin".into());
        Ok(self.can_read)
    }

    fn end_read(&mut self) {
        self.calls.push("end".into());
    }
}

fn read_node(
    engine: &mut Recording,
    cancel: &CancelToken,
) -> Result<Option<NodeDetails>, SessionError> {
    let mut runner = Runner {
        engine,
        options: inspect_options(RunOptions::default()),
        cancel,
    };
    node_on(&mut runner, 1)
}

#[test]
fn an_engine_that_cannot_hold_one_state_gets_the_statements_as_before() {
    let mut engine = Recording::new(false);
    let details = read_node(&mut engine, &CancelToken::new())
        .unwrap()
        .expect("the node");
    assert_eq!(details.groups.len(), 1);
    assert_eq!(details.first_pages[0].len(), 2);
    // It was asked, said no, and is never told to end a read it did not start.
    assert_eq!(
        engine.calls,
        ["begin", NODE_BY_ID, NEIGHBOUR_GROUPS, NEIGHBOURS]
    );
}

#[test]
fn a_node_is_read_inside_one_read_that_always_ends() {
    let mut engine = Recording::new(true);
    read_node(&mut engine, &CancelToken::new()).unwrap();
    assert_eq!(
        engine.calls,
        ["begin", NODE_BY_ID, NEIGHBOUR_GROUPS, NEIGHBOURS, "end"]
    );

    // A statement that fails, here by timing out, still ends the read.
    let mut failing = Recording::new(true);
    failing.fail_on = Some(NEIGHBOUR_GROUPS);
    let err = read_node(&mut failing, &CancelToken::new()).unwrap_err();
    assert!(matches!(err, SessionError::TimedOut { .. }), "{err:?}");
    assert_eq!(
        failing.calls,
        ["begin", NODE_BY_ID, NEIGHBOUR_GROUPS, "end"]
    );
}

#[test]
fn a_cancelled_node_read_starts_no_read() {
    let mut engine = Recording::new(true);
    let cancel = CancelToken::new();
    cancel.cancel();
    assert_eq!(
        read_node(&mut engine, &cancel).unwrap_err(),
        SessionError::Cancelled
    );
    assert!(engine.calls.is_empty(), "{:?}", engine.calls);
}

#[test]
fn open_in_query_loads_a_constant_with_the_id_a_parameter() {
    let (statement, params) = query_to_open(&Selected::Node("7342".into())).unwrap();
    assert_eq!(statement, OPEN_NODE);
    assert_eq!(
        params,
        Params::from([("id".to_owned(), Value::Integer(7342))])
    );
    let (statement, params) = query_to_open(&Selected::Relationship(" 9586 ".into())).unwrap();
    assert_eq!(statement, OPEN_RELATIONSHIP);
    assert_eq!(
        params,
        Params::from([("id".to_owned(), Value::Integer(9586))])
    );
    for statement in [OPEN_NODE, OPEN_RELATIONSHIP] {
        assert!(statement.contains("$id"), "{statement} takes the id");
        assert!(
            statement.ends_with("LIMIT 1"),
            "{statement} runs under safe mode"
        );
        assert!(
            !statement.chars().any(|c| c.is_ascii_digit() && c != '1'),
            "{statement} writes no value but LIMIT 1"
        );
    }
    assert_eq!(query_to_open(&Selected::Label("Person".into())), None);
    assert_eq!(
        query_to_open(&Selected::RelationshipType("KNOWS".into())),
        None
    );
    assert_eq!(query_to_open(&Selected::Node("n1".into())), None);
    assert_eq!(
        query_to_open(&Selected::Relationship(String::new().into())),
        None
    );
}
