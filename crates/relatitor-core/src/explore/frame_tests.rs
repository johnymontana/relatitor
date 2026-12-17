//! The Explore frame (issue #42): lens availability, the frame's filter, the
//! chips' words and Show Cypher.

use std::time::{Duration, SystemTime};

use super::*;
use crate::catalog::Owner;
use crate::explore::document::DocumentShape;
use crate::explore::filter::{DateBounds, DateRange, PlaceWeight, PropertyEquals, TextMatch};
use crate::explore::profile::{PropertyKind, PropertyType};
use crate::result::Date;
use crate::session::{SessionError, SessionKind};
use crate::vectors::VectorStorage;

fn property(property: &str, kind: PropertyKind) -> PropertyType {
    PropertyType {
        owner: Owner::Label("Thing".into()),
        property: property.into(),
        kind,
        sampled: 10,
        present: 10,
        share: 1.0,
        category_coverage: 0.,
        date_range: None,
    }
}

fn profile(kinds: Vec<PropertyKind>) -> TypeProfile {
    TypeProfile {
        properties: kinds
            .into_iter()
            .enumerate()
            .map(|(at, kind)| property(&format!("p{at}"), kind))
            .collect(),
        document: None,
    }
}

fn shape(confidence: f64) -> DocumentShape {
    DocumentShape {
        document: "Document".into(),
        chunk: "Chunk".into(),
        next: "NEXT".into(),
        part_of: "PART_OF".into(),
        mentions: None,
        confidence,
    }
}

fn offered(row: &[(Lens, Availability)]) -> Vec<Lens> {
    row.iter()
        .filter(|(_, a)| a.is_offered())
        .map(|(l, _)| *l)
        .collect()
}

fn day(year: i64, month: u8, day: u8) -> Date {
    Date { year, month, day }
}

fn date(year: i64, month: u8, number: u8) -> Value {
    Value::Date(day(year, month, number))
}

#[test]
fn the_row_lists_every_lens_in_order() {
    let row = lens_availability(None);
    assert_eq!(row.map(|(l, _)| l), LENSES);
    assert_eq!(
        LENSES.map(lens_title),
        ["Graph", "Table", "Map", "Time", "Vectors", "Reader"]
    );
}

#[test]
fn with_no_profile_graph_and_table_are_offered_and_the_rest_wait() {
    let row = lens_availability(None);
    assert_eq!(offered(&row), [Lens::Graph, Lens::Table]);
    for (lens, availability) in &row[2..] {
        assert_eq!(*availability, Availability::Checking, "{lens:?}");
        assert_eq!(availability.reason(), Some(CHECKING));
    }
}

#[test]
fn plain_data_offers_only_graph_and_table_with_a_reason_for_each_other() {
    let row = lens_availability(Some(&profile(vec![
        PropertyKind::Plain,
        PropertyKind::LongText,
    ])));
    assert_eq!(offered(&row), [Lens::Graph, Lens::Table]);
    assert_eq!(availability_in(&row, Lens::Map).reason(), Some(NO_POINTS));
    // Text dates and years count for Time since issue #336 (time_tests.rs).
    assert_eq!(availability_in(&row, Lens::Time).reason(), Some(NO_DATES));
    assert_eq!(
        availability_in(&row, Lens::Vectors).reason(),
        Some(NO_VECTORS)
    );
    assert_eq!(
        availability_in(&row, Lens::Reader).reason(),
        Some(NO_DOCUMENT)
    );
}

#[test]
fn a_point_offers_map() {
    let row = lens_availability(Some(&profile(vec![PropertyKind::Point {
        srids: vec![4326],
    }])));
    assert_eq!(offered(&row), [Lens::Graph, Lens::Table, Lens::Map]);
}

#[test]
fn a_date_or_a_datetime_offers_time() {
    for kind in [
        PropertyKind::Date,
        PropertyKind::DateTime { zoned: true },
        PropertyKind::DateTime { zoned: false },
    ] {
        let row = lens_availability(Some(&profile(vec![kind.clone()])));
        assert_eq!(
            offered(&row),
            [Lens::Graph, Lens::Table, Lens::Time],
            "{kind:?}"
        );
    }
}

