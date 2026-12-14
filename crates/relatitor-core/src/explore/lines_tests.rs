use super::*;
use crate::result::{Column, ColumnType, Point, QueryKind, Timings};

fn pattern(from: &str, rel: &str, to: &str) -> SchemaPattern {
    SchemaPattern::new(from, rel, to)
}

/// The `lens` fixture's patterns, and a few more for the longer paths:
/// City -ROAD-> City, Record -ABOUT-> City, Member -LINKS-> Member and
/// Author -WROTE-> Book -SET_IN-> City (Author and Book have no points).
fn lens_patterns() -> Vec<SchemaPattern> {
    vec![
        pattern("City", "ROAD", "City"),
        pattern("Record", "ABOUT", "City"),
        pattern("Member", "LINKS", "Member"),
        pattern("Hub", "IN_HUB", "Member"),
    ]
}

fn labels(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

fn words(paths: &[CandidatePath]) -> Vec<String> {
    paths.iter().map(CandidatePath::words).collect()
}

#[test]
fn direct_paths_go_both_ways_along_a_loop() {
    let found = candidate_paths(&lens_patterns(), &labels(&["City"]), "City", 1);
    assert_eq!(words(&found), ["City -ROAD-> City", "City <-ROAD- City"]);
    assert!(found.iter().all(|p| p.steps.len() == 1 && p.to() == "City"));
}

#[test]
fn paths_through_one_label_come_after_the_direct_ones() {
    let found = candidate_paths(&lens_patterns(), &labels(&["City"]), "City", 2);
    let w = words(&found);
    assert_eq!(&w[..2], ["City -ROAD-> City", "City <-ROAD- City"]);
    assert!(
        w.contains(&"City <-ABOUT- Record -ABOUT-> City".to_owned()),
        "{w:?}"
    );
    // Shortest first, then by words.
    let lengths: Vec<usize> = found.iter().map(|p| p.steps.len()).collect();
    let mut sorted = lengths.clone();
    sorted.sort();
    assert_eq!(lengths, sorted);
    // Member and Hub are never reached: no pattern joins them to City.
    assert!(
        w.iter()
            .all(|p| !p.contains("Member") && !p.contains("Hub"))
    );
}

#[test]
fn paths_through_two_labels_use_each_once() {
    let patterns = vec![
        pattern("Place", "HOME_OF", "Author"),
        pattern("Author", "WROTE", "Book"),
        pattern("Book", "SET_IN", "Place"),
    ];
    let found = candidate_paths(&patterns, &labels(&["Place"]), "Place", 3);
    assert_eq!(
        words(&found),
        [
            // Two steps: back along the same type, which the schema has.
            "Place -HOME_OF-> Author <-HOME_OF- Place",
            "Place <-SET_IN- Book -SET_IN-> Place",
            // Three steps, through two labels.
            "Place -HOME_OF-> Author -WROTE-> Book -SET_IN-> Place",
            "Place <-SET_IN- Book <-WROTE- Author <-HOME_OF- Place",
        ]
    );
    // An intermediate label is never used twice: Place -HOME_OF-> Author
    // -WROTE-> Book <-WROTE- Author would pass through Author twice.
    let found = candidate_paths(&patterns, &labels(&["Place"]), "Place", 3);
    for path in &found {
        let mid: Vec<&str> = path.intermediates().collect();
        let distinct: BTreeSet<&str> = mid.iter().copied().collect();
        assert_eq!(mid.len(), distinct.len(), "{}", path.words());
    }
    // Two steps at most: only the paths back along one type.
    assert_eq!(
        candidate_paths(&patterns, &labels(&["Place"]), "Place", 2).len(),
        2
    );
}

#[test]
fn the_end_is_always_a_label_with_points() {
    let patterns = vec![
        pattern("City", "ROAD", "City"),
        pattern("Record", "ABOUT", "City"),
        pattern("City", "IN", "Country"),
    ];
    let points = labels(&["City"]);
    let found = candidate_paths(&patterns, &points, "City", 3);
    assert!(!found.is_empty());
    for path in &found {
        assert!(points.iter().any(|l| l == path.to()), "{}", path.words());
    }
    // A label with no points is never a start either.
    assert!(candidate_paths(&patterns, &points, "Record", 3).is_empty());
}

#[test]
fn every_step_is_a_pattern_of_the_schema() {
    let patterns = vec![
        pattern("City", "ROAD", "City"),
        pattern("Record", "ABOUT", "City"),
        pattern("Event", "HELD_IN", "Place"),
        pattern("Person", "ATTENDED", "Event"),
    ];
    let points = labels(&["City", "Place"]);
    for from in ["City", "Place"] {
        for path in candidate_paths(&patterns, &points, from, 3) {
            let mut at = path.from.clone();
            for step in &path.steps {
                let exists = if step.forward {
                    patterns.contains(&pattern(&at, &step.rel_type, &step.to))
                } else {
                    patterns.contains(&pattern(&step.to, &step.rel_type, &at))
                };
                assert!(exists, "{} has a step the schema lacks", path.words());
                at = step.to.clone();
            }
        }
    }
    // The typed fixture's shape: Place <-HELD_IN- Event -HELD_IN-> Place.
    let found = candidate_paths(&patterns, &points, "Place", 2);
    assert_eq!(words(&found), ["Place <-HELD_IN- Event -HELD_IN-> Place"]);
}

#[test]
fn the_list_is_capped() {
    let mut patterns = Vec::new();
    for i in 0..30 {
        patterns.push(pattern("City", &format!("R{i:02}"), "City"));
    }
    let found = candidate_paths(&patterns, &labels(&["City"]), "City", 3);
    assert_eq!(found.len(), MAX_CANDIDATES);
    assert!(found.iter().all(|p| p.steps.len() == 1));
    assert_eq!(
        candidate_paths(&patterns, &labels(&["City"]), "City", 0).len(),
        0
    );
}

#[test]
fn point_labels_are_each_once() {
    let points = vec![
        ("City".to_owned(), "location".to_owned()),
        ("City".to_owned(), "centre".to_owned()),
        ("Place".to_owned(), "at".to_owned()),
    ];
    assert_eq!(point_labels(&points), labels(&["City", "Place"]));
}

fn road() -> CandidatePath {
    CandidatePath {
        from: "City".into(),
        steps: vec![PathStep {
            rel_type: "ROAD".into(),
            forward: true,
            to: "City".into(),
        }],
    }
}

fn via_record() -> CandidatePath {
    CandidatePath {
        from: "City".into(),
        steps: vec![
            PathStep {
                rel_type: "ABOUT".into(),
                forward: false,
                to: "Record".into(),
            },
            PathStep {
                rel_type: "ABOUT".into(),
                forward: true,
                to: "City".into(),
            },
        ],
    }
}

#[test]
fn the_statement_quotes_names_and_takes_values_as_parameters() {
    let compiled = lines_statement(&via_record(), "location", "location", &[11, 42], 500).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH (a:`City`)<-[:`ABOUT`]-(x1:`Record`)-[:`ABOUT`]->(b:`City`)\n\
         WHERE id(a) IN $ids AND a <> b\n\
         WITH a, b, a[$fromProperty] AS fromPlace, b[$toProperty] AS toPlace\n\
         WHERE fromPlace.srid IN $srids AND toPlace.srid IN $srids\n\
         WITH a, b, fromPlace, toPlace, count(*) AS paths\n\
         ORDER BY paths DESC, id(a), id(b) LIMIT $limit\n\
         RETURN id(a) AS fromId, fromPlace, id(b) AS toId, toPlace, paths, coalesce(b.name,b.title,b.caption,b.label) AS toName"
    );
    // No id, property or number in the text.
    for value in ["11", "42", "location", "500", "501", "4326"] {
        assert!(!compiled.statement.contains(value), "{value}");
    }
    assert_eq!(
        compiled.params.get("ids"),
        Some(&Value::List(vec![Value::Integer(11), Value::Integer(42)]))
    );
    assert_eq!(
        compiled.params.get("fromProperty"),
        Some(&Value::String("location".into()))
    );
    // One more than the cap, so the cap can be told.
    assert_eq!(compiled.params.get("limit"), Some(&Value::Integer(501)));
    assert!(compiled.second_step.is_none());

    // A name with a backtick is quoted, never closed early.
    let odd = CandidatePath {
        from: "Ci`ty".into(),
        steps: vec![PathStep {
            rel_type: "RO AD".into(),
            forward: false,
            to: "Pl`ace".into(),
        }],
    };
    let compiled = lines_statement(&odd, "p", "q", &[], 10).unwrap();
    assert!(
        compiled
            .statement
            .starts_with("MATCH (a:`Ci``ty`)<-[:`RO AD`]-(b:`Pl``ace`)\n"),
        "{}",
        compiled.statement
    );
}

