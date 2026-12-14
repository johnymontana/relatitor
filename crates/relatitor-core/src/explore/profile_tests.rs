//! The type profiler's rules and statements (issue #40). No store: the
//! samples and catalogs are written by hand. `tests/type_profile.rs` runs the
//! profiler on the fixtures.

use super::profile::*;
use crate::catalog::{
    Catalog, CatalogSource, Count, LabelEntry, Owner, PropertyEntry, RelationshipTypeEntry,
};
use crate::result::{Value, Vector, VectorCoordinateType};
use crate::vectors::VectorStorage;

fn types(list: &[&str]) -> Vec<String> {
    list.iter().map(|t| (*t).to_owned()).collect()
}

#[test]
fn declared_types_choose_the_probe() {
    assert_eq!(probe(&types(&["POINT NOT NULL"])), Probe::Point);
    assert_eq!(probe(&types(&["DATE NOT NULL"])), Probe::Date);
    assert_eq!(
        probe(&types(&["ZONED DATETIME NOT NULL"])),
        Probe::DateTime { zoned: true }
    );
    assert_eq!(
        probe(&types(&["LOCAL DATETIME"])),
        Probe::DateTime { zoned: false }
    );
    assert_eq!(probe(&types(&["STRING", "STRING NOT NULL"])), Probe::Text);
    assert_eq!(probe(&types(&["INTEGER NOT NULL"])), Probe::Integer);
    assert_eq!(
        probe(&types(&["VECTOR<FLOAT32 NOT NULL>(8) NOT NULL"])),
        Probe::DeclaredVector(VectorCoordinateType::Float32, Some(8))
    );
    assert_eq!(
        probe(&types(&["LIST<FLOAT NOT NULL> NOT NULL"])),
        Probe::SampledVector
    );
    assert_eq!(probe(&types(&["VECTOR<WHAT>(3)"])), Probe::SampledVector);
    // Mixed types, and types no lens reads, are plain.
    assert_eq!(
        probe(&types(&["INTEGER NOT NULL", "STRING NOT NULL"])),
        Probe::Plain
    );
    assert_eq!(probe(&types(&["FLOAT NOT NULL"])), Probe::Plain);
    assert_eq!(probe(&types(&["BOOLEAN"])), Probe::Plain);
    assert_eq!(probe(&types(&["LOCAL TIME"])), Probe::Plain);
    assert_eq!(probe(&types(&[])), Probe::Plain);
}

#[test]
fn vector_types_are_parsed() {
    assert_eq!(
        parse_vector_type("VECTOR<FLOAT32 NOT NULL>(8)"),
        Some((VectorCoordinateType::Float32, Some(8)))
    );
    assert_eq!(
        parse_vector_type("VECTOR<INTEGER8>(1536)"),
        Some((VectorCoordinateType::Integer8, Some(1536)))
    );
    assert_eq!(
        parse_vector_type("VECTOR<FLOAT>"),
        Some((VectorCoordinateType::Float64, None))
    );
    assert_eq!(parse_vector_type("VECTOR<NOPE>(2)"), None);
    assert_eq!(parse_vector_type("LIST<FLOAT>"), None);
    assert_eq!(parse_vector_type("VECTOR"), None);
}

#[test]
fn links_and_image_links() {
    let urls = ["https://example.org/events/0", "http://example.org/a"];
    assert_eq!(classify_strings(&urls), PropertyKind::Url);
    let images = [
        "https://example.org/images/lisbon.jpg",
        "https://example.org/images/tokyo.PNG?size=2",
        "HTTPS://example.org/x/y.webp#top",
    ];
    assert_eq!(classify_strings(&images), PropertyKind::ImageUrl);
    // A host that ends like an image is not a path.
    assert_eq!(
        classify_strings(&["https://example.png"]),
        PropertyKind::Url
    );
    // Nine links in ten is enough; empty strings do not count.
    let mut most: Vec<String> = (0..9).map(|i| format!("https://e.org/{i}")).collect();
    most.push("not a link".into());
    most.push(String::new());
    assert_eq!(classify_strings(&most), PropertyKind::Url);
    // Eight in ten is not.
    let mut fewer: Vec<String> = (0..8).map(|i| format!("https://e.org/{i}")).collect();
    fewer.extend(["a".to_owned(), "b".to_owned()]);
    assert_eq!(classify_strings(&fewer), PropertyKind::Plain);
    // `ftp:` and a bare host are not links.
    assert_eq!(
        classify_strings(&["ftp://e.org/a", "example.org"]),
        PropertyKind::Plain
    );
}

