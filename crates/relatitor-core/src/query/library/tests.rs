//! The library's rules, with no store: move and copy, the check's outcome,
//! export and the import of untrusted files.

use std::time::{Duration, SystemTime};

use super::*;
use crate::result::{Date, Node, Operator, Plan, QueryKind, Severity};
use crate::session::{Explained, Params};

fn query(name: &str) -> SavedQuery {
    SavedQuery {
        name: name.into(),
        description: format!("About {name}"),
        statement: "MATCH (p:Person) RETURN p LIMIT 5".into(),
        parameters: Vec::new(),
        keeps_values: true,
        parameter_names: Vec::new(),
    }
}

fn with_values(name: &str) -> SavedQuery {
    SavedQuery {
        statement: "MATCH (p:Person) WHERE p.age > $min AND p.born > $day RETURN p LIMIT 5".into(),
        parameters: vec![
            SavedParameter {
                name: "day".into(),
                value: Value::Date(Date {
                    year: 1990,
                    month: 1,
                    day: 2,
                }),
            },
            SavedParameter {
                name: "min".into(),
                value: Value::Integer(20),
            },
        ],
        ..query(name)
    }
}

fn names_only(name: &str) -> SavedQuery {
    SavedQuery {
        statement: "RETURN $token AS t".into(),
        keeps_values: false,
        parameter_names: vec!["token".into()],
        ..query(name)
    }
}

// --- Move and copy -------------------------------------------------------------

#[test]
fn copy_and_move_keep_everything_and_refuse_a_taken_name() {
    let mut saved = vec![with_values("People"), names_only("Token")];
    let mut library = vec![query("Places")];

    assert_eq!(copy_to_library(&saved, &mut library, "people"), Ok(1));
    assert_eq!(library[1], saved[0], "description and values kept");
    assert_eq!(saved.len(), 2, "a copy leaves the database's list alone");

    // The same name again, case ignored, is refused and nothing changes.
    assert_eq!(
        copy_to_library(&saved, &mut library, "PEOPLE"),
        Err(TransferError::NameTaken(Destination::Library))
    );
    assert_eq!(
        move_to_library(&mut saved, &mut library, "People"),
        Err(TransferError::NameTaken(Destination::Library))
    );
    assert_eq!(saved.len(), 2, "a refused move removes nothing");
    assert_eq!(library.len(), 2);

    assert_eq!(move_to_library(&mut saved, &mut library, "Token"), Ok(2));
    assert_eq!(saved.len(), 1);
    assert_eq!(library[2], names_only("Token"), "names alone, no value");
    assert_eq!(
        move_to_library(&mut saved, &mut library, "nobody"),
        Err(TransferError::NotFound)
    );

    let mut other_database = Vec::new();
    assert_eq!(
        copy_to_database(&library, &mut other_database, "places"),
        Ok(0)
    );
    assert_eq!(other_database[0], query("Places"));
    assert_eq!(
        copy_to_database(&library, &mut other_database, "Places"),
        Err(TransferError::NameTaken(Destination::Database))
    );
    assert_eq!(
        move_to_database(&mut library, &mut other_database, "Token"),
        Ok(1)
    );
    assert_eq!(library.len(), 2);
    assert!(find(&library, "Token").is_none());
}

#[test]
fn a_full_library_takes_no_more() {
    let mut library: Vec<SavedQuery> = (0..MAX_LIBRARY_QUERIES)
        .map(|n| query(&format!("q{n}")))
        .collect();
    let saved = vec![query("One more")];
    assert_eq!(
        copy_to_library(&saved, &mut library, "One more"),
        Err(TransferError::LibraryFull)
    );
    assert_eq!(library.len(), MAX_LIBRARY_QUERIES);
}

#[test]
fn transfer_refusals_are_sentences() {
    assert_eq!(
        TransferError::NameTaken(Destination::Library).to_string(),
        "The library already has a query with this name. Rename one of them first."
    );
    assert_eq!(
        TransferError::NameTaken(Destination::Database).to_string(),
        "This database already has a saved query with this name. Rename one of them first."
    );
    assert!(TransferError::LibraryFull.to_string().contains("500"));
}

// --- The check -----------------------------------------------------------------

