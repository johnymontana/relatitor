//! Completion: the context at the cursor, the items for it, and the engine's
//! function and procedure lists.

use std::collections::BTreeMap;
use std::time::Duration;

use super::*;
use crate::engine::RelateEngine;
use crate::session::{DEFAULT_TIMEOUT, Location, Namespace};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn routine(name: &str, description: &str) -> Routine {
    Routine {
        name: name.into(),
        description: description.into(),
    }
}

/// A source like the `basic` fixture's, with a few odd names.
fn source() -> CompletionSource {
    let mut label_properties = BTreeMap::new();
    label_properties.insert("City".into(), names(&["country", "name"]));
    label_properties.insert("Company".into(), names(&["founded", "id", "name"]));
    label_properties.insert("Person".into(), names(&["active", "age", "id", "name"]));
    label_properties.insert("My Label".into(), names(&["first name"]));
    let mut type_properties = BTreeMap::new();
    type_properties.insert("WORKS_AT".into(), names(&["since"]));
    CompletionSource {
        labels: names(&["City", "Company", "My Label", "Order", "Person"]),
        relationship_types: names(&["KNOWS", "LIVES_IN", "WORKS_AT"]),
        label_properties,
        type_properties,
        functions: vec![
            routine("coalesce", "The first value that is not null."),
            routine("count", "Counts rows.\nMore."),
            routine("date.truncate", "Truncates a date."),
        ],
        procedures: vec![
            routine("db.labels", "Lists the labels."),
            routine("db.schema.nodeTypeProperties", ""),
        ],
        parameters: names(&["limit", "name"]),
    }
}

/// The context and the word at the end of `text`.
fn at_end(text: &str) -> Option<(CompletionContext, String)> {
    context_at(text, text.len()).map(|(context, range)| (context, text[range].to_owned()))
}

fn labels_at_end(text: &str) -> Vec<String> {
    complete(&source(), text, text.len())
        .items
        .into_iter()
        .map(|item| item.label)
        .collect()
}

#[test]
fn the_context_comes_from_the_text_before_the_cursor() {
    use CompletionContext::*;
    let property = |variable: &str| Property {
        variable: variable.into(),
    };
    let table: &[(&str, Option<(CompletionContext, &str)>)] = &[
        ("MATCH (m:", Some((Label, ""))),
        ("MATCH (m:Per", Some((Label, "Per"))),
        ("MATCH (:Person|Comp", Some((Label, "Comp"))),
        ("MATCH (m) WHERE m:Pe", Some((Label, "Pe"))),
        ("MATCH (m:`My La", Some((Label, "`My La"))),
        ("MATCH ()-[r:", Some((RelationshipType, ""))),
        ("MATCH ()-[:WOR", Some((RelationshipType, "WOR"))),
        ("MATCH (m:Person) RETURN m.", Some((property("m"), ""))),
        ("MATCH (m:Person) RETURN m.na", Some((property("m"), "na"))),
        ("CALL db.schema.no", Some((property("db.schema"), "no"))),
        ("RETURN $", Some((Parameter, ""))),
        ("RETURN $li", Some((Parameter, "li"))),
        ("CALL db", Some((Procedure, "db"))),
        ("MATCH (n) RET", Some((General, "RET"))),
        ("MATCH (n) RETURN co", Some((General, "co"))),
        ("RETURN 'MATCH (m:", None),
        ("RETURN \"m.", None),
        ("// MATCH (m:", None),
        ("/* m.", None),
        ("RETURN 1", None),
    ];
    for (text, expected) in table {
        let got = at_end(text);
        let expected = expected
            .as_ref()
            .map(|(context, word)| (context.clone(), (*word).to_owned()));
        assert_eq!(got, expected, "{text:?}");
    }
}

#[test]
fn the_cursor_can_be_inside_the_text() {
    let text = "MATCH (m:Pe) RETURN m";
    let (context, range) = context_at(text, "MATCH (m:Pe".len()).unwrap();
    assert_eq!(context, CompletionContext::Label);
    assert_eq!(&text[range], "Pe");
    // Past the end, or inside a character, is clamped.
    assert!(context_at("RETURN é", 100).is_some());
    assert!(context_at("RETURN é", "RETURN é".len() - 1).is_some());
}

#[test]
fn a_node_pattern_offers_the_labels() {
    assert_eq!(
        labels_at_end("MATCH (m:"),
        names(&["City", "Company", "My Label", "Order", "Person"])
    );
    assert_eq!(labels_at_end("MATCH (m:c"), names(&["City", "Company"]));
    assert_eq!(labels_at_end("MATCH (m:Per"), names(&["Person"]));
    assert_eq!(labels_at_end("MATCH (m:Zebra"), Vec::<String>::new());
}