#[test]
fn a_vector_offers_vectors() {
    let row = lens_availability(Some(&profile(vec![PropertyKind::Vector {
        storage: VectorStorage::List,
        dimension: Some(8),
    }])));
    assert_eq!(offered(&row), [Lens::Graph, Lens::Table, Lens::Vectors]);
}

#[test]
fn a_document_shape_offers_reader_only_from_the_threshold() {
    let with = |confidence| {
        let mut p = profile(vec![]);
        p.document = Some(shape(confidence));
        lens_availability(Some(&p))
    };
    // The findings fixture's readings score 0.6: not a document.
    assert!(!availability_in(&with(0.6), Lens::Reader).is_offered());
    assert!(availability_in(&with(READER_MIN_CONFIDENCE), Lens::Reader).is_offered());
    assert!(availability_in(&with(1.0), Lens::Reader).is_offered());
}

fn key(seconds: u64) -> ProfileKey {
    ProfileKey {
        snapshot: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        kind: SessionKind::Snapshot,
        checkpoint: Some(1),
    }
}

#[test]
fn availability_follows_the_profile_for_the_current_key_only() {
    let points = profile(vec![PropertyKind::Point { srids: vec![4326] }]);
    let loaded = ProfileState::Loaded(key(1), std::sync::Arc::new(points));
    assert!(availability_in(&availability_for(&loaded, Some(&key(1))), Lens::Map).is_offered());
    // A profile read for another store state does not answer.
    assert_eq!(
        availability_in(&availability_for(&loaded, Some(&key(2))), Lens::Map),
        Availability::Checking
    );
    assert_eq!(
        availability_in(&availability_for(&loaded, None), Lens::Map),
        Availability::Checking
    );
    let failed = ProfileState::Failed(key(1), SessionError::Cancelled);
    let row = availability_for(&failed, Some(&key(1)));
    assert_eq!(offered(&row), [Lens::Graph, Lens::Table]);
    assert_eq!(
        availability_in(&row, Lens::Time).reason(),
        Some(NOT_CHECKED)
    );
    assert_eq!(
        availability_in(&availability_for(&ProfileState::NotRead, None), Lens::Time),
        Availability::Checking
    );
}

#[test]
fn the_saved_lens_comes_back_only_when_offered() {
    let checking = lens_availability(None);
    assert_eq!(restore_lens(None, &checking), Restore::Keep);
    assert_eq!(
        restore_lens(Some(Lens::Table), &checking),
        Restore::Use(Lens::Table)
    );
    assert_eq!(restore_lens(Some(Lens::Map), &checking), Restore::Wait);
    let plain = lens_availability(Some(&profile(vec![])));
    assert_eq!(restore_lens(Some(Lens::Map), &plain), Restore::Keep);
    let points = lens_availability(Some(&profile(vec![PropertyKind::Point {
        srids: vec![4326],
    }])));
    assert_eq!(
        restore_lens(Some(Lens::Map), &points),
        Restore::Use(Lens::Map)
    );
}

#[test]
fn a_lens_no_longer_offered_falls_back_to_graph() {
    let plain = lens_availability(Some(&profile(vec![])));
    assert_eq!(fallback_lens(Lens::Map, &plain), Lens::Graph);
    assert_eq!(fallback_lens(Lens::Table, &plain), Lens::Table);
    assert_eq!(
        fallback_lens(Lens::Map, &lens_availability(None)),
        Lens::Map
    );
}

#[test]
fn lens_words_round_trip() {
    for lens in LENSES {
        assert_eq!(lens_from_word(lens_word(lens)), Some(lens));
        assert_eq!(lens_from_word(&lens_title(lens).to_uppercase()), Some(lens));
    }
    assert_eq!(lens_from_word("globe"), None);
}

