//! Property rows, marks, filters, date reading and profile statements
//! (issue #20). No store: the catalogs are built by hand.

use super::*;
use crate::result::{Date, DateTime, LocalTime, Tz, Value, Vector, readable_datetime};
use crate::session::RunOptions;
use crate::vectors::VectorData;

fn prop(name: &str, types: &[&str], mandatory: Option<bool>) -> PropertyEntry {
    PropertyEntry {
        name: name.into(),
        types: types.iter().map(|t| (*t).to_owned()).collect(),
        mandatory,
    }
}

fn catalog() -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(30),
        relationships: Count::Known(5),
        labels: vec![
            LabelEntry {
                name: "Event".into(),
                count: Count::Known(20),
                properties: vec![
                    prop("code", &["INTEGER NOT NULL", "STRING NOT NULL"], Some(true)),
                    prop("id", &["INTEGER NOT NULL"], Some(true)),
                    prop("note", &["STRING", "STRING NOT NULL"], Some(false)),
                ],
            },
            LabelEntry {
                name: "Person".into(),
                count: Count::Known(10),
                properties: vec![prop("id", &["INTEGER NOT NULL"], Some(true))],
            },
        ],
        relationship_types: vec![RelationshipTypeEntry {
            name: "KNOWS".into(),
            count: Count::Known(5),
            properties: vec![prop("id", &["INTEGER NOT NULL"], None)],
        }],
        indexes: vec![IndexEntry {
            name: "event_id".into(),
            kind: IndexKind::Range,
            entity: EntityKind::Node,
            labels_or_types: vec!["Event".into()],
            properties: vec!["id".into()],
        }],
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
fn rows_list_labels_then_types_with_their_marks() {
    let rows = property_rows(&catalog());
    let listed: Vec<(String, &str, &[Mark])> = rows
        .iter()
        .map(|r| (r.owner.display(), r.property.as_str(), r.marks.as_slice()))
        .collect();
    assert_eq!(
        listed,
        [
            (":Event".to_owned(), "code", &[Mark::MixedTypes][..]),
            (":Event".to_owned(), "id", &[Mark::Indexed][..]),
            // `STRING` and `STRING NOT NULL` are one type.
            (":Event".to_owned(), "note", &[][..]),
            (":Person".to_owned(), "id", &[Mark::Constrained][..]),
            // The node index on `id` does not cover a relationship's `id`.
            ("[:KNOWS]".to_owned(), "id", &[][..]),
        ]
    );
    assert_eq!(rows[0].mandatory, Some(true));
    assert_eq!(rows[2].mandatory, Some(false));
    assert_eq!(rows[4].mandatory, None);
    assert_eq!(rows[4].owner, Owner::RelationshipType("KNOWS".into()));
    assert_eq!(rows[4].owner.entity(), EntityKind::Relationship);
}

#[test]
fn an_index_and_a_constraint_on_one_property_give_both_marks() {
    let mut catalog = catalog();
    catalog.indexes.push(IndexEntry {
        name: "person_id_unique".into(),
        kind: IndexKind::Range,
        entity: EntityKind::Node,
        labels_or_types: vec!["Person".into()],
        properties: vec!["id".into()],
    });
    let rows = property_rows(&catalog);
    assert_eq!(rows[3].marks, [Mark::Indexed, Mark::Constrained]);
}

#[test]
fn a_cold_catalog_has_no_rows() {
    let mut catalog = catalog();
    catalog.labels.clear();
    catalog.relationship_types.clear();
    assert!(property_rows(&catalog).is_empty());
}

#[test]
fn base_types_drop_not_null_only_at_the_end() {
    assert_eq!(base_type("STRING NOT NULL"), "STRING");
    assert_eq!(base_type("STRING"), "STRING");
    assert_eq!(
        base_type("LIST<FLOAT NOT NULL> NOT NULL"),
        "LIST<FLOAT NOT NULL>"
    );
    assert_eq!(
        base_types(&[
            "STRING".into(),
            "INTEGER NOT NULL".into(),
            "STRING NOT NULL".into()
        ]),
        ["INTEGER", "STRING"]
    );
}