fn notification(code: &str, severity: Severity, category: Category) -> Notification {
    Notification {
        code: format!("Neo.ClientNotification.Statement.{code}"),
        gql_status: "01N50".into(),
        severity,
        category,
        title: code.into(),
        description: String::new(),
        remedy: None,
        operator_id: None,
    }
}

fn request() -> QueryRequest {
    check_request(
        "MATCH (n:Nope) RETURN n LIMIT 5".into(),
        Params::new(),
        RunOptions::default(),
    )
}

fn planned(notifications: Vec<Notification>) -> QueryResult {
    QueryResult {
        request: request(),
        output: crate::query::QueryOutput::Plan(Explained {
            plan: Plan {
                statement: "MATCH (n:Nope) RETURN n LIMIT 5".into(),
                root: Operator {
                    id: 0,
                    name: "ProduceResults".into(),
                    details: String::new(),
                    identifiers: Vec::new(),
                    estimated_rows: None,
                    actual_rows: None,
                    db_hits: None,
                    time_ns: None,
                    children: Vec::new(),
                },
            },
            notifications,
            query_kind: QueryKind::Read,
        }),
        took: Duration::ZERO,
        snapshot_at: SystemTime::UNIX_EPOCH,
    }
}

fn failed(error: SessionError) -> QueryFailure {
    QueryFailure {
        request: request(),
        error,
        took: Duration::ZERO,
    }
}

#[test]
fn the_check_request_explains_the_statement_as_written() {
    let params = Params::from([("n".to_owned(), Value::Integer(1))]);
    let options = RunOptions {
        timeout: Some(Duration::from_secs(7)),
        ..RunOptions::default()
    };
    let request = check_request("RETURN $n".into(), params.clone(), options);
    assert_eq!(request.kind, RunKind::Explain);
    assert_eq!(
        request.statement, "RETURN $n",
        "no keyword or value written in"
    );
    assert_eq!(request.params, params);
    assert_eq!(request.options, options);
}

#[test]
fn a_plan_with_no_warning_is_clean() {
    assert_eq!(check_outcome(Ok(&planned(Vec::new()))), CheckOutcome::Clean);
    let index = notification("MissingIndex", Severity::Information, Category::Performance);
    assert_eq!(
        check_outcome(Ok(&planned(vec![index]))),
        CheckOutcome::Clean,
        "information alone does not stop a run"
    );
}

#[test]
fn warnings_put_the_unknown_names_first() {
    let deprecated = notification(
        "FeatureDeprecationWarning",
        Severity::Warning,
        Category::Deprecation,
    );
    let label = notification(
        "UnknownLabelWarning",
        Severity::Warning,
        Category::Unrecognized,
    );
    let index = notification("MissingIndex", Severity::Information, Category::Performance);
    let property = notification(
        "UnknownPropertyKeyWarning",
        Severity::Warning,
        Category::Unrecognized,
    );
    let outcome = check_outcome(Ok(&planned(vec![
        deprecated.clone(),
        label.clone(),
        index,
        property.clone(),
    ])));
    assert_eq!(
        outcome,
        CheckOutcome::Warnings(vec![label.clone(), property.clone(), deprecated])
    );
    assert_eq!(
        outcome.words(),
        "warnings: Neo.ClientNotification.Statement.UnknownLabelWarning, \
         Neo.ClientNotification.Statement.UnknownPropertyKeyWarning, \
         Neo.ClientNotification.Statement.FeatureDeprecationWarning"
    );
    assert!(is_unknown_name(&label));
    let typed = notification(
        "UnknownRelationshipTypeWarning",
        Severity::Warning,
        Category::Hint,
    );
    assert!(is_unknown_name(&typed), "known by its code too");
}