#[test]
fn every_lens_names_the_issue_that_builds_it() {
    assert_eq!(lens_builder(Lens::Graph), ("#337", "M2"));
    assert_eq!(lens_builder(Lens::Table), ("#337", "M2"));
    assert_eq!(lens_builder(Lens::Map), ("#49", "M2"));
    assert_eq!(lens_builder(Lens::Time), ("#43", "M2"));
    assert_eq!(lens_builder(Lens::Vectors), ("#92", "M6"));
    assert_eq!(lens_builder(Lens::Reader), ("#94", "M6"));
}

fn full_filter() -> Filter {
    Filter {
        label: "Event".into(),
        area: Some(AreaFilter::Radius {
            property: "location".into(),
            longitude: -0.1278,
            latitude: 51.5074,
            metres: 5_000.0,
        }),
        dates: Some(DateRange::direct(
            "on",
            DateBounds::Dates(day(2024, 1, 1), day(2024, 4, 1)),
        )),
        text: Some(TextMatch {
            text: "ada".into(),
            property: Some("name".into()),
            index: None,
        }),
        equals: Some(PropertyEquals {
            property: "year".into(),
            value: Value::Integer(2024),
        }),
    }
}

#[test]
fn the_frame_starts_on_graph_with_no_filter() {
    let frame = ExploreFrame::new();
    assert_eq!(frame.lens, Lens::Graph);
    assert_eq!(frame.filter, None);
    assert!(!frame.has_conditions());
    assert_eq!(show_cypher(&frame), None);
}

#[test]
fn choosing_a_label_keeps_conditions_only_for_the_same_label() {
    let mut frame = ExploreFrame {
        brush: Brush::Off,
        lens: Lens::Table,
        filter: Some(full_filter()),
    };
    frame.set_label("Event");
    assert_eq!(frame.filter, Some(full_filter()));
    frame.set_label("Place");
    assert_eq!(frame.filter, Some(Filter::label("Place")));
    assert_eq!(frame.lens, Lens::Table);
}

#[test]
fn removing_a_chip_removes_its_condition_and_clear_keeps_the_label() {
    let mut frame = ExploreFrame {
        brush: Brush::Off,
        lens: Lens::Graph,
        filter: Some(full_filter()),
    };
    frame.remove(ChipKind::Label);
    assert_eq!(frame.filter, Some(full_filter()));
    frame.remove(ChipKind::Area);
    assert_eq!(frame.filter.as_ref().unwrap().area, None);
    frame.remove(ChipKind::Dates);
    assert_eq!(frame.filter.as_ref().unwrap().dates, None);
    frame.remove(ChipKind::Text);
    assert_eq!(frame.filter.as_ref().unwrap().text, None);
    assert!(frame.has_conditions());
    frame.remove(ChipKind::Equals);
    assert!(!frame.has_conditions());
    assert_eq!(frame.filter, Some(Filter::label("Event")));

    let mut frame = ExploreFrame {
        brush: Brush::Off,
        lens: Lens::Graph,
        filter: Some(full_filter()),
    };
    frame.clear();
    assert_eq!(frame.filter, Some(Filter::label("Event")));
    // With no label, removing and clearing do nothing.
    let mut empty = ExploreFrame::new();
    empty.remove_text();
    empty.clear();
    assert_eq!(empty, ExploreFrame::new());
}

#[test]
fn each_part_of_the_filter_has_a_chip_with_its_words() {
    let chips = chips(&full_filter());
    let words: Vec<(ChipKind, &str)> = chips.iter().map(|c| (c.kind, c.text.as_str())).collect();
    assert_eq!(
        words,
        [
            (ChipKind::Label, "Event"),
            (ChipKind::Area, "location within 5 km of 51.51° N, 0.13° W"),
            (ChipKind::Dates, "on · 1 Jan – 31 Mar 2024"),
            (ChipKind::Text, "name contains ‘ada’"),
            (ChipKind::Equals, "year = 2024"),
        ]
    );
    assert!(!ChipKind::Label.removable());
    assert!(chips[1..].iter().all(|c| c.kind.removable()));
}

