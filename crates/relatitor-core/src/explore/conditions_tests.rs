//! The filter bar's conditions (issue #396), with a hand-built catalog: no
//! store is opened.

use super::*;
use crate::catalog::{
    CatalogSource, Count, EntityKind, IndexEntry, IndexKind, LabelEntry, PropertyEntry,
};
use crate::explore::filter::compile;
use crate::explore::frame::ExploreFrame;
use crate::explore::frame::{ChipKind, chips, lens_output, show_cypher};
use crate::explore::profile::PropertyType;
use crate::result::Date;
use crate::settings::Lens;

fn property(name: &str, types: &[&str]) -> PropertyEntry {
    PropertyEntry {
        name: name.into(),
        types: types.iter().map(|t| (*t).to_owned()).collect(),
        mandatory: None,
    }
}

/// `Event`, its properties sorted by name as the catalog keeps them, and a
/// fulltext index on `Item(text)`.
fn catalog() -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(0),
        relationships: Count::Known(0),
        labels: vec![
            LabelEntry {
                name: "Event".into(),
                count: Count::Known(0),
                properties: vec![
                    property("active", &["BOOLEAN"]),
                    property("code", &["INTEGER", "STRING"]),
                    property("embedding", &["LIST<FLOAT NOT NULL>"]),
                    property("location", &["POINT"]),
                    property("on", &["DATE NOT NULL"]),
                    property("score", &["FLOAT"]),
                    property("seen", &["LOCAL DATETIME"]),
                    property("startsAt", &["ZONED DATETIME"]),
                    property("summary", &["STRING"]),
                    property("title", &["STRING NOT NULL"]),
                    property("year", &["INTEGER"]),
                ],
            },
            LabelEntry {
                name: "Item".into(),
                count: Count::Known(0),
                properties: vec![property("id", &["INTEGER"]), property("text", &["STRING"])],
            },
        ],
        relationship_types: Vec::new(),
        indexes: vec![IndexEntry {
            name: "item_text".into(),
            kind: IndexKind::Fulltext,
            entity: EntityKind::Node,
            labels_or_types: vec!["Item".into()],
            properties: vec!["text".into()],
        }],
        constraints: Vec::new(),
    }
}

/// A profile that reads `Event.summary` as long text.
fn profile() -> TypeProfile {
    TypeProfile {
        properties: vec![PropertyType {
            owner: Owner::Label("Event".into()),
            property: "summary".into(),
            kind: PropertyKind::LongText,
            sampled: 20,
            present: 20,
            share: 1.0,
            category_coverage: 0.,
            date_range: None,
        }],
        document: None,
    }
}

fn find<'a>(props: &'a [ConditionProperty], name: &str) -> &'a ConditionProperty {
    props
        .iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} is listed"))
}

fn frame_on(label: &str) -> ExploreFrame {
    let mut frame = ExploreFrame::new();
    frame.set_label(label);
    frame
}

#[test]
fn the_properties_come_with_their_kinds_in_catalog_order() {
    let catalog = catalog();
    let props = condition_properties(&catalog, Some(&profile()), "Event");
    let names: Vec<&str> = props.iter().map(|p| p.name.as_str()).collect();
    // Mixed types, points and lists are left out.
    assert_eq!(
        names,
        [
            "active", "on", "score", "seen", "startsAt", "summary", "title", "year"
        ]
    );
    let kinds: Vec<ParamKind> = props.iter().map(|p| p.kind).collect();
    assert_eq!(
        kinds,
        [
            ParamKind::Boolean,
            ParamKind::Date,
            ParamKind::Float,
            ParamKind::Datetime,
            ParamKind::Datetime,
            ParamKind::String,
            ParamKind::String,
            ParamKind::Integer,
        ]
    );
    let text: Vec<&str> = props
        .iter()
        .filter(|p| p.text)
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(text, ["summary", "title"]);
    // Long text can be searched but not matched whole.
    assert!(find(&props, "summary").text);
    assert!(!find(&props, "summary").equals);
    assert!(find(&props, "title").equals);
    assert!(find(&props, "year").equals);
    // Without a profile, every listed property can be matched.
    let plain = condition_properties(&catalog, None, "Event");
    assert!(find(&plain, "summary").equals);
    // A label the catalog does not have lists nothing.
    assert!(condition_properties(&catalog, None, "Missing").is_empty());
}

#[test]
fn a_text_match_uses_a_fulltext_index_only_when_one_covers_the_property() {
    let catalog = catalog();
    assert_eq!(
        text_condition(&catalog, "Item", "text", "red"),
        Ok(TextMatch {
            text: "red".into(),
            property: Some("text".into()),
            index: Some("item_text".into()),
        })
    );
    assert_eq!(
        text_condition(&catalog, "Event", "title", "Event 2024"),
        Ok(TextMatch {
            text: "Event 2024".into(),
            property: Some("title".into()),
            index: None,
        })
    );
    assert_eq!(
        text_condition(&catalog, "Event", "title", "  "),
        Err(ConditionError::NoText)
    );
    assert_eq!(
        text_condition(&catalog, "Event", "", "x"),
        Err(ConditionError::NoProperty)
    );
}

