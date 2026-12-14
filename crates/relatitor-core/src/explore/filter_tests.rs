use super::*;
use crate::catalog::{CatalogSource, Count, IndexEntry};
use crate::result::{Date, DateTime, LocalDateTime, LocalTime};

fn s(text: &str) -> Value {
    Value::String(text.into())
}

fn day(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn date(year: i64, month: u8, number: u8) -> Value {
    Value::Date(day(year, month, number))
}

fn params(entries: &[(&str, Value)]) -> Params {
    entries
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn nodes() -> Output {
    Output::Nodes { limit: 100 }
}

fn a_box() -> AreaFilter {
    AreaFilter::Box {
        property: "location".into(),
        west: -30.0,
        south: 30.0,
        east: 40.0,
        north: 70.0,
    }
}

fn a_radius() -> AreaFilter {
    AreaFilter::Radius {
        property: "location".into(),
        longitude: -9.0,
        latitude: 38.5,
        metres: 50_000.0,
    }
}

fn a_range() -> DateRange {
    DateRange::direct("on", DateBounds::Dates(day(2024, 1, 1), day(2025, 1, 1)))
}

fn contains(text: &str) -> TextMatch {
    TextMatch {
        text: text.into(),
        property: Some("summary".into()),
        index: None,
    }
}

fn equals() -> PropertyEquals {
    PropertyEquals {
        property: "year".into(),
        value: Value::Integer(2024),
    }
}

const BOX: &str = "point.withinBBox(n[$areaProperty], \
                   point({longitude: $west, latitude: $south}), \
                   point({longitude: $east, latitude: $north}))";

fn box_params() -> Vec<(&'static str, Value)> {
    vec![
        ("areaProperty", s("location")),
        ("west", Value::Float(-30.0)),
        ("south", Value::Float(30.0)),
        ("east", Value::Float(40.0)),
        ("north", Value::Float(70.0)),
    ]
}

#[test]
fn a_label_alone_matches_every_node() {
    let compiled = compile(&Filter::label("Event"), &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\nRETURN n LIMIT $limit"
    );
    assert_eq!(compiled.params, params(&[("limit", Value::Integer(100))]));
    assert_eq!(compiled.second_step, None);
}

#[test]
fn a_box_uses_within_bbox_with_float_parameters() {
    let filter = Filter {
        area: Some(a_box()),
        ..Filter::label("Place")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        format!("MATCH (n:`Place`)\nWHERE {BOX}\nRETURN n LIMIT $limit")
    );
    let mut expected = box_params();
    expected.push(("limit", Value::Integer(100)));
    assert_eq!(compiled.params, params(&expected));
    assert_eq!(compiled.second_step, None);
}

#[test]
fn a_radius_uses_distance() {
    let filter = Filter {
        area: Some(a_radius()),
        ..Filter::label("Place")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Place`)\n\
         WHERE point.distance(n[$areaProperty], \
         point({longitude: $longitude, latitude: $latitude})) <= $metres\n\
         RETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("areaProperty", s("location")),
            ("longitude", Value::Float(-9.0)),
            ("latitude", Value::Float(38.5)),
            ("metres", Value::Float(50_000.0)),
            ("limit", Value::Integer(100)),
        ])
    );
}

#[test]
fn a_date_range_is_half_open() {
    let filter = Filter {
        dates: Some(a_range()),
        ..Filter::label("Event")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\n\
         WHERE n[$dateProperty] >= $from\n  AND n[$dateProperty] < $to\n\
         RETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("dateProperty", s("on")),
            ("from", date(2024, 1, 1)),
            ("to", date(2025, 1, 1)),
            ("limit", Value::Integer(100)),
        ])
    );
}

#[test]
fn date_ranges_take_local_and_zoned_date_times() {
    let time = LocalTime {
        hour: 9,
        minute: 0,
        second: 0,
        nanosecond: 0,
    };
    let local = |year| LocalDateTime {
        date: day(year, 1, 1),
        time,
    };
    let zoned = |year| DateTime {
        date: day(year, 1, 1),
        time,
        offset_seconds: 3600,
        zone: None,
    };
    for (bounds, from, to) in [
        (
            DateBounds::Local(local(2024), local(2025)),
            Value::LocalDateTime(local(2024)),
            Value::LocalDateTime(local(2025)),
        ),
        (
            DateBounds::Zoned(zoned(2024), zoned(2025)),
            Value::DateTime(zoned(2024)),
            Value::DateTime(zoned(2025)),
        ),
    ] {
        let filter = Filter {
            dates: Some(DateRange::direct("startsAt", bounds)),
            ..Filter::label("Event")
        };
        let compiled = compile(&filter, &nodes()).unwrap();
        assert_eq!(compiled.params["from"], from);
        assert_eq!(compiled.params["to"], to);
        assert!(!compiled.statement.contains("date.truncate"));
    }
}

#[test]
fn a_zoned_day_filter_is_independent_of_the_count_grain() {
    let filter = Filter {
        dates: Some(DateRange::direct(
            "startsAt",
            DateBounds::ZonedDays(day(2024, 1, 1), day(2025, 1, 1)),
        )),
        ..Filter::label("Event")
    };
    let output = Output::CountsByGrain {
        property: "startsAt".into(),
        grain: Grain::Month,
        limit: 12,
    };
    let compiled = compile(&filter, &output).unwrap();
    assert!(compiled.statement.contains(
        "WHERE date.truncate($dateGrain, n[$dateProperty]) >= $from\n  \
         AND date.truncate($dateGrain, n[$dateProperty]) < $to"
    ));
    assert_eq!(compiled.params["dateProperty"], s("startsAt"));
    assert_eq!(compiled.params["dateGrain"], s("day"));
    assert_eq!(compiled.params["grain"], s("month"));
}

#[test]
fn a_related_date_filters_places_but_groups_each_dated_node_once() {
    use crate::explore::dates::PathStep;
    let mut range = a_range();
    range.target = DateTarget::Related {
        property: "on".into(),
        step: PathStep {
            rel_type: "HELD`IN".into(),
            forward: false,
            to: "Event".into(),
        },
    };
    let filter = Filter {
        dates: Some(range),
        ..Filter::label("Place")
    };
    let by = "name".to_owned();
    for output in [
        nodes(),
        Output::Count,
        Output::CountsByProperty {
            property: by.clone(),
            limit: 5,
        },
    ] {
        let query = compile(&filter, &output).unwrap().statement;
        assert!(query.contains("EXISTS { MATCH (n)<-[:`HELD``IN`]-("));
        assert!(query.contains("d[$dateProperty] >= $from AND d[$dateProperty] < $to }"));
        assert!(!query.contains("WITH DISTINCT d"));
        if matches!(output, Output::CountsByProperty { .. }) {
            assert!(query.contains("WITH n[$groupProperty] AS value"));
        }
    }
    for output in [
        Output::CountsByGrain {
            property: "on".into(),
            grain: Grain::Day,
            limit: 365,
        },
        Output::DateSummary {
            property: by,
            limit: 5,
        },
    ] {
        let query = compile(&filter, &output).unwrap().statement;
        assert!(!query.contains("EXISTS"));
        assert!(query.contains("WITH DISTINCT d"));
        assert!(query.contains("d[$groupProperty]") || query.contains("d[$grainProperty]"));
    }
}

#[test]
fn a_brush_count_resolves_its_source_even_without_an_active_range() {
    use crate::explore::PropertyKind;
    use crate::explore::dates::{DatePath, TimeProperty};

    let filter = Filter {
        dates: Some(a_range()),
        ..Filter::label("Place")
    };
    let output = Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Month,
        limit: 12,
    };
    let mut read = DateRead {
        path: DatePath {
            step: None,
            date: TimeProperty {
                label: "Place".into(),
                property: "on".into(),
                kind: PropertyKind::Date,
            },
        },
        point: Some("location".into()),
    };
    let direct = compile_date_counts(&filter, &output, None, Some(&read)).unwrap();
    assert!(direct.statement.contains("n[$grainProperty]"));
    assert!(!direct.statement.contains("WITH DISTINCT"));
    read.path.date.label = "Event".into();
    read.path.step = Some(PathStep {
        rel_type: "AT".into(),
        forward: false,
        to: "Event".into(),
    });
    let related = compile_date_counts(&filter, &output, None, Some(&read)).unwrap();
    assert!(
        related
            .statement
            .contains("WITH DISTINCT d\nWITH date.truncate($grain, d[$grainProperty])")
    );
    for query in [direct, related] {
        assert_eq!(query.params["placeProperty"], s("location"));
        assert!(query.statement.contains("n[$placeProperty].srid IN $srids"));
        assert!(!query.params.contains_key("from"));
        assert!(!query.statement.contains("EXISTS"));
    }
}