#[test]
fn inclusive_dates_use_calendar_days_and_keep_the_half_open_parameters() {
    use crate::explore::calendar::date_range;
    for (start, end, words) in [
        (day(2024, 2, 29), day(2024, 3, 1), "Thu 29 Feb 2024"),
        (day(2024, 3, 10), day(2024, 3, 11), "Sun 10 Mar 2024"),
        (day(2024, 11, 3), day(2024, 11, 4), "Sun 3 Nov 2024"),
        (
            day(2020, 10, 1),
            day(2022, 1, 1),
            "1 Oct 2020 – 31 Dec 2021",
        ),
    ] {
        for kind in [
            PropertyKind::Date,
            PropertyKind::DateTime { zoned: false },
            PropertyKind::DateTime { zoned: true },
        ] {
            let mut filter = Filter::label("Record");
            let range = date_range("on", &kind, (start, end));
            let (from, to) = range.bounds.values();
            filter.dates = Some(range);
            assert_eq!(chips(&filter)[1].text, format!("on · {words}"));
            let query = compile(&filter, &lens_output(Lens::Table)).unwrap();
            assert_eq!(query.params["from"], from);
            assert_eq!(query.params["to"], to);
            if matches!(kind, PropertyKind::DateTime { zoned: true }) {
                assert!(
                    query
                        .statement
                        .contains("date.truncate($dateGrain, n[$dateProperty]) < $to")
                );
                assert_eq!(to, Value::Date(end));
            }
        }
    }
}

#[test]
fn a_label_alone_is_one_chip() {
    assert_eq!(
        chips(&Filter::label("Person")),
        [Chip {
            kind: ChipKind::Label,
            text: "Person".into()
        }]
    );
}

#[test]
fn area_and_text_chips_for_every_shape() {
    let mut filter = Filter::label("Place");
    filter.area = Some(AreaFilter::Box {
        property: "location".into(),
        west: 0.0,
        south: 0.0,
        east: 1.0,
        north: 1.0,
    });
    filter.text = Some(TextMatch {
        text: "port".into(),
        property: None,
        index: Some("place_text".into()),
    });
    filter.equals = Some(PropertyEquals {
        property: "country".into(),
        value: Value::String("NO".into()),
    });
    let words: Vec<String> = chips(&filter).into_iter().map(|c| c.text).collect();
    assert_eq!(
        words,
        [
            "Place",
            "location inside a box",
            "matches ‘port’ in place_text",
            "country = ‘NO’"
        ]
    );
    filter.area = Some(AreaFilter::Polygon {
        property: "location".into(),
        ring: vec![(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)],
    });
    filter.text = Some(TextMatch {
        text: "port".into(),
        property: Some("name".into()),
        index: Some("place_text".into()),
    });
    let words: Vec<String> = chips(&filter).into_iter().map(|c| c.text).collect();
    assert_eq!(words[1], "location inside a polygon of 3 points");
    assert_eq!(words[2], "name matches ‘port’ in place_text");
}

#[test]
fn distances_and_places_in_words() {
    assert_eq!(distance_words(250.0), "250 m");
    assert_eq!(distance_words(1_000.0), "1 km");
    assert_eq!(distance_words(12_340.0), "12.3 km");
    assert_eq!(place_words(10.75, -33.9), "33.90° S, 10.75° E");
}

#[test]
fn show_cypher_is_the_compiled_filter_for_the_lens_showing() {
    for lens in LENSES {
        let frame = ExploreFrame {
            brush: Brush::Off,
            lens,
            filter: Some(full_filter()),
        };
        let shown = show_cypher(&frame).expect("a label is chosen");
        assert_eq!(shown, compile(&full_filter(), &lens_output(lens)));
        let compiled = shown.expect("the filter compiles");
        assert!(compiled.statement.ends_with("RETURN n LIMIT $limit"));
        assert_eq!(
            compiled.params.get("limit"),
            Some(&Value::Integer(EXPLORE_NODE_LIMIT as i64))
        );
        // Values are parameters, never in the text.
        assert!(!compiled.statement.contains("ada"));
    }
}