#[test]
fn text_dates_count_what_did_not_parse() {
    // The lens fixture's Record.noted: eighteen ISO dates and six that do
    // not parse, the empty string among them.
    let mut noted: Vec<String> = (1..=18).map(|d| format!("2020-01-{d:02}")).collect();
    noted.extend(
        [
            "spring 2024",
            "31/02/2024",
            "2024-13-01",
            "2023-02-29",
            "n.d.",
            "",
        ]
        .map(str::to_owned),
    );
    assert_eq!(
        classify_strings(&noted),
        PropertyKind::TextDate { unparsed: 6 }
    );
    assert_eq!(
        classify_strings(&["2024-01-08", "2024-02-15T09:30:00Z"]),
        PropertyKind::TextDate { unparsed: 0 }
    );
    // Half of the non-empty strings is enough; fewer is not.
    assert_eq!(
        classify_strings(&["2024-01-08", "soon"]),
        PropertyKind::TextDate { unparsed: 1 }
    );
    assert_eq!(
        classify_strings(&["2024-01-08", "soon", "later"]),
        PropertyKind::Plain
    );
}

#[test]
fn long_text_by_median_or_longest() {
    let long = "x".repeat(LONG_TEXT_MAX);
    assert_eq!(
        classify_strings(&[long.as_str(), "a", "b"]),
        PropertyKind::LongText
    );
    let medium = "y".repeat(LONG_TEXT_MEDIAN);
    assert_eq!(
        classify_strings(&[medium.as_str(), medium.as_str(), "short"]),
        PropertyKind::LongText
    );
    let below = "z".repeat(LONG_TEXT_MEDIAN - 1);
    assert_eq!(
        classify_strings(&[below.as_str(), below.as_str(), "short"]),
        PropertyKind::Plain
    );
    // Characters, not bytes.
    let accented = "é".repeat(LONG_TEXT_MEDIAN - 1);
    assert_eq!(classify_strings(&[accented.as_str()]), PropertyKind::Plain);
}

#[test]
fn no_strings_is_plain() {
    assert_eq!(classify_strings::<&str>(&[]), PropertyKind::Plain);
    assert_eq!(classify_strings(&["", "  "]), PropertyKind::Plain);
    assert_eq!(classify_strings(&["Lisbon", "Tokyo"]), PropertyKind::Plain);
}

#[test]
fn integers_read_as_years_only_inside_the_range() {
    assert_eq!(
        classify_integers(Some(2024), Some(2025)),
        PropertyKind::YearInteger
    );
    assert_eq!(
        classify_integers(Some(1000), Some(2100)),
        PropertyKind::YearInteger
    );
    // The lens fixture's Member.id, 0 to 1999.
    assert_eq!(classify_integers(Some(0), Some(1999)), PropertyKind::Plain);
    // yyyymm codes.
    assert_eq!(
        classify_integers(Some(202_402), Some(202_512)),
        PropertyKind::Plain
    );
    assert_eq!(
        classify_integers(Some(999), Some(2000)),
        PropertyKind::Plain
    );
    assert_eq!(
        classify_integers(Some(2000), Some(2101)),
        PropertyKind::Plain
    );
    assert_eq!(classify_integers(None, None), PropertyKind::Plain);
}

#[test]
fn float_lists_are_vectors_only_when_every_one_is() {
    let list = |n: usize| Value::List((0..n).map(|i| Value::Float(i as f64)).collect());
    assert_eq!(
        classify_vectors(&[list(8), list(8)]),
        PropertyKind::Vector {
            storage: VectorStorage::List,
            dimension: Some(8)
        }
    );
    assert_eq!(classify_vectors(&[list(8), list(3)]), PropertyKind::Plain);
    let with_null = Value::List(
        (0..8)
            .map(|i| {
                if i == 3 {
                    Value::Null
                } else {
                    Value::Float(1.)
                }
            })
            .collect(),
    );
    assert_eq!(classify_vectors(&[with_null]), PropertyKind::Plain);
    assert_eq!(classify_vectors(&[]), PropertyKind::Plain);
    let vector = Value::Vector(Vector::float32(&[0.5; 4]));
    assert_eq!(
        classify_vectors(&[vector]),
        PropertyKind::Vector {
            storage: VectorStorage::Vector(VectorCoordinateType::Float32),
            dimension: Some(4)
        }
    );
}

fn prop(name: &str, list: &[&str]) -> PropertyEntry {
    PropertyEntry {
        name: name.into(),
        types: types(list),
        mandatory: Some(true),
    }
}

fn catalog() -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(3),
        relationships: Count::Known(1),
        labels: vec![LabelEntry {
            name: "Odd `Label`".into(),
            count: Count::Known(3),
            properties: vec![
                prop("where it is", &["POINT NOT NULL"]),
                prop("on", &["DATE NOT NULL"]),
                prop("note", &["STRING"]),
                prop("year", &["INTEGER NOT NULL"]),
                prop("list", &["LIST<FLOAT NOT NULL> NOT NULL"]),
                prop("vec", &["VECTOR<FLOAT32 NOT NULL>(4) NOT NULL"]),
                prop("flag", &["BOOLEAN NOT NULL"]),
            ],
        }],
        relationship_types: vec![RelationshipTypeEntry {
            name: "ROAD".into(),
            count: Count::Known(1),
            properties: vec![prop("opened", &["DATE NOT NULL"])],
        }],
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