#[test]
fn a_relationship_pattern_offers_the_types() {
    assert_eq!(
        labels_at_end("MATCH (a)-[r:"),
        names(&["KNOWS", "LIVES_IN", "WORKS_AT"])
    );
    assert_eq!(labels_at_end("MATCH (a)-[:L"), names(&["LIVES_IN"]));
}

#[test]
fn the_bound_labels_properties_come_first() {
    let text = "MATCH (p:Person)-[w:WORKS_AT]->(c:Company) RETURN p.";
    let found = complete(&source(), text, text.len());
    let labels: Vec<&str> = found.items.iter().map(|i| i.label.as_str()).collect();
    assert_eq!(&labels[..4], ["active", "age", "id", "name"]);
    assert_eq!(found.items[0].detail.as_deref(), Some("Person"));
    // Then every other property, once each.
    assert!(labels.contains(&"country"));
    assert!(labels.contains(&"since"));
    assert_eq!(labels.iter().filter(|l| **l == "name").count(), 1);

    let text = "MATCH (p:Person)-[w:WORKS_AT]->(c:Company) RETURN w.";
    assert_eq!(labels_at_end(text)[0], "since");
    let text = "MATCH (c:City) RETURN c.n";
    assert_eq!(labels_at_end(text), names(&["name"]));
    // A variable bound to nothing known: every property.
    let text = "MATCH (x) RETURN x.";
    assert!(labels_at_end(text).len() >= 8);
}

#[test]
fn bound_labels_reads_patterns_and_predicates() {
    let text =
        "MATCH (m:Person:Order)-[r:KNOWS|WORKS_AT]->(n) WHERE n:City OR m:`My Label` RETURN m";
    assert_eq!(
        bound_labels(text, "m"),
        (names(&["Person", "Order", "My Label"]), vec![])
    );
    assert_eq!(
        bound_labels(text, "r"),
        (vec![], names(&["KNOWS", "WORKS_AT"]))
    );
    assert_eq!(bound_labels(text, "n"), (names(&["City"]), vec![]));
    assert_eq!(bound_labels(text, "x"), (vec![], vec![]));
    assert_eq!(bound_labels(text, ""), (vec![], vec![]));
    // A map key with the same name is not a binding.
    assert_eq!(bound_labels("CREATE ({m: 1})", "m"), (vec![], vec![]));
}

#[test]
fn odd_names_are_quoted() {
    let text = "MATCH (m:My";
    let found = complete(&source(), text, text.len());
    assert_eq!(found.items[0].insert, "`My Label`");
    // A label that is a keyword is quoted too.
    let text = "MATCH (m:Or";
    assert_eq!(
        complete(&source(), text, text.len()).items[0].insert,
        "`Order`"
    );
    // A plain name is not.
    let text = "MATCH (m:Pe";
    assert_eq!(
        complete(&source(), text, text.len()).items[0].insert,
        "Person"
    );
    // A name begun with a backtick is quoted, replacing the backtick.
    let text = "MATCH (m:`Pe";
    let found = complete(&source(), text, text.len());
    assert_eq!(found.items[0].insert, "`Person`");
    assert_eq!(&text[found.replace], "`Pe");
    // A property with a space.
    let text = "MATCH (m:`My Label`) RETURN m.fi";
    let found = complete(&source(), text, text.len());
    assert_eq!(found.items[0].insert, "`first name`");
    assert_eq!(found.items[0].detail.as_deref(), Some("My Label"));
}

#[test]
fn the_replaced_range_is_the_word_before_the_cursor() {
    let text = "MATCH (m:Per) RETURN m";
    let cursor = "MATCH (m:Per".len();
    let found = complete(&source(), text, cursor);
    assert_eq!(found.replace, "MATCH (m:".len()..cursor);
    let text = "RETURN $li";
    let found = complete(&source(), text, text.len());
    assert_eq!(&text[found.replace.clone()], "li", "the $ stays");
    assert_eq!(found.items[0].insert, "limit");
}

#[test]
fn keywords_and_functions_complete_elsewhere() {
    assert_eq!(labels_at_end("MATCH (n) RET"), names(&["RETURN"]));
    assert_eq!(labels_at_end("MATCH (n) ret"), names(&["RETURN"]));
    let found = labels_at_end("MATCH (n) RETURN co");
    assert!(found.contains(&"CONTAINS".to_owned()));
    assert!(found.contains(&"count".to_owned()));
    assert!(found.contains(&"coalesce".to_owned()));
    assert!(
        !found.contains(&"db.labels".to_owned()),
        "no procedure here"
    );
    let text = "RETURN cou";
    let item = &complete(&source(), text, text.len()).items[0];
    assert_eq!(item.kind, ItemKind::Function);
    assert_eq!(
        item.detail.as_deref(),
        Some("Counts rows."),
        "the first line"
    );
}