#[test]
fn rows_filter_by_owner_and_search_without_case() {
    let rows = property_rows(&catalog());
    assert_eq!(filter_rows(&rows, None, ""), [0, 1, 2, 3, 4]);
    assert_eq!(filter_rows(&rows, None, "   "), [0, 1, 2, 3, 4]);
    assert_eq!(filter_rows(&rows, Some("Event"), ""), [0, 1, 2]);
    assert_eq!(filter_rows(&rows, None, "ID"), [1, 3, 4]);
    assert_eq!(filter_rows(&rows, Some("Person"), "i"), [3]);
    assert_eq!(filter_rows(&rows, Some("KNOWS"), "co"), Vec::<usize>::new());
    assert_eq!(filter_rows(&rows, Some("Nobody"), ""), Vec::<usize>::new());
    assert_eq!(
        owners(&rows),
        [
            Owner::Label("Event".into()),
            Owner::Label("Person".into()),
            Owner::RelationshipType("KNOWS".into())
        ]
    );
}

#[test]
fn iso_dates_and_date_times_read_as_dates() {
    for text in [
        "2024-01-08",
        "2024-02-29",
        "2000-02-29",
        "2024-12-31T23:59",
        "2024-12-31T23:59:59",
        "2024-12-31 08:00:00",
        "2024-12-31T23:59:59.123",
        "2024-12-31T23:59:59.123456789Z",
        "2024-01-08T09:30:00+05:30",
        "2024-01-08T09:30:00-0800",
        "2024-01-08T09:30+01",
        "2024-01-08T09:30:00+09:00[Asia/Tokyo]",
        "2024-01-08T09:30Z[UTC]",
    ] {
        assert!(reads_as_date(text), "{text}");
    }
    for text in [
        "",
        "2024",
        "2024-1-8",
        "2024/01/08",
        "08-01-2024",
        "2023-02-29",
        "1900-02-29",
        "2024-13-01",
        "2024-04-31",
        "2024-00-10",
        "2024-01-00",
        "2024-01-08x",
        "2024-01-08T",
        "2024-01-08T24:00",
        "2024-01-08T09:60",
        "2024-01-08T09:30:61",
        "2024-01-08T09:30:00.",
        "2024-01-08T09:30:00+25:00",
        "2024-01-08T09:30:00+05:99",
        "2024-01-08T09:30[]",
        "2024-01-08T09:30 later",
        " 2024-01-08",
        "EV-1",
        "https://example.org/2024-01-08",
        "２０２４-01-08",
    ] {
        assert!(!reads_as_date(text), "{text}");
    }
}

fn row(owner: Owner, property: &str, types: &[&str]) -> PropertyRow {
    PropertyRow {
        owner,
        property: property.into(),
        types: types.iter().map(|t| (*t).to_owned()).collect(),
        mandatory: None,
        marks: Vec::new(),
    }
}

#[test]
fn statements_quote_the_owner_and_pass_the_property_as_a_parameter() {
    let odd = row(
        Owner::Label("My `odd` Label".into()),
        "weird name`) RETURN 1 //",
        &["STRING NOT NULL"],
    );
    let statements = profile_statements(&odd);
    assert_eq!(statements.len(), 4, "counts, distinct, lengths, texts");
    for (statement, params) in &statements {
        assert!(
            statement.starts_with("MATCH (n:`My ``odd`` Label`) WITH n LIMIT $sample "),
            "{statement}"
        );
        assert!(!statement.contains("weird"), "{statement}");
        assert!(statement.contains("n[$property]"), "{statement}");
        assert!(statement.contains("LIMIT $sample"), "{statement}");
        assert_eq!(
            params.get("property"),
            Some(&Value::String("weird name`) RETURN 1 //".into()))
        );
        assert_eq!(
            params.get("sample"),
            Some(&Value::Integer(PROFILE_SAMPLE as i64))
        );
        // Every parameter the statement names is given, and no other.
        let mut named: Vec<&str> = statement
            .split('$')
            .skip(1)
            .map(|rest| {
                rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .next()
                    .unwrap_or_default()
            })
            .collect();
        named.sort_unstable();
        named.dedup();
        let given: Vec<&str> = params.keys().map(String::as_str).collect();
        assert_eq!(named, given, "{statement}");
    }
    assert_eq!(
        statements[1].1.get("cap"),
        Some(&Value::Integer(DISTINCT_CAP as i64 + 1))
    );
    assert_eq!(
        statements[3].1.get("texts"),
        Some(&Value::Integer(TEXT_SAMPLE as i64))
    );
}