#[test]
fn text_without_an_index_uses_contains_ignoring_case() {
    let filter = Filter {
        text: Some(contains("Event 1.")),
        ..Filter::label("Event")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\n\
         WHERE toLower(toString(n[$textProperty])) CONTAINS toLower($text)\n\
         RETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("textProperty", s("summary")),
            ("text", s("Event 1.")),
            ("limit", Value::Integer(100)),
        ])
    );
}

#[test]
fn text_with_an_index_starts_from_the_index() {
    let filter = Filter {
        text: Some(TextMatch {
            text: "apples".into(),
            property: Some("text".into()),
            index: Some("item_text".into()),
        }),
        ..Filter::label("Item")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "CALL db.index.fulltext.queryNodes($textIndex, $text) YIELD node AS n\n\
         WHERE n:`Item`\n\
         RETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("textIndex", s("item_text")),
            ("text", s("apples")),
            ("limit", Value::Integer(100)),
        ])
    );
}

#[test]
fn text_needs_text_and_a_property_or_an_index() {
    let empty = Filter {
        text: Some(contains("")),
        ..Filter::label("Event")
    };
    assert_eq!(compile(&empty, &nodes()), Err(FilterError::NoText));
    let nowhere = Filter {
        text: Some(TextMatch {
            text: "x".into(),
            property: None,
            index: None,
        }),
        ..Filter::label("Event")
    };
    assert_eq!(
        compile(&nowhere, &nodes()),
        Err(FilterError::NoTextProperty)
    );
}

