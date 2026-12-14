use super::*;
use crate::result::{Map, Point, QueryKind, Timings};

fn rows(rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: Vec::new(),
        rows,
        truncated: false,
        kept_rows: 0,
        total_rows: 0,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

fn place(id: &str, weight: f64, in_filter: bool) -> Place {
    Place {
        id: id.into(),
        caption: id.into(),
        at: LonLat::new(0., 0.),
        weight,
        in_filter,
    }
}

#[test]
fn dots_grow_with_the_square_root_of_the_weight() {
    assert_eq!(dot_radius(100., 100.), MAX_DOT);
    assert_eq!(dot_radius(0., 100.), MIN_DOT);
    // A quarter of the weight is half the way up.
    let quarter = dot_radius(25., 100.);
    assert!((quarter - (MIN_DOT + (MAX_DOT - MIN_DOT) / 2.)).abs() < 1e-5);
    // Bounds: more than the heaviest and less than nothing are clamped.
    assert_eq!(dot_radius(250., 100.), MAX_DOT);
    assert_eq!(dot_radius(-3., 100.), MIN_DOT);
    // No positive weight, or one that is not a number: the smallest dot.
    assert_eq!(dot_radius(0., 0.), MIN_DOT);
    assert_eq!(dot_radius(5., -1.), MIN_DOT);
    assert_eq!(dot_radius(f64::NAN, 10.), MIN_DOT);
    assert_eq!(dot_radius(1., f64::INFINITY), MIN_DOT);
    // Equal weights are all the largest.
    assert_eq!(dot_radius(7., 7.), MAX_DOT);
    // Strictly growing.
    let mut last = 0.;
    for w in 0..=20 {
        let r = dot_radius(f64::from(w), 20.);
        assert!(r > last, "{w}");
        last = r;
    }
}

#[test]
fn the_legend_shows_three_round_values() {
    let steps = legend_steps(3_965.);
    let values: Vec<f64> = steps.iter().map(|s| s.0).collect();
    assert_eq!(values, [200., 500., 2_000.]);
    for (value, radius) in &steps {
        assert_eq!(*radius, dot_radius(*value, 3_965.));
    }
    // Small counts stay whole and may be fewer than three.
    let values: Vec<f64> = legend_steps(5.).iter().map(|s| s.0).collect();
    assert_eq!(values, [1., 5.]);
    let values: Vec<f64> = legend_steps(1.).iter().map(|s| s.0).collect();
    assert_eq!(values, [1.]);
    // Fractions when every weight is under 1.
    let values: Vec<f64> = legend_steps(0.8).iter().map(|s| s.0).collect();
    assert_eq!(values, [0.05, 0.2, 0.5]);
    assert!(legend_steps(0.).is_empty());
    assert!(legend_steps(f64::NAN).is_empty());
}

#[test]
fn weights_read_as_counts() {
    assert_eq!(weight_words(3965.), "3,965");
    assert_eq!(weight_words(5.), "5");
    assert_eq!(weight_words(0.5), "0.5");
    assert_eq!(weight_words(2.126), "2.13");
    assert_eq!(weight_title(&PlaceWeight::Degree), "Relationships");
    assert_eq!(
        weight_title(&PlaceWeight::Property("population".into())),
        "population"
    );
}

#[test]
fn the_cap_is_stated_only_when_it_applies() {
    assert_eq!(cap_words(1_000, 3_965).as_deref(), Some("1,000 of 3,965"));
    assert_eq!(cap_words(5_000, 12_345).as_deref(), Some("5,000 of 12,345"));
    assert_eq!(cap_words(11, 11), None);
    assert_eq!(cap_words(0, 0), None);
}

#[test]
fn points_off_the_map_are_counted_in_words() {
    assert_eq!(not_mappable_words(0), None);
    assert_eq!(
        not_mappable_words(1).as_deref(),
        Some("1 point is not on the map: it is not a WGS-84 point")
    );
    assert_eq!(
        not_mappable_words(1_234).as_deref(),
        Some("1,234 points are not on the map: they are not WGS-84 points")
    );
}

#[test]
fn the_top_places_are_the_heaviest_that_pass_the_filter() {
    let places = vec![
        place("a", 3., true),
        place("b", 9., false),
        place("c", 5., true),
        place("d", 5., true),
        place("e", 1., true),
    ];
    let ids: Vec<&str> = top_places(&places, 3)
        .iter()
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(ids, ["c", "d", "a"]);
    assert!(top_places(&[], 3).is_empty());
}

#[test]
fn counting_in_view_and_fitting_use_the_places_in_the_filter() {
    let mut lisbon = place("lisbon", 1., true);
    lisbon.at = LonLat::new(-9.14, 38.72);
    let mut madrid = place("madrid", 1., true);
    madrid.at = LonLat::new(-3.70, 40.42);
    let mut tokyo = place("tokyo", 1., false);
    tokyo.at = LonLat::new(139.65, 35.68);
    let places = vec![lisbon, madrid, tokyo];
    let iberia = GeoBox::new(-10., 36., 4., 44.);
    assert_eq!(count_in(&places, &iberia), 2);
    assert_eq!(count_in(&places, &GeoBox::WORLD), 2);
    // The fit covers the faded places too.
    let fit = fit_box(&places).unwrap();
    assert!(fit.west <= -9.14 && fit.east > 139.);
    assert_eq!(fit_box(&[]), None);
}

#[test]
fn the_hit_is_the_dot_painted_on_top() {
    // The largest is painted first; equal sizes keep their order.
    assert_eq!(paint_order(&[14., 4., 3.]), [0, 1, 2]);
    assert_eq!(paint_order(&[3., 14., 3.]), [1, 0, 2]);
    // A large dot with a small one inside it, and one apart, in paint order.
    let points = [(100., 100., 14.), (104., 100., 4.), (300., 300., 3.)];
    // The small dot is painted after the large one, so it is on top.
    assert_eq!(hit(&points, (104., 101.)), Some(1));
    // Inside the large one only.
    assert_eq!(hit(&points, (90., 100.)), Some(0));
    // Just outside a small dot, within the slop.
    assert_eq!(
        hit(&points, (300. + 3. + HIT_SLOP as f64 - 0.1, 300.)),
        Some(2)
    );
    // A miss.
    assert_eq!(
        hit(&points, (300. + 3. + HIT_SLOP as f64 + 0.5, 300.)),
        None
    );
    assert_eq!(hit(&points, (200., 200.)), None);
    assert_eq!(hit(&[], (0., 0.)), None);
    // Equal sizes: the later one is on top.
    let same = [(10., 10., 5.), (12., 10., 5.)];
    assert_eq!(hit(&same, (11., 10.)), Some(1));
}

fn node(id: i64, label: &str, name: Option<&str>) -> Value {
    let mut properties = Map::new();
    if let Some(name) = name {
        properties.insert("name".into(), Value::String(name.into()));
    }
    Value::Node(Node {
        id,
        labels: vec![label.into()],
        properties,
    })
}

fn point(srid: i32, x: f64, y: f64) -> Value {
    Value::Point(Point {
        srid,
        x,
        y,
        z: None,
    })
}

#[test]
fn places_are_read_from_rows_with_captions() {
    let result = ResultSet {
        rows: vec![
            vec![
                node(7, "City", Some("Madrid")),
                point(4326, -3.7, 40.4),
                Value::Integer(5),
            ],
            vec![
                node(8, "City", None),
                point(4979, -9.1, 38.7),
                Value::Float(2.5),
            ],
            // A Cartesian point is never a place.
            vec![
                node(9, "City", Some("Gridtown")),
                point(7203, 3., 4.),
                Value::Integer(1),
            ],
            // No weight counts as nothing.
            vec![
                node(10, "City", Some("Porto")),
                point(4326, -8.6, 41.2),
                Value::Null,
            ],
        ],
        ..rows(Vec::new())
    };
    let places = places_of(&result);
    let summary: Vec<(&str, &str, f64)> = places
        .iter()
        .map(|p| (p.id.as_str(), p.caption.as_str(), p.weight))
        .collect();
    assert_eq!(
        summary,
        [("7", "Madrid", 5.), ("8", "#8", 2.5), ("10", "Porto", 0.)]
    );
    assert_eq!(places[0].at, LonLat::new(-3.7, 40.4));
    assert!(places.iter().all(|p| p.in_filter));
}

#[test]
fn srid_counts_split_into_mappable_and_not() {
    let result = ResultSet {
        rows: vec![
            vec![Value::Integer(4326), Value::Integer(11)],
            vec![Value::Integer(4979), Value::Integer(2)],
            vec![Value::Integer(7203), Value::Integer(1)],
            vec![Value::Null, Value::Integer(3)],
        ],
        ..rows(Vec::new())
    };
    assert_eq!(srid_totals(&result), (13, 4));
    assert_eq!(srid_totals(&rows(Vec::new())), (0, 0));
}

#[test]
fn the_statements_read_the_label_and_then_the_filter() {
    let label = Filter::label("City");
    let statements =
        MapStatements::new(&label, "location", &PlaceWeight::Degree, MAP_POINT_LIMIT).unwrap();
    assert!(statements.filtered.is_none());
    assert_eq!(statements.shown(), &statements.places);
    assert!(statements.srids.statement.contains("place.srid AS srid"));
    assert_eq!(
        statements.places.params.get("limit"),
        Some(&Value::Integer(5_000))
    );

    let filtered = Filter {
        equals: Some(crate::explore::filter::PropertyEquals {
            property: "name".into(),
            value: Value::String("zebra-7731".into()),
        }),
        ..Filter::label("City")
    };
    let statements = MapStatements::new(&filtered, "location", &PlaceWeight::Degree, 10).unwrap();
    // The label's places are read without the condition; the filtered ones
    // with it, the value a parameter.
    assert!(!statements.places.statement.contains("equalsValue"));
    let shown = statements.filtered.as_ref().unwrap();
    assert_eq!(statements.shown(), shown);
    assert!(
        shown
            .statement
            .contains("n[$equalsProperty] = $equalsValue")
    );
    assert!(!shown.statement.contains("zebra"));
    assert!(!statements.srids.statement.contains("equalsValue"));
}

#[test]
fn places_statement_takes_every_value_as_a_parameter() {
    let compiled = places_statement(
        &Filter::label("Place"),
        "zebra-7731-point",
        &PlaceWeight::Property("zebra-7731-weight".into()),
        4321,
    )
    .unwrap();
    for word in ["zebra", "7731", "4321", "4326"] {
        assert!(!compiled.statement.contains(word), "{word}");
    }
    assert_eq!(
        compiled.params.get("placeProperty"),
        Some(&Value::String("zebra-7731-point".into()))
    );
    assert_eq!(
        places_statement(&Filter::label(""), "p", &PlaceWeight::Degree, 1),
        Err(FilterError::NoLabel)
    );
}

#[test]
fn the_property_shown_follows_the_choice_and_the_filter() {
    let points = vec![
        ("Place".to_owned(), "location".to_owned()),
        ("City".to_owned(), "location".to_owned()),
        ("City".to_owned(), "centre".to_owned()),
    ];
    let pair = |l: &str, p: &str| Some((l.to_owned(), p.to_owned()));
    let none = MapLensState::default();
    // No label chosen: the first point property.
    assert_eq!(
        resolve_property(&points, None, &none),
        pair("Place", "location")
    );
    // The filter's label: its first point property.
    assert_eq!(
        resolve_property(&points, Some("City"), &none),
        pair("City", "location")
    );
    // A label with no point property shows nothing.
    assert_eq!(resolve_property(&points, Some("Event"), &none), None);
    // A choice wins while it belongs to the filter's label.
    let chosen = MapLensState {
        label: Some("City".into()),
        property: Some("centre".into()),
        ..MapLensState::default()
    };
    assert_eq!(
        resolve_property(&points, Some("City"), &chosen),
        pair("City", "centre")
    );
    assert_eq!(
        resolve_property(&points, None, &chosen),
        pair("City", "centre")
    );
    assert_eq!(
        resolve_property(&points, Some("Place"), &chosen),
        pair("Place", "location")
    );
}

#[test]
fn date_paths_follow_distinct_schema_steps_and_skip_inferred_dates() {
    use crate::explore::frame::ExploreFrame;
    use crate::explore::{PropertyKind, PropertyType};

    let entry = |label: &str, property: &str, kind| PropertyType {
        owner: Owner::Label(label.into()),
        property: property.into(),
        kind,
        sampled: 1,
        present: 1,
        share: 1.0,
        category_coverage: 0.,
        date_range: None,
    };
    let profile = TypeProfile {
        properties: vec![
            entry("Place", "on", PropertyKind::Date),
            entry("Place", "year", PropertyKind::YearInteger),
            entry("Event", "on", PropertyKind::DateTime { zoned: true }),
            entry("Event", "reported", PropertyKind::TextDate { unparsed: 0 }),
            entry("Other", "day", PropertyKind::Date),
        ],
        ..Default::default()
    };
    let patterns = [
        SchemaPattern::new("Place", "A", "Event"),
        SchemaPattern::new("Place", "A", "Event"),
        SchemaPattern::new("Event", "B", "Place"),
    ];
    let paths: Vec<_> = date_paths(&profile, &patterns, "Place").collect();
    assert_eq!(paths.len(), 3);
    assert_eq!(paths[0].date.name(), "Place.on");
    assert!(paths[0].step.is_none());
    assert!(paths[1].step.as_ref().unwrap().forward);
    assert!(!paths[2].step.as_ref().unwrap().forward);
    let mut frame = ExploreFrame::new();
    frame.set_label("Place");
    frame.set_date_path(paths[1].clone());
    assert!(!frame.has_conditions());
    let filter = frame.filter().unwrap();
    assert!(
        MapStatements::new(filter, "point", &PlaceWeight::Degree, 10)
            .unwrap()
            .filtered
            .is_none()
    );

    let many: Vec<_> = (0..MAX_DATE_PATHS)
        .map(|n| SchemaPattern::new("Place", &format!("R{n}"), "Event"))
        .collect();
    let mut paths = date_paths(&profile, &many, "Place");
    assert_eq!(paths.by_ref().take(MAX_DATE_PATHS).count(), MAX_DATE_PATHS);
    assert!(paths.next().is_some(), "the picker can signal truncation");
}