#[test]
fn safe_mode_refusing_to_plan_cannot_check_and_other_failures_fail() {
    let refused = SessionError::Rejected {
        reason: Rejection::SafeMode,
        code: Some("Neo.ClientError.Statement.SafeMode".into()),
        message: "safe mode: add a LIMIT".into(),
        span: None,
    };
    let outcome = check_outcome(Err(&failed(refused)));
    assert_eq!(outcome, CheckOutcome::CannotCheckSafeMode);
    assert_eq!(outcome.words(), "cannot check");
    assert!(CANNOT_CHECK_TEXT.contains("Add a LIMIT"));

    let syntax = SessionError::Rejected {
        reason: Rejection::Invalid,
        code: Some("Neo.ClientError.Statement.SyntaxError".into()),
        message: "bad".into(),
        span: None,
    };
    assert_eq!(
        check_outcome(Err(&failed(syntax.clone()))),
        CheckOutcome::Failed(syntax)
    );
    let timed_out = SessionError::TimedOut {
        limit: Duration::from_secs(1),
    };
    let outcome = check_outcome(Err(&failed(timed_out.clone())));
    assert_eq!(outcome, CheckOutcome::Failed(timed_out));
    assert_eq!(outcome.words(), "failed");
    assert_eq!(CheckOutcome::Clean.words(), "clean");
}

// --- Export --------------------------------------------------------------------

#[test]
fn export_then_import_into_an_empty_library_gives_the_same_queries() {
    let library = vec![with_values("People"), names_only("Token"), query("Plain")];
    let json = export_json(&library);
    assert!(json.ends_with('\n'));
    let report = import_json(json.as_bytes(), &[]).unwrap();
    assert_eq!(report.added, library);
    assert!(report.renamed.is_empty());
    assert!(report.skipped.is_empty());
}

#[test]
fn the_export_is_versioned_and_writes_values_only_when_kept() {
    let json = export_json(&[with_values("People"), names_only("Token")]);
    let file: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(file["format"], LIBRARY_FORMAT);
    assert_eq!(file["version"], LIBRARY_VERSION);
    let people = &file["queries"][0];
    assert_eq!(people["name"], "People");
    assert_eq!(people["description"], "About People");
    assert_eq!(people["keeps_values"], true);
    assert_eq!(
        people["parameters"][1],
        serde_json::json!({"name": "min", "value": {"type": "INTEGER", "value": 20}}),
        "a value names its type"
    );
    let token = &file["queries"][1];
    assert_eq!(token["keeps_values"], false);
    assert_eq!(token["parameters"], serde_json::json!([{"name": "token"}]));
    assert!(!json.contains("\"value\": null"));
}

#[test]
fn the_cypher_export_keeps_names_and_descriptions_inside_comments() {
    let mut people = with_values("People\nMATCH (n) DETACH DELETE n");
    people.description = "First line\r\nsecond line\u{2028}third".into();
    let mut ends_in_comment = names_only("Commented");
    ends_in_comment.statement = "RETURN $token AS t // the token".into();
    ends_in_comment.description = String::new();
    let mut ended = query("Ended");
    ended.statement = "RETURN 1;  ".into();
    let mut text_value = query("Text");
    text_value.parameters = vec![SavedParameter {
        name: "s".into(),
        value: Value::String("a\nRETURN 2".into()),
    }];
    let cypher = export_cypher(&[people, ends_in_comment, ended, text_value]);
    let expected = "\
// People
// MATCH (n) DETACH DELETE n
// First line
//
// second line
// third
// $day: Date = 1990-01-02
// $min: Integer = 20
MATCH (p:Person) WHERE p.age > $min AND p.born > $day RETURN p LIMIT 5;

// Commented
// $token
RETURN $token AS t // the token
;

// Ended
// About Ended
RETURN 1;

// Text
// About Text
// $s: String = a\\nRETURN 2
MATCH (p:Person) RETURN p LIMIT 5;

";
    assert_eq!(cypher, expected);
    // Every line is a comment, a statement line, `;` or blank: no line of a
    // name, description or value is left outside a comment.
    for line in cypher.lines() {
        assert!(
            line.starts_with("//")
                || line.is_empty()
                || line == ";"
                || line.starts_with("MATCH (p:Person)")
                || line.starts_with("RETURN"),
            "{line:?}"
        );
    }
    assert!(!cypher.contains("\nMATCH (n) DETACH"));
}

// --- Import --------------------------------------------------------------------

fn file(queries: serde_json::Value) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "format": LIBRARY_FORMAT,
        "version": 1,
        "queries": queries,
    }))
    .unwrap()
}

fn one(query: serde_json::Value) -> Result<ImportReport, ImportError> {
    import_json(&file(serde_json::json!([query])), &[])
}