#[test]
fn a_bad_path_or_property_does_not_compile() {
    let empty = CandidatePath {
        from: "City".into(),
        steps: Vec::new(),
    };
    assert_eq!(
        lines_statement(&empty, "location", "location", &[1], 5),
        Err(FilterError::NoLabel)
    );
    assert_eq!(
        lines_statement(&road(), "", "location", &[1], 5),
        Err(FilterError::NoProperty)
    );
    assert_eq!(
        lines_statement(&road(), "location", "", &[1], 5),
        Err(FilterError::NoProperty)
    );
}

#[test]
fn the_paths_statement_reads_one_pair() {
    let compiled = paths_statement(&road(), 3, 7, PATHS_SHOWN).unwrap();
    assert_eq!(
        compiled.statement,
        "MATCH p = (a:`City`)-[:`ROAD`]->(b:`City`)\n\
         WHERE id(a) = $fromId AND id(b) = $toId\n\
         RETURN p LIMIT $limit"
    );
    assert_eq!(compiled.params.get("fromId"), Some(&Value::Integer(3)));
    assert_eq!(compiled.params.get("toId"), Some(&Value::Integer(7)));
    assert_eq!(compiled.params.get("limit"), Some(&Value::Integer(25)));
}

fn result(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
    ResultSet {
        columns: columns
            .iter()
            .map(|name| Column {
                name: (*name).to_owned(),
                column_type: ColumnType::Any,
            })
            .collect(),
        kept_rows: rows.len() as u64,
        total_rows: rows.len() as u64,
        rows,
        truncated: false,
        query_kind: QueryKind::Read,
        timings: Timings::default(),
        plan: None,
        notifications: Vec::new(),
    }
}