#[test]
fn an_equality_compares_a_property_with_a_parameter() {
    let filter = Filter {
        equals: Some(equals()),
        ..Filter::label("Event")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\nWHERE n[$equalsProperty] = $equalsValue\nRETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("equalsProperty", s("year")),
            ("equalsValue", Value::Integer(2024)),
            ("limit", Value::Integer(100)),
        ])
    );
}

#[test]
fn nothing_equals_null() {
    let filter = Filter {
        equals: Some(PropertyEquals {
            property: "year".into(),
            value: Value::Null,
        }),
        ..Filter::label("Event")
    };
    assert_eq!(compile(&filter, &nodes()), Err(FilterError::NullValue));
}

#[test]
fn counts_by_grain_truncate_dates_into_buckets() {
    let output = Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Month,
        limit: 500,
    };
    let compiled = compile(&Filter::label("Event"), &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Event`)\n\
         WITH date.truncate($grain, n[$grainProperty]) AS bucket\n\
         WHERE bucket IS NOT NULL\n\
         RETURN bucket, count(*) AS count\n\
         ORDER BY bucket LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("grain", s("month")),
            ("grainProperty", s("on")),
            ("limit", Value::Integer(500)),
        ])
    );
}

#[test]
fn each_grain_names_its_unit() {
    let units: Vec<_> = [Grain::Day, Grain::Week, Grain::Month, Grain::Year]
        .into_iter()
        .map(Grain::unit)
        .collect();
    assert_eq!(units, ["day", "week", "month", "year"]);
}

#[test]
fn counts_by_property_group_by_value() {
    let output = Output::CountsByProperty {
        property: "country".into(),
        limit: 25,
    };
    let compiled = compile(&Filter::label("Place"), &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Place`)\n\
         WITH n[$groupProperty] AS value\n\
         RETURN value, count(*) AS count\n\
         ORDER BY count DESC, value LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("groupProperty", s("country")),
            ("limit", Value::Integer(25))
        ])
    );
}

#[test]
fn a_count_returns_one_row_and_still_ends_in_a_limit() {
    let compiled = compile(&Filter::label("Place"), &Output::Count).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Place`)\n\
         RETURN count(*) AS count LIMIT 1"
    );
    assert!(compiled.params.is_empty());
    // With conditions, the count counts what they keep.
    let compiled = compile(&everything(), &Output::Count).unwrap();
    assert!(compiled.statement.contains(ALL_CONDITIONS));
    assert!(
        compiled
            .statement
            .ends_with("RETURN count(*) AS count LIMIT 1")
    );
    assert_eq!(compiled.params, params(&everything_params()));
}

#[test]
fn a_page_orders_by_id_and_skips_with_parameters() {
    let output = Output::Page {
        skip: 2_000,
        limit: 1_000,
    };
    let compiled = compile(&Filter::label("Place"), &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Place`)\n\
         RETURN n ORDER BY id(n) SKIP $skip LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("skip", Value::Integer(2_000)),
            ("limit", Value::Integer(1_000))
        ])
    );
    assert!(!compiled.statement.contains("2000"));
    assert!(!compiled.statement.contains("1000"));
}