#[test]
fn a_filter_that_does_not_compile_shows_its_words() {
    let mut filter = Filter::label("Event");
    filter.text = Some(TextMatch {
        text: String::new(),
        property: Some("name".into()),
        index: None,
    });
    let frame = ExploreFrame {
        brush: Brush::Off,
        lens: Lens::Graph,
        filter: Some(filter),
    };
    let err = show_cypher(&frame).unwrap().unwrap_err();
    assert_eq!(err, FilterError::NoText);
    assert_eq!(
        filter_error_words(&err),
        "The filter does not compile: The text to match is empty."
    );
}

fn on_property() -> TimeProperty {
    TimeProperty {
        label: "Event".into(),
        property: "on".into(),
        kind: PropertyKind::Date,
    }
}

fn time_choice(grain: TimeGrain, year: Option<i32>) -> LensChoice {
    LensChoice::Time {
        point: None,
        property: on_property(),
        grain,
        year,
    }
}

fn frame_on(lens: Lens, filter: Filter) -> ExploreFrame {
    ExploreFrame {
        brush: Brush::Off,
        lens,
        filter: Some(filter),
    }
}

#[test]
fn show_cypher_on_time_by_day_is_the_year_shown_s_day_statement() {
    let frame = frame_on(Lens::Time, full_filter());
    let lens_filter = time::lens_filter(Some(&full_filter()), &on_property());
    let expected = time::year_statement(&lens_filter, "on", &PropertyKind::Date, 2024);
    for grain in [TimeGrain::Day, TimeGrain::Week, TimeGrain::Month] {
        let shown =
            show_cypher_for(&frame, &time_choice(grain, Some(2024))).expect("a label is chosen");
        assert_eq!(shown, expected);
    }
    let compiled = expected.expect("the filter compiles");
    assert!(compiled.statement.ends_with("LIMIT $limit"));
    // The other conditions of the frame stay, as parameters.
    assert!(!compiled.statement.contains("ada"));
    assert!(
        compiled
            .params
            .values()
            .any(|v| v == &Value::String("ada".into()))
    );
}

#[test]
fn show_cypher_on_time_by_year_or_before_a_year_is_known_is_the_years_statement() {
    let frame = frame_on(Lens::Time, full_filter());
    let lens_filter = time::lens_filter(Some(&full_filter()), &on_property());
    let expected = time::years_statement(&lens_filter, "on");
    assert_eq!(
        show_cypher_for(&frame, &time_choice(TimeGrain::Year, Some(2024))),
        Some(expected.clone())
    );
    assert_eq!(
        show_cypher_for(&frame, &time_choice(TimeGrain::Day, None)),
        Some(expected)
    );
}

#[test]
fn show_cypher_on_time_leaves_the_shared_date_range_out() {
    let mut with_dates = Filter::label("Event");
    with_dates.dates = Some(DateRange::direct(
        "on",
        DateBounds::Dates(day(2024, 3, 1), day(2024, 3, 8)),
    ));
    let without = Filter::label("Event");
    for (grain, year) in [(TimeGrain::Day, Some(2024)), (TimeGrain::Year, None)] {
        let choice = time_choice(grain, year);
        assert_eq!(
            show_cypher_for(&frame_on(Lens::Time, with_dates.clone()), &choice),
            show_cypher_for(&frame_on(Lens::Time, without.clone()), &choice),
        );
    }
    // The day statement asks for the whole year, not the shared week.
    let compiled = show_cypher_for(
        &frame_on(Lens::Time, with_dates),
        &time_choice(TimeGrain::Day, Some(2024)),
    )
    .unwrap()
    .unwrap();
    assert!(!compiled.params.values().any(|v| v == &date(2024, 3, 8)));
    assert!(compiled.params.values().any(|v| v == &date(2024, 1, 1)));
}