fn skipped(query: serde_json::Value) -> SkipReason {
    let report = one(query).unwrap();
    assert!(report.added.is_empty(), "{report:?}");
    report.skipped.into_iter().next().expect("skipped").1
}

#[test]
fn a_file_over_the_size_limit_is_refused_before_it_is_read() {
    let big = vec![b' '; MAX_IMPORT_BYTES + 1];
    assert_eq!(
        import_json(&big, &[]),
        Err(ImportError::TooLarge {
            bytes: MAX_IMPORT_BYTES as u64 + 1
        })
    );
}

#[test]
fn a_deeply_nested_file_is_refused_without_a_panic() {
    let depth = 100_000;
    let bomb = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
    assert!(bomb.len() < MAX_IMPORT_BYTES);
    assert!(matches!(
        import_json(bomb.as_bytes(), &[]),
        Err(ImportError::NotJson(_))
    ));
    // Deep inside a query's value, too.
    let value = format!(
        "{{\"format\":\"{LIBRARY_FORMAT}\",\"version\":1,\"queries\":[{{\"name\":\"q\",\
         \"statement\":\"RETURN $v\",\"parameters\":[{{\"name\":\"v\",\"value\":{}{}}}]}}]}}",
        "{\"type\":\"LIST\",\"value\":[".repeat(5_000),
        "]}".repeat(5_000)
    );
    assert!(matches!(
        import_json(value.as_bytes(), &[]),
        Err(ImportError::NotJson(_))
    ));
}