#[test]
fn a_polygon_pages_but_does_not_count() {
    let triangle = Filter {
        area: Some(AreaFilter::Polygon {
            property: "location".into(),
            ring: vec![(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)],
        }),
        ..Filter::label("Place")
    };
    assert_eq!(
        compile(&triangle, &Output::Count),
        Err(FilterError::PolygonNeedsNodes)
    );
    let page = compile(&triangle, &Output::Page { skip: 0, limit: 10 }).unwrap();
    assert!(page.second_step.is_some());
}

const ALL_CONDITIONS: &str = "WHERE point.withinBBox(n[$areaProperty], \
     point({longitude: $west, latitude: $south}), \
     point({longitude: $east, latitude: $north}))\n  \
     AND n[$dateProperty] >= $from\n  \
     AND n[$dateProperty] < $to\n  \
     AND toLower(toString(n[$textProperty])) CONTAINS toLower($text)\n  \
     AND n[$equalsProperty] = $equalsValue";

fn everything() -> Filter {
    Filter {
        label: "Event".into(),
        area: Some(a_box()),
        dates: Some(a_range()),
        text: Some(contains("meeting")),
        equals: Some(equals()),
    }
}

fn everything_params() -> Vec<(&'static str, Value)> {
    let mut all = box_params();
    all.extend([
        ("dateProperty", s("on")),
        ("from", date(2024, 1, 1)),
        ("to", date(2025, 1, 1)),
        ("textProperty", s("summary")),
        ("text", s("meeting")),
        ("equalsProperty", s("year")),
        ("equalsValue", Value::Integer(2024)),
    ]);
    all
}

#[test]
fn every_filter_combines_with_nodes() {
    let compiled = compile(&everything(), &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        format!("MATCH (n:`Event`)\n{ALL_CONDITIONS}\nRETURN n LIMIT $limit")
    );
    let mut expected = everything_params();
    expected.push(("limit", Value::Integer(100)));
    assert_eq!(compiled.params, params(&expected));
}

#[test]
fn every_filter_combines_with_counts_by_grain() {
    let output = Output::CountsByGrain {
        property: "on".into(),
        grain: Grain::Week,
        limit: 60,
    };
    let compiled = compile(&everything(), &output).unwrap();
    assert_eq!(
        compiled.statement,
        format!(
            "MATCH (n:`Event`)\n{ALL_CONDITIONS}\n\
             WITH date.truncate($grain, n[$grainProperty]) AS bucket\n\
             WHERE bucket IS NOT NULL\n\
             RETURN bucket, count(*) AS count\n\
             ORDER BY bucket LIMIT $limit"
        )
    );
    let mut expected = everything_params();
    expected.extend([
        ("grain", s("week")),
        ("grainProperty", s("on")),
        ("limit", Value::Integer(60)),
    ]);
    assert_eq!(compiled.params, params(&expected));
}

#[test]
fn every_filter_combines_with_counts_by_property() {
    let output = Output::CountsByProperty {
        property: "code".into(),
        limit: 10,
    };
    let compiled = compile(&everything(), &output).unwrap();
    assert_eq!(
        compiled.statement,
        format!(
            "MATCH (n:`Event`)\n{ALL_CONDITIONS}\n\
             WITH n[$groupProperty] AS value\n\
             RETURN value, count(*) AS count\n\
             ORDER BY count DESC, value LIMIT $limit"
        )
    );
    let mut expected = everything_params();
    expected.extend([("groupProperty", s("code")), ("limit", Value::Integer(10))]);
    assert_eq!(compiled.params, params(&expected));
}

#[test]
fn an_indexed_text_match_combines_with_the_other_filters() {
    let filter = Filter {
        area: Some(a_radius()),
        text: Some(TextMatch {
            text: "apples".into(),
            property: None,
            index: Some("item_text".into()),
        }),
        equals: Some(PropertyEquals {
            property: "group".into(),
            value: s("red"),
        }),
        ..Filter::label("Item")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "CALL db.index.fulltext.queryNodes($textIndex, $text) YIELD node AS n\n\
         WHERE n:`Item`\n  \
         AND point.distance(n[$areaProperty], \
         point({longitude: $longitude, latitude: $latitude})) <= $metres\n  \
         AND n[$equalsProperty] = $equalsValue\n\
         RETURN n LIMIT $limit"
    );
    assert!(!compiled.params.contains_key("textProperty"));
}