fn wgs(lon: f64, lat: f64) -> Value {
    Value::Point(Point {
        srid: Point::SRID_WGS84,
        x: lon,
        y: lat,
        z: None,
    })
}

#[test]
fn pairs_are_read_by_column_name() {
    let rows = vec![
        vec![
            Value::Integer(1),
            wgs(-8.6, 41.1),
            Value::Integer(2),
            wgs(-8.4, 40.2),
            Value::Integer(3),
        ],
        // A Cartesian end is skipped.
        vec![
            Value::Integer(10),
            wgs(-3.7, 40.4),
            Value::Integer(11),
            Value::Point(Point {
                srid: Point::SRID_CARTESIAN,
                x: 3.,
                y: 4.,
                z: None,
            }),
            Value::Integer(1),
        ],
    ];
    let read = result(&["fromId", "fromPlace", "toId", "toPlace", "paths"], rows);
    assert_eq!(
        pairs_of(&read),
        [Pair {
            from_id: "1".into(),
            from: LonLat::new(-8.6, 41.1),
            to_id: "2".into(),
            to: LonLat::new(-8.4, 40.2),
            paths: 3,
        }]
    );
    assert!(pairs_of(&result(&["fromId"], Vec::new())).is_empty());
}

#[test]
fn the_cap_is_stated_only_when_it_applies() {
    assert_eq!(capped_words(13, 500), None);
    assert_eq!(capped_words(500, 500), None);
    assert_eq!(
        capped_words(501, 500).as_deref(),
        Some("500 of more than 500 pairs, the most paths first")
    );
    assert_eq!(
        capped_words(1_001, 1_000).as_deref(),
        Some("1,000 of more than 1,000 pairs, the most paths first")
    );
    assert_eq!(pairs_words(1, 500), "1 pair");
    assert_eq!(pairs_words(13, 500), "13 pairs");
    assert_eq!(pairs_words(0, 500), "0 pairs");
    assert_eq!(paths_words(1), "1 path");
    assert_eq!(paths_words(2_400), "2,400 paths");
}

#[test]
fn widths_follow_the_count_on_a_square_root_scale() {
    assert_eq!(line_width(0, 0), MIN_LINE);
    assert_eq!(line_width(9, 9), MAX_LINE);
    assert_eq!(line_width(0, 9), MIN_LINE);
    let quarter = line_width(1, 4);
    assert!((quarter - (MIN_LINE + (MAX_LINE - MIN_LINE) * 0.5)).abs() < 1e-6);
    assert!(line_width(2, 4) > quarter && line_width(2, 4) < MAX_LINE);
    assert_eq!(line_width(20, 4), MAX_LINE);
}

/// The cross product of the chord and the line to the control point: with y
/// down, positive means the control point is right of the travel direction.
fn side(from: (f64, f64), to: (f64, f64)) -> f64 {
    let c = bend_control(from, to);
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    dx * (c.1 - from.1) - dy * (c.0 - from.0)
}