/// Every statement starts from a bounded sample, takes the property name as
/// a parameter, and returns either an aggregate or a capped number of rows.
#[test]
fn every_statement_is_bounded_and_parameterized() {
    let statements = planned_statements(&catalog());
    // One count per property, plus a probe for all but the declared vector
    // and the boolean.
    assert_eq!(statements.len(), 8 + 6);
    for (text, params) in &statements {
        assert!(text.contains(" LIMIT $sample "), "{text}");
        assert!(
            text.starts_with("MATCH (n:`Odd ``Label```) ")
                || text.starts_with("MATCH ()-[n:`ROAD`]->() "),
            "{text}"
        );
        assert!(text.contains("n[$property]"), "{text}");
        assert!(
            !text.contains("where it is") && !text.contains("note"),
            "{text}"
        );
        assert!(params.contains_key("property") && params.contains_key("sample"));
        let aggregate = text.contains("count(") || text.contains("min(v)");
        let capped = text.ends_with("LIMIT $srids")
            || text.ends_with("LIMIT $texts")
            || text.ends_with("LIMIT $vectors");
        assert!(aggregate || capped, "{text}");
        for (name, value) in params {
            if name != "property" {
                assert!(matches!(value, Value::Integer(n) if *n > 0), "{name}");
            }
        }
    }
    let point = statements
        .iter()
        .find(|(text, _)| text.contains("v.srid"))
        .expect("a point probe");
    assert_eq!(
        point.1.get("property"),
        Some(&Value::String("where it is".into()))
    );
    assert_eq!(point.1.get("srids"), Some(&Value::Integer(SRID_CAP as i64)));
}

#[test]
fn lookups_find_points_dates_vectors_and_one_property() {
    let entry = |owner: Owner, property: &str, kind: PropertyKind| PropertyType {
        owner,
        property: property.into(),
        kind,
        sampled: 10,
        present: 5,
        share: 0.5,
        category_coverage: 0.,
        date_range: None,
    };
    let place = Owner::Label("Place".into());
    let road = Owner::RelationshipType("ROAD".into());
    let profile = TypeProfile {
        properties: vec![
            entry(
                place.clone(),
                "location",
                PropertyKind::Point { srids: vec![4326] },
            ),
            entry(place.clone(), "name", PropertyKind::Plain),
            entry(road.clone(), "opened", PropertyKind::Date),
            entry(place.clone(), "at", PropertyKind::DateTime { zoned: true }),
            entry(
                place.clone(),
                "noted",
                PropertyKind::TextDate { unparsed: 0 },
            ),
            entry(
                place.clone(),
                "embedding",
                PropertyKind::Vector {
                    storage: VectorStorage::List,
                    dimension: Some(8),
                },
            ),
        ],
        document: None,
    };
    let names = |it: Vec<&PropertyType>| -> Vec<String> {
        it.into_iter().map(|p| p.property.clone()).collect()
    };
    assert_eq!(names(profile.points().collect()), ["location"]);
    assert_eq!(names(profile.dates().collect()), ["opened", "at"]);
    assert_eq!(names(profile.vectors().collect()), ["embedding"]);
    assert_eq!(
        profile.of(&road, "opened").map(|p| &p.kind),
        Some(&PropertyKind::Date)
    );
    assert!(profile.of(&place, "opened").is_none());
    assert!(profile.of(&road, "missing").is_none());
}

#[test]
fn vector_colour_prefers_compact_categories_and_falls_back_to_label() {
    use super::scatter::{colours, default_colour};
    let entry = |property: &str, values: &[String]| PropertyType {
        owner: Owner::Label("Article".into()),
        property: property.into(),
        kind: PropertyKind::Plain,
        sampled: values.len() as u64,
        present: values.len() as u64,
        share: 1.,
        date_range: None,
        category_coverage: category_coverage(values),
    };
    let abstract_text: Vec<_> = (0..200)
        .map(|i| format!("A long article about a different topic {i}"))
        .collect();
    let unique: Vec<_> = (0..200).map(|i| i.to_string()).collect();
    let mut profile = TypeProfile {
        properties: vec![
            entry("abstract", &abstract_text),
            entry("id", &unique),
            entry("source", &vec![String::from("NYT"); 200]),
        ],
        ..Default::default()
    };
    assert_eq!(default_colour(&profile, "Article"), None);
    let section: Vec<_> = (0..200).map(|i| format!("Section {}", i % 8)).collect();
    profile.properties.push(entry("section", &section));
    assert_eq!(
        default_colour(&profile, "Article").as_deref(),
        Some("section")
    );
    assert_eq!(default_colour(&profile, "Other"), None);
    assert_eq!(
        colours(&profile, "Article"),
        ["abstract", "id", "source", "section"]
    );
}

#[test]
fn a_nearly_constant_colour_does_not_outrank_balanced_sections() {
    let mut source = vec![String::from("NYT"); 200];
    source[0] = "Other".into();
    source[1] = "Other".into();
    let section: Vec<_> = (0..200).map(|i| format!("Section {}", i % 8)).collect();
    assert_eq!(category_coverage(&source), 0.);
    assert!(category_coverage(&section) > category_coverage(&source));
    source[..20].fill("Other".into());
    assert_eq!(category_coverage(&source), 1.);
}