#[test]
fn an_equality_reads_the_value_as_the_propertys_kind() {
    let catalog = catalog();
    let props = condition_properties(&catalog, None, "Event");
    let value = |name: &str, text: &str| {
        equals_condition(find(&props, name), text).map(|e| (e.property, e.value))
    };
    assert_eq!(
        value("year", " 2024 "),
        Ok(("year".into(), Value::Integer(2024)))
    );
    assert_eq!(
        value("score", "2.5"),
        Ok(("score".into(), Value::Float(2.5)))
    );
    assert_eq!(
        value("active", "TRUE"),
        Ok(("active".into(), Value::Boolean(true)))
    );
    assert_eq!(
        value("on", "2024-05-01"),
        Ok((
            "on".into(),
            Value::Date(Date {
                year: 2024,
                month: 5,
                day: 1
            })
        ))
    );
    assert!(matches!(
        value("startsAt", "2024-05-01T09:30:00Z"),
        Ok((_, Value::DateTime(_)))
    ));
    assert_eq!(
        value("title", "Event 2024-01"),
        Ok(("title".into(), Value::String("Event 2024-01".into())))
    );

    // Refusals, each with words for under the field.
    let refused = value("year", "abc").unwrap_err();
    assert_eq!(refused, ConditionError::Value(ParamError::NotAnInteger));
    assert_eq!(refused.to_string(), "The value is not a whole number.");
    assert!(matches!(
        value("on", "May"),
        Err(ConditionError::Value(ParamError::NotADate))
    ));
    assert_eq!(value("title", ""), Err(ConditionError::NoValue));
    assert_eq!(
        ConditionError::NoValue.to_string(),
        "Type a value to match."
    );
    // A null from the picker is refused: nothing equals null.
    assert_eq!(
        equals_value(find(&props, "title"), Value::Null),
        Err(ConditionError::NoValue)
    );
}

#[test]
fn a_text_condition_shows_its_chip_and_the_compilers_statement() {
    let catalog = catalog();
    for (label, property, words) in [
        ("Event", "title", "title contains ‘ev’"),
        ("Item", "text", "text matches ‘ev’ in item_text"),
    ] {
        let mut frame = frame_on(label);
        let text = text_condition(&catalog, label, property, "ev").unwrap();
        frame.add_text(text).unwrap();
        let filter = frame.filter().cloned().unwrap();
        let shown = show_cypher(&frame).unwrap().unwrap();
        assert_eq!(shown, compile(&filter, &lens_output(Lens::Graph)).unwrap());
        assert_eq!(shown.params.get("text"), Some(&Value::String("ev".into())));
        let chip = chips(&filter)
            .into_iter()
            .find(|c| c.kind == ChipKind::Text)
            .expect("a text chip");
        assert_eq!(chip.text, words);
        // The chip's × removes it.
        frame.remove(ChipKind::Text);
        assert!(!frame.has_conditions());
    }
    // With the index the statement starts from it.
    let mut frame = frame_on("Item");
    frame
        .add_text(text_condition(&catalog, "Item", "text", "ev").unwrap())
        .unwrap();
    let shown = show_cypher(&frame).unwrap().unwrap();
    assert!(
        shown
            .statement
            .starts_with("CALL db.index.fulltext.queryNodes($textIndex, $text)"),
        "{}",
        shown.statement
    );
}

#[test]
fn an_equals_condition_shows_its_chip_and_the_compilers_statement() {
    let catalog = catalog();
    let props = condition_properties(&catalog, None, "Event");
    let mut frame = frame_on("Event");
    frame
        .add_equals(equals_condition(find(&props, "year"), "2024").unwrap())
        .unwrap();
    let filter = frame.filter().cloned().unwrap();
    let shown = show_cypher(&frame).unwrap().unwrap();
    assert_eq!(shown, compile(&filter, &lens_output(Lens::Table)).unwrap());
    assert_eq!(shown.params.get("equalsValue"), Some(&Value::Integer(2024)));
    let chip = chips(&filter)
        .into_iter()
        .find(|c| c.kind == ChipKind::Equals)
        .expect("an equals chip");
    assert_eq!(chip.text, "year = 2024");

    // A second equality replaces the first.
    frame
        .add_equals(equals_condition(find(&props, "title"), "Event 2024-01").unwrap())
        .unwrap();
    let filter = frame.filter().cloned().unwrap();
    assert_eq!(
        filter.equals.as_ref().map(|e| e.property.as_str()),
        Some("title")
    );
    assert_eq!(
        chips(&filter)
            .iter()
            .filter(|c| c.kind == ChipKind::Equals)
            .count(),
        1
    );
    frame.remove(ChipKind::Equals);
    assert!(!frame.has_conditions());
}

#[test]
fn a_condition_needs_a_label() {
    let catalog = catalog();
    let mut frame = ExploreFrame::new();
    let text = text_condition(&catalog, "Event", "title", "x").unwrap();
    assert_eq!(frame.add_text(text), Err(ConditionError::NoLabel));
    let props = condition_properties(&catalog, None, "Event");
    let equals = equals_condition(find(&props, "year"), "1").unwrap();
    assert_eq!(frame.add_equals(equals), Err(ConditionError::NoLabel));
    assert_eq!(frame.filter(), None);
}

#[test]
fn the_value_choices_leave_out_the_filters_own_equality() {
    let mut filter = Filter::label("Event");
    filter.text = Some(TextMatch {
        text: "ev".into(),
        property: Some("title".into()),
        index: None,
    });
    filter.equals = Some(PropertyEquals {
        property: "year".into(),
        value: Value::Integer(2024),
    });
    let compiled = equals_choices_statement(&filter, "year").unwrap();
    let mut without = filter.clone();
    without.equals = None;
    let expected = compile(
        &without,
        &Output::CountsByProperty {
            property: "year".into(),
            limit: EQUALS_CHOICES,
        },
    )
    .unwrap();
    assert_eq!(compiled, expected);
    assert!(!compiled.params.contains_key("equalsValue"));
    assert_eq!(
        compiled.params.get("limit"),
        Some(&Value::Integer(EQUALS_CHOICES as i64))
    );
    assert_eq!(
        compiled.params.get("groupProperty"),
        Some(&Value::String("year".into()))
    );
    // The property goes in as a parameter, never into the text.
    assert!(!compiled.statement.contains("year"));
}