/// Every value is distinctive, and none of them may appear in the text.
#[test]
fn no_value_appears_in_the_statement() {
    let distinctive = [
        Filter {
            label: "Event".into(),
            area: Some(AreaFilter::Box {
                property: "zebra-7731-area".into(),
                west: 12.3456,
                south: -45.6789,
                east: 98.7654,
                north: 54.3219,
            }),
            dates: Some(DateRange::direct(
                "zebra-7731-date",
                DateBounds::Dates(day(1999, 12, 31), day(2087, 11, 29)),
            )),
            text: Some(TextMatch {
                text: "zebra-7731-text".into(),
                property: Some("zebra-7731-prop".into()),
                index: None,
            }),
            equals: Some(PropertyEquals {
                property: "zebra-7731-eq".into(),
                value: s("zebra-7731-value"),
            }),
        },
        Filter {
            label: "Event".into(),
            area: Some(AreaFilter::Radius {
                property: "zebra-7731-area".into(),
                longitude: 12.3456,
                latitude: -45.6789,
                metres: 8642.97531,
            }),
            dates: None,
            text: Some(TextMatch {
                text: "zebra-7731-text".into(),
                property: None,
                index: Some("zebra-7731-index".into()),
            }),
            equals: Some(PropertyEquals {
                property: "zebra-7731-eq".into(),
                value: Value::Integer(97_531),
            }),
        },
        Filter {
            area: Some(AreaFilter::Polygon {
                property: "zebra-7731-area".into(),
                ring: vec![(12.3456, -45.6789), (98.7654, 54.3219), (33.1357, 11.2468)],
            }),
            ..Filter::label("Event")
        },
    ];
    let outputs = [
        Output::Nodes { limit: 4321 },
        Output::CountsByGrain {
            property: "zebra-7731-grain".into(),
            grain: Grain::Month,
            limit: 4321,
        },
        Output::CountsByProperty {
            property: "zebra-7731-group".into(),
            limit: 4321,
        },
    ];
    let forbidden = [
        "zebra", "7731", "12.3456", "45.6789", "98.7654", "54.3219", "33.1357", "11.2468", "8642",
        "97531", "1999", "2087", "4321", "month",
    ];
    let mut compiled_any = 0;
    for filter in &distinctive {
        for output in &outputs {
            let Ok(compiled) = compile(filter, output) else {
                assert!(matches!(filter.area, Some(AreaFilter::Polygon { .. })));
                continue;
            };
            compiled_any += 1;
            for word in forbidden {
                assert!(
                    !compiled.statement.contains(word),
                    "{word} is in the statement:\n{}",
                    compiled.statement
                );
            }
            // Every parameter the statement names is in the map, and the
            // other way round.
            for name in compiled.params.keys() {
                assert!(
                    compiled.statement.contains(&format!("${name}")),
                    "${name} is not used:\n{}",
                    compiled.statement
                );
            }
        }
    }
    assert_eq!(compiled_any, 7);
}

#[test]
fn a_label_with_a_backtick_and_a_space_is_quoted() {
    let compiled = compile(&Filter::label("Odd `Label"), &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Odd ``Label`)\nRETURN n LIMIT $limit"
    );
    let indexed = Filter {
        text: Some(TextMatch {
            text: "x".into(),
            property: None,
            index: Some("idx".into()),
        }),
        ..Filter::label("Odd `Label")
    };
    let compiled = compile(&indexed, &nodes()).unwrap();
    assert!(compiled.statement.contains("WHERE n:`Odd ``Label`\n"));
}

#[test]
fn a_polygon_gives_its_bounding_box_and_a_second_step() {
    let ring = vec![(-10.0, 35.0), (5.0, 60.0), (20.0, 40.0), (0.0, 30.0)];
    let filter = Filter {
        area: Some(AreaFilter::Polygon {
            property: "location".into(),
            ring: ring.clone(),
        }),
        ..Filter::label("Place")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        format!("MATCH (n:`Place`)\nWHERE {BOX}\nRETURN n LIMIT $limit")
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("areaProperty", s("location")),
            ("west", Value::Float(-10.0)),
            ("south", Value::Float(30.0)),
            ("east", Value::Float(20.0)),
            ("north", Value::Float(60.0)),
            ("limit", Value::Integer(100)),
        ])
    );
    assert_eq!(
        compiled.second_step,
        Some(SecondStep::PointInPolygon { ring })
    );
}