#[test]
fn a_wrong_format_or_version_is_refused_with_words() {
    assert!(matches!(
        import_json(b"not json", &[]),
        Err(ImportError::NotJson(_))
    ));
    assert_eq!(import_json(b"[]", &[]), Err(ImportError::WrongFormat));
    let other = br#"{"format": "something-else", "version": 1, "queries": []}"#;
    assert_eq!(import_json(other, &[]), Err(ImportError::WrongFormat));
    let newer = format!(r#"{{"format": "{LIBRARY_FORMAT}", "version": 2, "queries": []}}"#);
    let err = import_json(newer.as_bytes(), &[]).unwrap_err();
    assert_eq!(err, ImportError::UnsupportedVersion("2".into()));
    assert_eq!(
        err.to_string(),
        "The file's version is 2; this app reads version 1."
    );
    for version in ["0", "\"1\"", "1.5", "-1"] {
        let text =
            format!(r#"{{"format": "{LIBRARY_FORMAT}", "version": {version}, "queries": []}}"#);
        assert!(
            matches!(
                import_json(text.as_bytes(), &[]),
                Err(ImportError::UnsupportedVersion(_))
            ),
            "{version}"
        );
    }
    let no_version = format!(r#"{{"format": "{LIBRARY_FORMAT}", "queries": []}}"#);
    assert!(matches!(
        import_json(no_version.as_bytes(), &[]),
        Err(ImportError::UnsupportedVersion(_))
    ));
    let no_list = format!(r#"{{"format": "{LIBRARY_FORMAT}", "version": 1, "queries": {{}}}}"#);
    assert_eq!(
        import_json(no_list.as_bytes(), &[]),
        Err(ImportError::WrongFormat)
    );
    assert!(
        ImportError::WrongFormat
            .to_string()
            .contains("relatitor-query-library")
    );
}

#[test]
fn too_many_queries_are_refused() {
    let queries: Vec<serde_json::Value> = (0..=MAX_LIBRARY_QUERIES)
        .map(|n| serde_json::json!({"name": format!("q{n}"), "statement": "RETURN 1"}))
        .collect();
    assert_eq!(
        import_json(&file(serde_json::Value::Array(queries)), &[]),
        Err(ImportError::TooManyQueries(MAX_LIBRARY_QUERIES + 1))
    );
    // A file within the bound fills the library only so far.
    let existing: Vec<SavedQuery> = (0..MAX_LIBRARY_QUERIES - 1)
        .map(|n| query(&format!("old{n}")))
        .collect();
    let report = import_json(
        &file(serde_json::json!([
            {"name": "a", "statement": "RETURN 1"},
            {"name": "b", "statement": "RETURN 2"},
        ])),
        &existing,
    )
    .unwrap();
    assert_eq!(report.added.len(), 1);
    assert_eq!(report.skipped, [("b".to_owned(), SkipReason::LibraryFull)]);
}

#[test]
fn every_field_is_bounded() {
    assert_eq!(
        skipped(serde_json::json!({"name": "  ", "statement": "RETURN 1"})),
        SkipReason::BadName(SavedNameError::Empty)
    );
    assert_eq!(
        skipped(
            serde_json::json!({"name": "x".repeat(MAX_SAVED_NAME + 1), "statement": "RETURN 1"})
        ),
        SkipReason::BadName(SavedNameError::TooLong)
    );
    assert_eq!(
        skipped(serde_json::json!({
            "name": "d", "statement": "RETURN 1",
            "description": "é".repeat(MAX_DESCRIPTION_CHARS + 1),
        })),
        SkipReason::DescriptionTooLong
    );
    assert!(
        one(serde_json::json!({
            "name": "d", "statement": "RETURN 1",
            "description": "é".repeat(MAX_DESCRIPTION_CHARS),
        }))
        .unwrap()
        .skipped
        .is_empty(),
        "at the bound is fine"
    );
    assert_eq!(
        skipped(serde_json::json!({"name": "s", "statement": " \n "})),
        SkipReason::EmptyStatement
    );
    assert_eq!(
        skipped(serde_json::json!({"name": "s", "statement": "x".repeat(MAX_STATEMENT_CHARS + 1)})),
        SkipReason::StatementTooLong
    );
    let many: Vec<serde_json::Value> = (0..=MAX_PARAMETERS)
        .map(|n| serde_json::json!({"name": format!("p{n}"), "value": {"type": "INTEGER", "value": n}}))
        .collect();
    assert_eq!(
        skipped(serde_json::json!({"name": "p", "statement": "RETURN 1", "parameters": many})),
        SkipReason::TooManyParameters
    );
    assert!(matches!(
        skipped(serde_json::json!({"name": 7, "statement": "RETURN 1"})),
        SkipReason::Malformed(_)
    ));
    assert!(matches!(
        skipped(serde_json::json!("just text")),
        SkipReason::Malformed(_)
    ));
}

#[test]
fn parameter_names_are_plain_and_listed_once() {
    for bad in ["", "$n", "two words", "a-b", "1st", "x\nRETURN 1"] {
        assert!(
            matches!(
                skipped(serde_json::json!({
                    "name": "p", "statement": "RETURN 1", "keeps_values": false,
                    "parameters": [{"name": bad}],
                })),
                SkipReason::BadParameterName(_)
            ),
            "{bad:?}"
        );
    }
    assert_eq!(
        skipped(serde_json::json!({
            "name": "p", "statement": "RETURN $n", "keeps_values": false,
            "parameters": [{"name": "n"}, {"name": "n"}],
        })),
        SkipReason::DuplicateParameter("n".into())
    );
    assert_eq!(
        skipped(serde_json::json!({
            "name": "p", "statement": "RETURN $n",
            "parameters": [{"name": "n"}],
        })),
        SkipReason::MissingValue("n".into()),
        "a query that keeps values needs each one"
    );
}

#[test]
fn graph_values_and_values_the_panel_cannot_hold_are_refused() {
    let node = Value::Node(Node {
        id: 1,
        labels: vec!["Person".into()],
        properties: Default::default(),
    });
    for value in [
        serde_json::to_value(&node).unwrap(),
        serde_json::json!({"type": "LIST", "value": [serde_json::to_value(&node).unwrap()]}),
        serde_json::json!({"type": "BYTES", "value": "00ff"}),
    ] {
        assert!(
            matches!(
                skipped(serde_json::json!({
                    "name": "p", "statement": "RETURN $v",
                    "parameters": [{"name": "v", "value": value}],
                })),
                SkipReason::UnsupportedValue { .. }
            ),
            "{value}"
        );
    }
    // Lists and maps nest only so deep.
    let mut deep = serde_json::json!({"type": "INTEGER", "value": 1});
    for _ in 0..=MAX_VALUE_DEPTH {
        deep = serde_json::json!({"type": "LIST", "value": [deep]});
    }
    assert_eq!(
        skipped(serde_json::json!({
            "name": "p", "statement": "RETURN $v",
            "parameters": [{"name": "v", "value": deep}],
        })),
        SkipReason::ValueTooDeep("v".into())
    );
    // A list of numbers, a date and a map are fine.
    let report = one(serde_json::json!({
        "name": "fine", "statement": "RETURN $l, $d, $m",
        "parameters": [
            {"name": "l", "value": {"type": "LIST", "value": [{"type": "INTEGER", "value": 1}]}},
            {"name": "d", "value": serde_json::to_value(Value::Date(Date {
                year: 2024,
                month: 5,
                day: 1,
            })).unwrap()},
            {"name": "m", "value": {"type": "MAP", "value": {"a": {"type": "STRING", "value": "b"}}}},
        ],
    }))
    .unwrap();
    assert_eq!(report.added.len(), 1, "{report:?}");
}

#[test]
fn a_query_that_keeps_no_values_takes_none_from_the_file() {
    let report = one(serde_json::json!({
        "name": "t", "statement": "RETURN $token", "keeps_values": false,
        "parameters": [{"name": "token", "value": {"type": "STRING", "value": "secret"}}],
    }))
    .unwrap();
    let added = &report.added[0];
    assert!(added.parameters.is_empty());
    assert_eq!(added.parameter_names, ["token"]);
}

#[test]
fn a_name_the_library_has_is_numbered_and_reported() {
    let existing = vec![query("People"), query("People (2)")];
    let report = import_json(
        &file(serde_json::json!([
            {"name": " people ", "statement": "RETURN 1"},
            {"name": "PEOPLE", "statement": "RETURN 2"},
            {"name": "x".repeat(MAX_SAVED_NAME), "statement": "RETURN 3"},
            {"name": "x".repeat(MAX_SAVED_NAME), "statement": "RETURN 4"},
            {"name": "Fresh", "statement": "RETURN 5"},
        ])),
        &existing,
    )
    .unwrap();
    let names: Vec<&str> = report.added.iter().map(|q| q.name.as_str()).collect();
    let long = "x".repeat(MAX_SAVED_NAME);
    let long_2 = format!("{} (2)", "x".repeat(MAX_SAVED_NAME - 4));
    assert_eq!(
        names,
        [
            "people (3)",
            "PEOPLE (4)",
            long.as_str(),
            long_2.as_str(),
            "Fresh"
        ]
    );
    assert_eq!(
        report.renamed,
        [
            ("people".to_owned(), "people (3)".to_owned()),
            ("PEOPLE".to_owned(), "PEOPLE (4)".to_owned()),
            (long.clone(), long_2.clone()),
        ]
    );
    for name in names {
        assert!(name.chars().count() <= MAX_SAVED_NAME);
    }
    let words = report.words();
    assert!(words.starts_with("5 queries were added to the library; nothing was run."));
    assert!(words.contains("people is kept as people (3): the library had that name."));
}

#[test]
fn the_report_names_what_was_left_out() {
    let report = import_json(
        &file(serde_json::json!([
            {"statement": "RETURN 1"},
            {"name": "ok", "statement": "RETURN 1"},
            {"name": "bad\nname", "statement": ""},
        ])),
        &[],
    )
    .unwrap();
    assert_eq!(report.added.len(), 1);
    assert_eq!(report.skipped.len(), 2);
    assert_eq!(report.skipped[0].0, "query 1");
    assert_eq!(report.skipped[1].0, "bad\\nname", "shown on one line");
    let words = report.words();
    assert!(words.starts_with("1 query was added"), "{words}");
    assert!(words.contains("bad\\nname was left out: its statement is empty."));
    assert_eq!(
        ImportReport::default().words(),
        "No query was added to the library."
    );
}

#[test]
fn a_staged_move_returns_the_validated_source_and_destination() {
    let saved = vec![query("First"), with_values("  Second ")];
    let mut library = vec![query("Other"), query("Third")];
    let moved = transfer_to_library(&saved, &mut library, " second ", Transfer::Move).unwrap();
    assert_eq!(moved.name, "Second");
    let movement = moved.movement.unwrap();
    assert_eq!(movement.source, saved[1]);
    assert_eq!(movement.destination, library[2]);
    assert_eq!(movement.destination.name, "Second");
    let copied = transfer_to_library(&saved, &mut library, "first", Transfer::Copy).unwrap();
    assert_eq!(copied.name, "First");
    assert_eq!(copied.movement, None);
}