#[test]
fn show_cypher_on_time_with_the_frame_on_another_label_counts_that_label_alone() {
    let mut other = full_filter();
    other.label = "Person".into();
    let shown = show_cypher_for(
        &frame_on(Lens::Time, other),
        &time_choice(TimeGrain::Year, None),
    );
    assert_eq!(
        shown,
        Some(time::years_statement(&Filter::label("Event"), "on"))
    );
}

#[test]
fn show_cypher_on_map_is_the_side_panels_places_statement() {
    let plain = Filter::label("City");
    let mut filtered = plain.clone();
    filtered.equals = Some(PropertyEquals {
        property: "country".into(),
        value: Value::String("PT".into()),
    });
    for weight in [
        PlaceWeight::Degree,
        PlaceWeight::Property("population".into()),
    ] {
        let choice = LensChoice::Map(MapChoice {
            shade: None,
            property: "location".into(),
            weight: weight.clone(),
        });
        for filter in [&plain, &filtered] {
            let expected =
                MapStatements::new(filter, "location", &weight, MAP_POINT_LIMIT).unwrap();
            let shown = show_cypher_for(&frame_on(Lens::Map, filter.clone()), &choice)
                .unwrap()
                .unwrap();
            assert_eq!(&shown, expected.shown());
            assert_eq!(
                shown.params.get("limit"),
                Some(&Value::Integer(MAP_POINT_LIMIT as i64))
            );
        }
    }
}

#[test]
fn show_cypher_with_shading_reads_the_first_page_of_coordinates() {
    let filter = Filter::label("City");
    let level = crate::basemap::regions::Level::State;
    let choice = LensChoice::Map(MapChoice {
        property: "location".into(),
        weight: PlaceWeight::Degree,
        shade: Some(level),
    });
    let mut expected =
        MapStatements::new(&filter, "location", &PlaceWeight::Degree, MAP_POINT_LIMIT).unwrap();
    expected.shade(&filter, "location", level).unwrap();
    let shown = show_cypher_for(&frame_on(Lens::Map, filter), &choice)
        .unwrap()
        .unwrap();
    assert_eq!(shown, expected.regions.unwrap().1);
}

#[test]
fn show_cypher_for_nodes_is_the_frame_s_nodes_statement() {
    for lens in LENSES {
        let frame = frame_on(lens, full_filter());
        assert_eq!(
            show_cypher_for(&frame, &LensChoice::Nodes),
            Some(compile(&full_filter(), &lens_output(lens)))
        );
        assert_eq!(
            show_cypher_for(&frame, &LensChoice::Nodes),
            show_cypher(&frame)
        );
    }
}

#[test]
fn show_cypher_for_any_choice_is_none_until_a_label_is_chosen() {
    let frame = ExploreFrame {
        brush: Brush::Off,
        lens: Lens::Time,
        filter: None,
    };
    for choice in [
        LensChoice::Nodes,
        time_choice(TimeGrain::Day, Some(2024)),
        LensChoice::Map(MapChoice {
            shade: None,
            property: "location".into(),
            weight: PlaceWeight::Degree,
        }),
    ] {
        assert_eq!(show_cypher_for(&frame, &choice), None);
    }
}

#[test]
fn direct_ranges_follow_the_property_and_keep_their_label_conditions() {
    let mut frame = frame_on(Lens::Time, full_filter());
    let on = on_property();
    let before = frame.filter.clone();
    let snapshot = SystemTime::UNIX_EPOCH;
    let direct = frame.time_basis(snapshot, &on, Some("location"));
    assert_eq!(direct.read, None, "Time includes nodes without points");
    frame.lens = Lens::Map;
    let path = frame.date_path().unwrap();
    assert_eq!(path.date, on);
    assert!(path.step.is_none());
    let first = frame.time_basis(snapshot, &on, Some("location"));
    assert_ne!(first, direct);
    assert_ne!(first, frame.time_basis(snapshot, &on, Some("other")));
    assert_eq!(frame.filter, before, "preparing Map never rewrites a range");
    frame.set_date_path(path);
    frame.set_time_property(&on);
    assert_eq!(frame.filter, before);
    frame.set_time_property(&TimeProperty {
        property: "other".into(),
        ..on.clone()
    });
    let filter = frame.filter.as_ref().unwrap();
    assert!(filter.dates.is_none());
    assert_eq!(filter.area, full_filter().area);
    assert_eq!(filter.text, full_filter().text);
    assert_eq!(filter.equals, full_filter().equals);
    frame.set_label("Place");
    assert_eq!(frame.date_path(), None);
}