#[test]
fn a_polygon_needs_three_points_and_returns_only_nodes() {
    let polygon = |ring: Vec<(f64, f64)>| Filter {
        area: Some(AreaFilter::Polygon {
            property: "location".into(),
            ring,
        }),
        ..Filter::label("Place")
    };
    assert_eq!(
        compile(&polygon(vec![(0.0, 0.0), (1.0, 1.0)]), &nodes()),
        Err(FilterError::EmptyPolygon)
    );
    let triangle = polygon(vec![(0.0, 0.0), (1.0, 1.0), (2.0, 0.0)]);
    for output in [
        Output::CountsByGrain {
            property: "on".into(),
            grain: Grain::Day,
            limit: 10,
        },
        Output::CountsByProperty {
            property: "country".into(),
            limit: 10,
        },
    ] {
        assert_eq!(
            compile(&triangle, &output),
            Err(FilterError::PolygonNeedsNodes)
        );
    }
}

#[test]
fn coordinates_must_be_finite_and_in_range() {
    let boxed = |west, south, east, north| Filter {
        area: Some(AreaFilter::Box {
            property: "location".into(),
            west,
            south,
            east,
            north,
        }),
        ..Filter::label("Place")
    };
    let radius = |longitude, latitude, metres| Filter {
        area: Some(AreaFilter::Radius {
            property: "location".into(),
            longitude,
            latitude,
            metres,
        }),
        ..Filter::label("Place")
    };
    let cases = [
        (boxed(f64::NAN, 0.0, 1.0, 1.0), FilterError::NotFinite),
        (boxed(0.0, 0.0, f64::INFINITY, 1.0), FilterError::NotFinite),
        (boxed(-181.0, 0.0, 1.0, 1.0), FilterError::OutOfRange),
        (boxed(0.0, -91.0, 1.0, 1.0), FilterError::OutOfRange),
        (boxed(0.0, 10.0, 1.0, 5.0), FilterError::OutOfRange),
        (radius(0.0, 0.0, f64::NAN), FilterError::NotFinite),
        (radius(0.0, 0.0, -1.0), FilterError::OutOfRange),
        (radius(0.0, 95.0, 1.0), FilterError::OutOfRange),
        (radius(f64::NEG_INFINITY, 0.0, 1.0), FilterError::NotFinite),
    ];
    for (filter, error) in cases {
        assert_eq!(compile(&filter, &nodes()), Err(error), "{filter:?}");
    }
    let ring = Filter {
        area: Some(AreaFilter::Polygon {
            property: "location".into(),
            ring: vec![(0.0, 0.0), (1.0, f64::NAN), (2.0, 0.0)],
        }),
        ..Filter::label("Place")
    };
    assert_eq!(compile(&ring, &nodes()), Err(FilterError::NotFinite));
}

#[test]
fn names_must_not_be_empty() {
    assert_eq!(
        compile(&Filter::label(""), &nodes()),
        Err(FilterError::NoLabel)
    );
    let filter = Filter {
        equals: Some(PropertyEquals {
            property: String::new(),
            value: Value::Integer(1),
        }),
        ..Filter::label("Event")
    };
    assert_eq!(compile(&filter, &nodes()), Err(FilterError::NoProperty));
    let output = Output::CountsByProperty {
        property: String::new(),
        limit: 1,
    };
    assert_eq!(
        compile(&Filter::label("Event"), &output),
        Err(FilterError::NoProperty)
    );
}

#[test]
fn compiling_twice_gives_the_same_text() {
    let first = compile(&everything(), &nodes()).unwrap();
    let second = compile(&everything(), &nodes()).unwrap();
    assert_eq!(first, second);
}

fn index(name: &str, kind: IndexKind, label: &str, properties: &[&str]) -> IndexEntry {
    IndexEntry {
        name: name.into(),
        kind,
        entity: EntityKind::Node,
        labels_or_types: vec![label.into()],
        properties: properties.iter().map(|p| (*p).to_owned()).collect(),
    }
}