#[test]
fn which_statements_run_follows_the_types_seen() {
    let rel = row(
        Owner::RelationshipType("HELD_IN".into()),
        "since",
        &["DATE NOT NULL"],
    );
    let statements = profile_statements(&rel);
    assert_eq!(statements.len(), 3, "counts, distinct, range");
    assert!(
        statements[0]
            .0
            .starts_with("MATCH ()-[n:`HELD_IN`]->() WITH n LIMIT $sample")
    );
    assert!(statements[2].0.contains("WHERE v IS :: DATE RETURN min(v)"));

    // Numbers win the range over dates; strings add lengths and a sample.
    let mixed = row(
        Owner::Label("Event".into()),
        "code",
        &["DATE", "INTEGER NOT NULL", "STRING NOT NULL"],
    );
    let statements = profile_statements(&mixed);
    assert_eq!(statements.len(), 5);
    assert!(statements[2].0.contains("v IS :: INTEGER OR v IS :: FLOAT"));
    assert!(statements[3].0.contains("min(size(v))"));
    assert!(statements[4].0.ends_with("RETURN v LIMIT $texts"));

    let vectors = row(
        Owner::Label("Item".into()),
        "embedding",
        &["VECTOR<FLOAT32 NOT NULL>(8) NOT NULL"],
    );
    let statements = profile_statements(&vectors);
    assert_eq!(statements.len(), 3);
    assert!(statements[2].0.ends_with("RETURN v LIMIT $vectors"));
    assert_eq!(
        statements[2].1.get("vectors"),
        Some(&Value::Integer(PROFILE_VECTOR_SAMPLE as i64))
    );

    // A type with nothing more to read: counts and distinct only.
    let flag = row(Owner::Label("Event".into()), "flag", &["BOOLEAN NOT NULL"]);
    assert_eq!(profile_statements(&flag).len(), 2);
}

#[test]
fn profiles_always_run_with_a_timeout_and_no_row_limit() {
    let options = RunOptions::unguarded().as_background();
    assert_eq!(options.timeout, Some(CATALOG_TIMEOUT));
    assert_eq!(options.row_limit, None);
    assert_eq!(options.safe_mode, Some(false));

    let given = RunOptions {
        timeout: Some(std::time::Duration::from_secs(5)),
        row_limit: Some(10),
        safe_mode: Some(true),
        namespace: crate::session::Namespace::System,
    };
    let options = given.as_background();
    assert_eq!(options.timeout, Some(std::time::Duration::from_secs(5)));
    assert_eq!(options.row_limit, None);
    assert_eq!(options.safe_mode, Some(true));
    assert_eq!(options.namespace, crate::session::Namespace::Data);
}

#[test]
fn date_as_text_is_added_to_the_marks_once_profiled() {
    let mut r = row(
        Owner::Label("Event".into()),
        "reported",
        &["STRING NOT NULL"],
    );
    r.marks = vec![Mark::Indexed];
    assert_eq!(marks_with(&r, None), [Mark::Indexed]);
    let profile = Profile {
        date_as_text: true,
        ..Profile::default()
    };
    assert_eq!(
        marks_with(&r, Some(&profile)),
        [Mark::Indexed, Mark::DateAsText]
    );
    assert_eq!(Mark::DateAsText.words(), "date stored as text");
    assert_eq!(Mark::MixedTypes.words(), "mixed types");
}

#[test]
fn vectors_give_their_common_dimension_and_sparse_share() {
    assert_eq!(vector_profile(&[]), None);
    let dense = VectorData::from_value(&Value::Vector(Vector::float32(&[1.; 8]))).unwrap();
    let mut one_hot = [0f32; 8];
    one_hot[3] = 1.;
    let sparse = VectorData::from_value(&Value::Vector(Vector::float32(&one_hot))).unwrap();
    let short = VectorData::from_value(&Value::Vector(Vector::float32(&[1.; 4]))).unwrap();
    let profile = vector_profile(&[dense.clone(), sparse, dense, short]).unwrap();
    assert_eq!(profile.dimension, 8);
    assert!((profile.sparse_share - 0.25).abs() < 1e-9);
}