#[test]
fn a_related_date_keeps_the_place_and_requires_the_same_step_and_property() {
    use crate::explore::path::PathStep;
    let mut filter = full_filter();
    filter.label = "Place".into();
    let mut frame = frame_on(Lens::Map, filter);
    let on = on_property();
    let path = |forward| DatePath {
        date: on.clone(),
        step: Some(PathStep {
            rel_type: "AT".into(),
            forward,
            to: "Event".into(),
        }),
    };
    frame.set_date_path(path(false));
    assert!(
        frame.filter.as_ref().unwrap().dates.is_none(),
        "a same-named direct date is different"
    );
    let chosen = (day(2024, 1, 1), day(2024, 4, 1));
    let wrong_label = TimeProperty {
        label: "Place".into(),
        ..on.clone()
    };
    assert!(!frame.select_dates(&wrong_label, chosen));
    assert!(frame.filter().unwrap().dates.is_none());
    assert_eq!(path(false).caption("Place"), "Place <-AT- Event.on");
    assert_eq!(path(true).caption("Place"), "Place -AT-> Event.on");
    assert!(frame.select_dates(&on, chosen));
    assert_eq!(frame.brush, Brush::Filtered);
    assert!(frame.uses_date(&on));
    assert!(!frame.uses_date(&TimeProperty {
        label: "Place".into(),
        ..on.clone()
    }));
    frame.set_time_property(&on);
    assert_eq!(
        frame
            .filter
            .as_ref()
            .unwrap()
            .dates
            .as_ref()
            .unwrap()
            .step(),
        path(false).step.as_ref()
    );
    frame.set_date_path(path(true));
    assert!(frame.filter.as_ref().unwrap().dates.is_none());
    assert!(frame.select_dates(&on, chosen));
    frame.remove_dates();
    assert_eq!(frame.date_path(), Some(path(true)));
    let next = TimeProperty {
        property: "at".into(),
        ..on.clone()
    };
    frame.set_time_property(&next);
    assert_eq!(frame.date_path().unwrap().date, next);
    assert_eq!(frame.date_path().unwrap().step, path(true).step);
    let filter = frame.filter.as_ref().unwrap();
    assert_eq!(filter.label, "Place");
    assert_eq!(filter.area, full_filter().area);
    assert_eq!(filter.text, full_filter().text);
    let choice = LensChoice::Time {
        point: Some("location".into()),
        property: next.clone(),
        grain: TimeGrain::Day,
        year: Some(2024),
    };
    let basis = frame.time_basis(SystemTime::UNIX_EPOCH, &next, Some("location"));
    let expected = Ask::Days {
        property: next,
        year: 2024,
    }
    .statement(&basis);
    assert_eq!(show_cypher_for(&frame, &choice), Some(expected));
    frame.set_time_property(&TimeProperty {
        kind: PropertyKind::YearInteger,
        ..on
    });
    assert_eq!(frame.filter, Some(Filter::label("Event")));
    assert_eq!(frame.date_path(), None);
}

#[test]
fn an_inferred_property_rejects_a_stray_date_range() {
    let mut frame = frame_on(Lens::Time, full_filter());
    let inferred = TimeProperty {
        kind: PropertyKind::YearInteger,
        ..on_property()
    };
    assert!(frame.rejects_dates(&inferred));
    frame.remove_dates();
    assert!(!frame.rejects_dates(&inferred));
}