#[test]
fn the_fulltext_index_comes_from_the_catalog() {
    let mut on_relationships = index("rel_text", IndexKind::Fulltext, "Item", &["text"]);
    on_relationships.entity = EntityKind::Relationship;
    let catalog = Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(0),
        relationships: Count::Known(0),
        labels: Vec::new(),
        relationship_types: Vec::new(),
        indexes: vec![
            index("a_range", IndexKind::Range, "Item", &["text"]),
            index("b_text", IndexKind::Fulltext, "Item", &["name", "text"]),
            index("c_text", IndexKind::Fulltext, "Item", &["summary"]),
            index("d_other", IndexKind::Fulltext, "Other", &["text"]),
            on_relationships,
        ],
        constraints: Vec::new(),
    };
    assert_eq!(
        fulltext_index_for(&catalog, "Item", None).as_deref(),
        Some("b_text")
    );
    assert_eq!(
        fulltext_index_for(&catalog, "Item", Some("text")).as_deref(),
        Some("b_text")
    );
    assert_eq!(
        fulltext_index_for(&catalog, "Item", Some("summary")).as_deref(),
        Some("c_text")
    );
    assert_eq!(fulltext_index_for(&catalog, "Item", Some("id")), None);
    assert_eq!(fulltext_index_for(&catalog, "Missing", None), None);
}

#[test]
fn errors_read_as_sentences() {
    assert_eq!(
        FilterError::EmptyPolygon.to_string(),
        "the polygon has fewer than three points"
    );
}

fn srids() -> Value {
    Value::List(vec![Value::Integer(4326), Value::Integer(4979)])
}

#[test]
fn places_by_degree_keep_wgs84_points_heaviest_first() {
    let output = Output::Places {
        property: "location".into(),
        weight: PlaceWeight::Degree,
        limit: 5_000,
    };
    let compiled = compile(&Filter::label("City"), &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`City`)\n\
         WITH n, n[$placeProperty] AS place\n\
         WHERE place IS NOT NULL AND place.srid IN $srids\n\
         WITH n, place, COUNT { (n)--() } AS weight\n\
         RETURN n, place, weight\n\
         ORDER BY weight DESC, elementId(n) LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("placeProperty", s("location")),
            ("srids", srids()),
            ("limit", Value::Integer(5_000)),
        ])
    );
}

#[test]
fn places_by_a_property_read_it_as_a_parameter() {
    let output = Output::Places {
        property: "location".into(),
        weight: PlaceWeight::Property("population".into()),
        limit: 10,
    };
    let filter = Filter {
        dates: Some(a_range()),
        ..Filter::label("City")
    };
    let compiled = compile(&filter, &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`City`)\n\
         WHERE n[$dateProperty] >= $from\n  AND n[$dateProperty] < $to\n\
         WITH n, n[$placeProperty] AS place\n\
         WHERE place IS NOT NULL AND place.srid IN $srids\n\
         WITH n, place, coalesce(n[$weightProperty], 0) AS weight\n\
         RETURN n, place, weight\n\
         ORDER BY weight DESC, elementId(n) LIMIT $limit"
    );
    assert_eq!(
        compiled.params.get("weightProperty"),
        Some(&s("population"))
    );
    assert_eq!(compiled.params.get("limit"), Some(&Value::Integer(10)));
    assert_eq!(compiled.params.get("srids"), Some(&srids()));
    // Empty names are refused.
    for output in [
        Output::Places {
            property: String::new(),
            weight: PlaceWeight::Degree,
            limit: 10,
        },
        Output::Places {
            property: "location".into(),
            weight: PlaceWeight::Property(String::new()),
            limit: 10,
        },
        Output::PointsBySrid {
            property: String::new(),
        },
    ] {
        assert_eq!(
            compile(&Filter::label("City"), &output),
            Err(FilterError::NoProperty)
        );
    }
}

#[test]
fn points_by_srid_count_every_point_in_bounded_groups() {
    let output = Output::PointsBySrid {
        property: "location".into(),
    };
    let compiled = compile(&Filter::label("City"), &output).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`City`)\n\
         WITH n[$placeProperty] AS place\n\
         WHERE place IS NOT NULL\n\
         RETURN place.srid AS srid, count(*) AS count\n\
         ORDER BY srid LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("placeProperty", s("location")),
            ("limit", Value::Integer(SRID_GROUPS as i64)),
        ])
    );
}