#[test]
fn the_profile_reads_in_words() {
    let owner = Owner::Label("Event".into());
    let profile = Profile {
        sampled: 20,
        present: 17,
        distinct: 17,
        min: Some(Value::Integer(202_402)),
        max: Some(Value::Integer(202_512)),
        length: Some((4, 5)),
        ..Profile::default()
    };
    assert_eq!(
        share_text(&profile, &owner, Count::Known(20)),
        "85% of 20 nodes"
    );
    assert_eq!(
        share_text(&profile, &owner, Count::Unknown),
        "85% of 20 nodes"
    );
    let sampled = Profile {
        sampled: PROFILE_SAMPLE,
        present: 1,
        ..Profile::default()
    };
    assert_eq!(
        share_text(&sampled, &owner, Count::Known(25_000)),
        "<1% of a sample of 10,000"
    );
    assert_eq!(
        share_text(
            &Profile::default(),
            &Owner::RelationshipType("R".into()),
            Count::Known(0)
        ),
        "No relationships"
    );
    assert_eq!(
        profile_details(&profile, None),
        "17 distinct · 202402 to 202512 · length 4 to 5"
    );
    let dates = Profile {
        sampled: 2,
        present: 2,
        distinct: 2,
        distinct_capped: false,
        min: Some(Value::Date(Date {
            year: 2024,
            month: 1,
            day: 8,
        })),
        max: Some(Value::Date(Date {
            year: 2024,
            month: 1,
            day: 8,
        })),
        ..Profile::default()
    };
    assert_eq!(profile_details(&dates, None), "2 distinct · 8 Jan 2024");
    let capped = Profile {
        sampled: 5_000,
        present: 5_000,
        distinct: DISTINCT_CAP,
        distinct_capped: true,
        vector: Some(VectorProfile {
            dimension: 8,
            sparse_share: 0.05,
        }),
        ..Profile::default()
    };
    assert_eq!(
        profile_details(&capped, None),
        "over 1,000 distinct · 8 dimensions, 5% sparse"
    );
    assert_eq!(range_text(&Value::String("a".into()), None), None);
    assert_eq!(
        range_text(&Value::String("a".into()), Some(Tz::Asia__Tokyo)),
        None
    );
}

fn utc(day: u8, hour: u8, minute: u8) -> DateTime {
    DateTime {
        date: Date {
            year: 2026,
            month: 12,
            day,
        },
        time: LocalTime {
            hour,
            minute,
            second: 0,
            nanosecond: 0,
        },
        offset_seconds: 0,
        zone: None,
    }
}

#[test]
fn zoned_date_times_read_on_the_zone_given() {
    // Issue #294: the earliest and latest of a ZONED DATETIME read on the
    // device's clock, which the app passes in; the core never reads it.
    let earliest = utc(1, 4, 30);
    let latest = utc(31, 23, 30);
    let profile = Profile {
        sampled: 3,
        present: 3,
        distinct: 3,
        distinct_capped: false,
        min: Some(Value::DateTime(earliest.clone())),
        max: Some(Value::DateTime(latest.clone())),
        ..Profile::default()
    };
    assert_eq!(
        profile_details(&profile, Some(Tz::Asia__Tokyo)),
        "3 distinct · 1 Dec 2026, 13:30 +09:00 to 1 Jan 2027, 08:30 +09:00"
    );
    assert_eq!(
        range_text(
            &Value::DateTime(latest.clone()),
            Some(Tz::America__New_York)
        ),
        Some("31 Dec 2026, 18:30 -05:00".to_owned())
    );
    // With no zone, as stored, as before.
    assert_eq!(
        profile_details(&profile, None),
        format!(
            "3 distinct · {} to {}",
            readable_datetime(&earliest),
            readable_datetime(&latest)
        )
    );
    // Values that carry no zone are untouched by one.
    let date = Value::Date(Date {
        year: 2024,
        month: 1,
        day: 8,
    });
    assert_eq!(
        range_text(&date, Some(Tz::Asia__Tokyo)),
        range_text(&date, None)
    );
}