#[test]
fn procedures_complete_after_call_and_by_namespace() {
    assert_eq!(
        labels_at_end("CALL db"),
        names(&["db.labels", "db.schema.nodeTypeProperties"])
    );
    let text = "CALL db.";
    let found = complete(&source(), text, text.len());
    assert_eq!(found.items[0].label, "labels");
    assert_eq!(found.items[0].kind, ItemKind::Procedure);
    assert_eq!(found.items[0].insert, "labels");
    // The namespace's routines come before the properties that also match.
    assert_eq!(
        labels_at_end("CALL db.schema.n"),
        names(&["nodeTypeProperties", "name"])
    );
    assert_eq!(labels_at_end("RETURN date.t")[0], "truncate");
}

#[test]
fn parameters_complete_without_the_one_being_typed() {
    assert_eq!(labels_at_end("RETURN $"), names(&["limit", "name"]));
    assert_eq!(labels_at_end("RETURN $n"), names(&["name"]));
    let source = source().with_parameters(names(&["na", "name", "na"]));
    assert_eq!(source.parameters, names(&["na", "name"]));
    let text = "RETURN $na";
    let found: Vec<String> = complete(&source, text, text.len())
        .items
        .into_iter()
        .map(|i| i.label)
        .collect();
    assert_eq!(found, names(&["name"]));
}

#[test]
fn strings_and_comments_offer_nothing() {
    for text in ["RETURN 'MATCH (m:", "// m.", "/* $", "RETURN \"CALL db"] {
        assert!(labels_at_end(text).is_empty(), "{text:?}");
    }
}

#[test]
fn the_fingerprint_follows_the_content() {
    let a = source();
    assert_eq!(a.fingerprint(), source().fingerprint());
    let b = source().with_parameters(names(&["other"]));
    assert_ne!(a.fingerprint(), b.fingerprint());
    let c = source().with_routines(Routines::default());
    assert_ne!(a.fingerprint(), c.fingerprint());
}

#[test]
fn a_catalog_becomes_a_source() {
    use crate::catalog::{CatalogSource, Count, LabelEntry, PropertyEntry, RelationshipTypeEntry};
    let property = |name: &str| PropertyEntry {
        name: name.into(),
        types: vec![],
        mandatory: None,
    };
    let catalog = Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(1),
        relationships: Count::Known(1),
        labels: vec![LabelEntry {
            name: "Person".into(),
            count: Count::Known(1),
            properties: vec![property("name")],
        }],
        relationship_types: vec![RelationshipTypeEntry {
            name: "KNOWS".into(),
            count: Count::Known(1),
            properties: vec![property("since")],
        }],
        indexes: vec![],
        constraints: vec![],
    };
    let source = CompletionSource::from_catalog(&catalog);
    assert_eq!(source.labels, names(&["Person"]));
    assert_eq!(source.relationship_types, names(&["KNOWS"]));
    assert_eq!(source.label_properties["Person"], names(&["name"]));
    assert_eq!(source.type_properties["KNOWS"], names(&["since"]));
    assert!(source.functions.is_empty() && source.parameters.is_empty());
}

#[test]
fn routine_loads_keep_the_timeout_and_safe_mode() {
    let options = RunOptions {
        timeout: None,
        row_limit: Some(10),
        safe_mode: Some(true),
        namespace: Namespace::System,
    }
    .as_background();
    assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
    assert_eq!(options.row_limit, None);
    assert_eq!(options.safe_mode, Some(true));
    assert_eq!(options.namespace, Namespace::Data);
    let kept = RunOptions {
        timeout: Some(Duration::from_secs(5)),
        ..RunOptions::default()
    }
    .as_background();
    assert_eq!(kept.timeout, Some(Duration::from_secs(5)));
}

/// Relate 1.6.0 lists its functions and procedures with these columns
/// (ADR-0045: an engine upgrade that changes them fails here).
#[test]
fn the_engine_lists_its_functions_and_procedures() {
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
    let options = RunOptions {
        safe_mode: Some(true),
        ..RunOptions::default()
    };
    let routines = load_routines(&session, options).wait().unwrap();
    let function = |name: &str| routines.functions.iter().find(|r| r.name == name);
    let procedure = |name: &str| routines.procedures.iter().find(|r| r.name == name);
    assert!(
        routines.functions.len() > 100,
        "{}",
        routines.functions.len()
    );
    assert!(
        routines.procedures.len() > 10,
        "{}",
        routines.procedures.len()
    );
    assert!(function("count").is_some());
    assert!(function("toUpper").is_some_and(|r| !r.description.is_empty()));
    assert!(procedure("db.labels").is_some());
    assert!(routines.functions.windows(2).all(|w| w[0].name < w[1].name));
}