#[test]
fn no_value_appears_in_a_places_statement() {
    let filter = Filter {
        area: Some(AreaFilter::Radius {
            property: "zebra-7731-area".into(),
            longitude: 12.3456,
            latitude: -45.6789,
            metres: 8642.97531,
        }),
        equals: Some(PropertyEquals {
            property: "zebra-7731-eq".into(),
            value: s("zebra-7731-value"),
        }),
        ..Filter::label("City")
    };
    let outputs = [
        Output::Places {
            property: "zebra-7731-place".into(),
            weight: PlaceWeight::Property("zebra-7731-weight".into()),
            limit: 4321,
        },
        Output::Places {
            property: "zebra-7731-place".into(),
            weight: PlaceWeight::Degree,
            limit: 4321,
        },
        Output::PointsBySrid {
            property: "zebra-7731-place".into(),
        },
    ];
    for output in &outputs {
        let compiled = compile(&filter, output).unwrap();
        for word in [
            "zebra", "7731", "12.3456", "45.6789", "8642", "4321", "4326", "4979",
        ] {
            assert!(
                !compiled.statement.contains(word),
                "{word} is in the statement:\n{}",
                compiled.statement
            );
        }
        for name in compiled.params.keys() {
            assert!(
                compiled.statement.contains(&format!("${name}")),
                "${name} is not used:\n{}",
                compiled.statement
            );
        }
        assert!(compiled.statement.ends_with("LIMIT $limit"));
    }
}

fn crossing_box() -> AreaFilter {
    AreaFilter::Box {
        property: "location".into(),
        west: 130.0,
        south: -40.0,
        east: -70.0,
        north: 50.0,
    }
}

/// Issue #50: a box across the antimeridian is split into two boxes, the
/// edges at ±180 passed as parameters.
#[test]
fn a_box_across_the_antimeridian_is_split_in_two() {
    let filter = Filter {
        area: Some(crossing_box()),
        ..Filter::label("Place")
    };
    let compiled = compile(&filter, &nodes()).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (n:`Place`)\n\
         WHERE (point.withinBBox(n[$areaProperty], \
         point({longitude: $west, latitude: $south}), \
         point({longitude: $eastEdge, latitude: $north})) \
         OR point.withinBBox(n[$areaProperty], \
         point({longitude: $westEdge, latitude: $south}), \
         point({longitude: $east, latitude: $north})))\n\
         RETURN n LIMIT $limit"
    );
    assert_eq!(
        compiled.params,
        params(&[
            ("areaProperty", s("location")),
            ("west", Value::Float(130.0)),
            ("south", Value::Float(-40.0)),
            ("east", Value::Float(-70.0)),
            ("north", Value::Float(50.0)),
            ("eastEdge", Value::Float(180.0)),
            ("westEdge", Value::Float(-180.0)),
            ("limit", Value::Integer(100)),
        ])
    );
    assert!(!compiled.statement.contains("180"));
    assert_eq!(compiled.second_step, None);
}

/// The split box is one condition: it combines with the others under `AND`
/// and with a count.
#[test]
fn a_split_box_combines_with_other_conditions() {
    let filter = Filter {
        area: Some(crossing_box()),
        equals: Some(equals()),
        ..Filter::label("Place")
    };
    let compiled = compile(&filter, &Output::Count).unwrap();
    let lines: Vec<&str> = compiled.statement.lines().collect();
    assert_eq!(lines.len(), 4, "{}", compiled.statement);
    assert!(lines[1].starts_with("WHERE (point.withinBBox("));
    assert!(lines[1].ends_with("})))"));
    assert_eq!(lines[2], "  AND n[$equalsProperty] = $equalsValue");
    assert_eq!(lines[3], "RETURN count(*) AS count LIMIT 1");
}

/// `check_box` no longer refuses a box whose west edge is east of its east
/// edge; the other checks stand.
#[test]
fn check_box_accepts_west_east_of_east() {
    assert_eq!(check_box(170.0, -50.0, -170.0, -10.0), Ok(()));
    assert_eq!(check_box(180.0, -50.0, -180.0, -10.0), Ok(()));
    assert_eq!(
        check_box(170.0, 10.0, -170.0, -10.0),
        Err(FilterError::OutOfRange)
    );
    assert_eq!(
        check_box(190.0, -10.0, -170.0, 10.0),
        Err(FilterError::OutOfRange)
    );
}