#[test]
fn every_line_bends_to_the_right_of_its_direction() {
    // East: the right is south, down the screen.
    let c = bend_control((0., 0.), (100., 0.));
    assert!(
        (c.0 - 50.).abs() < 1e-9 && (c.1 - 20.).abs() < 1e-9,
        "{c:?}"
    );
    for (from, to) in [
        ((0., 0.), (100., 0.)),
        ((10., 80.), (-40., 5.)),
        ((300., 20.), (310., 400.)),
        ((-5., -5.), (-60., -1.)),
    ] {
        assert!(side(from, to) > 0., "{from:?} to {to:?}");
        // Swapping the ends flips the side.
        assert!(side(to, from) > 0.);
        let there = bend_control(from, to);
        let back = bend_control(to, from);
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let cross = |c: (f64, f64)| dx * (c.1 - from.1) - dy * (c.0 - from.0);
        assert!(cross(there) > 0. && cross(back) < 0.);
        // The bend is a fifth of the chord.
        let chord = (dx * dx + dy * dy).sqrt();
        let middle = ((from.0 + to.0) / 2., (from.1 + to.1) / 2.);
        let off = ((there.0 - middle.0).powi(2) + (there.1 - middle.1).powi(2)).sqrt();
        assert!((off - BEND * chord).abs() < 1e-9);
    }
}

#[test]
fn arcs_start_and_end_on_their_places() {
    let points = arc_points((10., 20.), (110., 20.), ARC_SEGMENTS);
    assert_eq!(points.len(), ARC_SEGMENTS + 1);
    assert_eq!(points[0], (10., 20.));
    assert_eq!(points[ARC_SEGMENTS], (110., 20.));
    // The middle of the curve is half the bend from the chord, on the right.
    let mid = points[ARC_SEGMENTS / 2];
    assert!(
        (mid.0 - 60.).abs() < 1e-9 && (mid.1 - 30.).abs() < 1e-9,
        "{mid:?}"
    );
    assert_eq!(arc_points((0., 0.), (1., 1.), 0).len(), 2);
}

#[test]
fn arcs_take_the_short_chord_before_bending_in_both_directions() {
    // One pixel per degree of longitude, with the date line at both edges.
    let v = Viewport::new(360., 360.);
    for (from, to, dx) in [(179., -179., 2.), (-179., 179., -2.), (-10., 20., 30.)] {
        let points = arc_on_screen(&v, LonLat::new(from, 0.), LonLat::new(to, 0.));
        let (a, mid, b) = (points[0], points[ARC_SEGMENTS / 2], points[ARC_SEGMENTS]);
        assert!((b.x - a.x - dx).abs() < 1e-9);
        // With y down, eastbound arcs bow south, westbound arcs north.
        assert!((mid.y - a.y - BEND * dx / 2.).abs() < 1e-9);
        let shifts = v.copy_offsets(a.x.min(b.x), a.x.max(b.x));
        assert_eq!(shifts.len(), if from.abs() == 179. { 2 } else { 1 });
    }
}

#[test]
fn the_line_under_the_pointer_is_found_top_most_first() {
    let a = (arc_points((0., 0.), (100., 0.), ARC_SEGMENTS), 2.);
    let b = (arc_points((0., 0.), (100., 0.), ARC_SEGMENTS), 6.);
    // On the curve's middle, (50, 10): both lines, the later one wins.
    assert_eq!(line_hit(&[a.clone(), b.clone()], (50., 10.)), Some(1));
    assert_eq!(line_hit(std::slice::from_ref(&a), (50., 10.)), Some(0));
    // Within half the width and the slop.
    assert_eq!(line_hit(std::slice::from_ref(&a), (50., 13.5)), Some(0));
    assert_eq!(line_hit(std::slice::from_ref(&a), (50., 14.5)), None);
    // The straight chord is not the line: it bends away from it.
    assert_eq!(line_hit(std::slice::from_ref(&a), (50., 0.)), None);
    assert_eq!(line_hit(&[], (0., 0.)), None);
}

#[test]
fn path_words_follow_each_relationship_s_direction() {
    use crate::result::{Path, Relationship};
    let node = |id: i64, label: &str, name: &str| Node {
        id,
        labels: vec![label.into()],
        properties: [("name".to_owned(), Value::String(name.into()))]
            .into_iter()
            .collect(),
    };
    let rel = |id: i64, start: i64, end: i64| Relationship {
        id,
        start,
        end,
        rel_type: "ABOUT".into(),
        properties: Default::default(),
    };
    let path = Path {
        nodes: vec![
            node(1, "City", "Lisbon"),
            node(5, "Record", "Record 2"),
            node(2, "City", "Porto"),
        ],
        relationships: vec![rel(9, 5, 1), rel(10, 5, 2)],
    };
    let read = result(&["p"], vec![vec![Value::Path(path)]]);
    assert_eq!(
        path_words(&read),
        ["Lisbon <-ABOUT- Record 2 -ABOUT-> Porto"]
    );
}
