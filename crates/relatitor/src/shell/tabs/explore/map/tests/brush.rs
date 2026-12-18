use super::*;

/// #415. Drag in reverse, edit the same range from Time, then clear it.
fn check_brush(choice: ThemeChoice, cx: &mut TestAppContext) {
    use relatitor_core::explore::frame::{ChipKind, chips};
    use relatitor_core::result::Date;
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_map(&shell, &path, cx);
    settle(&shell, cx, "schema", |s, _| s.map_line_paths_read(id));
    let click = |key: &'static str, cx: &mut VisualTestContext| {
        let at = cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    };
    click("map-date-picker", cx);
    // Only on and startsAt are real dates. reported and year are inferred.
    assert!(drawn("map-date-path-1", cx));
    assert!(!drawn("map-date-path-2", cx));
    click("map-date-path-0", cx);
    settle(&shell, cx, "brush counts", |s, _| {
        s.time_lens(id).unwrap().state.months().is_some()
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("map-brush-2024-08", cx));
    let mar = cx.debug_bounds("map-brush-2024-03").unwrap().center();
    let jan = cx.debug_bounds("map-brush-2024-01").unwrap().center();
    drag(mar, jan, cx);
    settle(&shell, cx, "five faded dots", |s, cx| {
        s.map_view(id).unwrap().read(cx).overlays().iter().any(|layer| {
            matches!(&layer.shape, OverlayShape::Dots(d) if d.len() == 8 && d.iter().filter(|d| d.faded).count() == 5)
        })
    });
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Lisbon", "Nairobi", "Tokyo"]
    );
    assert!(drawn("map-selected-2024-02", cx));
    assert!(!drawn("map-selected-2024-04", cx));
    let date = |month, day| Date {
        year: 2024,
        month,
        day,
    };
    shell.read_with(cx, |s, _| {
        let f = s.explore_frame(id).unwrap().filter().unwrap();
        assert_eq!(f.label, "Place");
        assert_eq!(
            chips(f)
                .iter()
                .find(|c| c.kind == ChipKind::Dates)
                .unwrap()
                .text,
            "Event.on · 1 Jan – 31 Mar 2024"
        );
        let range = f.dates.as_ref().unwrap();
        assert_eq!(range.step().unwrap().rel_type, "HELD_IN");
        assert_eq!(s.map_choice(id).unwrap().property, "location");
        let counts = &s.time_lens(id).unwrap().state;
        assert_eq!(counts.months().unwrap().len(), 20);
        assert!(counts.years().is_none() && counts.days().is_none());
    });
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    settle(&shell, cx, "the brushed year", |s, cx| {
        s.time_lens(id)
            .unwrap()
            .state
            .days()
            .is_some_and(|d| d.year == 2024 && d.total() == 8)
            && !s.explore_dates(id).unwrap().is_busy(cx)
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("time-selected-2024-03-31", cx));
    assert!(!drawn("time-selected-2024-04-01", cx));
    let panel = shell.read_with(cx, |s, _| s.explore_dates(id).unwrap().panel.clone());
    assert_eq!(
        panel.read_with(cx, |p, _| p.state().chosen),
        Some((date(1, 1), date(4, 1)))
    );
    assert!(drawn("explore-time-picker-summary-top", cx));
    click("time-cell-2024-02-08", cx);
    assert_eq!(panel.read_with(cx, |p, _| p.state().shown), (2024, 2));
    assert_eq!(
        panel.read_with(cx, |p, _| p.state().chosen),
        Some((date(2, 8), date(2, 9)))
    );
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(&shell, cx, "the February event", |s, _| {
        s.map_settled(id) && s.map_places(id).iter().filter(|p| p.in_filter).count() == 1
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi"]);
    assert!(drawn("map-selected-2024-02", cx));
    assert!(!drawn("map-selected-2024-01", cx));
    click("map-brush-clear", cx);
    settle(&shell, cx, "the clear", |s, _| {
        s.map_settled(id) && s.map_places(id).iter().all(|p| p.in_filter)
    });
    assert!(drawn("map-brush", cx));
    assert!(!drawn("explore-chip-dates", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    cx.run_until_parked();
    assert_eq!(panel.read_with(cx, |p, _| p.state().chosen), None);

    // Changing the date property in Time keeps both place predicates.
    shell.update(cx, |s, cx| {
        use relatitor_core::explore::filter::AreaFilter;
        s.set_map_area(
            id,
            Some(AreaFilter::Box {
                property: "location".into(),
                west: -30.,
                south: -10.,
                east: 40.,
                north: 70.,
            }),
            cx,
        )
        .unwrap();
        s.set_explore_text(id, "name", "a", cx).unwrap();
        s.set_time_property_named(id, "Event.startsAt", cx).unwrap();
    });
    settle(&shell, cx, "the narrowed year", |s, _| {
        s.time_lens(id)
            .unwrap()
            .state
            .months()
            .is_some_and(|m| m.len() == 5)
    });
    panel.update(cx, |p, cx| {
        p.set_mode(relatitor_core::explore::calendar::PickMode::Day, cx);
        p.click(date(2, 8), cx);
    });
    cx.run_until_parked();
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(&shell, cx, "the narrowed places", |s, _| s.map_settled(id));
    assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi"]);
    assert!(drawn("map-selected-2024-02", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    shell.update(cx, |s, cx| s.remove_explore_chip(id, ChipKind::Dates, cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Map, cx)));
    settle(&shell, cx, "only area and text", |s, _| s.map_settled(id));
    assert_eq!(in_filter_names(&shell, id, cx), ["Nairobi", "Reykjavik"]);
    assert!(!drawn("map-selected-2024-02", cx));
}

#[gpui::test]
fn map_brush_dark(cx: &mut TestAppContext) {
    check_brush(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn map_brush_light(cx: &mut TestAppContext) {
    check_brush(ThemeChoice::Light, cx);
}

/// #718. The shared dates describe the days inside the brush. The
/// exclusive boundary belongs in the details and the query.
#[gpui::test]
fn show_cypher_inclusive_dates_with_polygon_and_related_records(cx: &mut TestAppContext) {
    use crate::shell::tabs::explore::tests::click;
    use relatitor_core::explore::filter::AreaFilter;
    use relatitor_core::explore::frame::{ChipKind, chips};

    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_map(&shell, &path, cx);
        let area = AreaFilter::Polygon {
            property: "location".into(),
            ring: vec![(-10., 38.), (-8., 38.), (-8.5, 42.5)],
        };
        shell.update(cx, |s, cx| {
            s.set_map_area(id, Some(area.clone()), cx).unwrap()
        });
        settle(&shell, cx, "the polygon and schema", |s, _| {
            s.map_settled(id) && s.map_line_paths_read(id)
        });
        assert_eq!(
            in_filter_names(&shell, id, cx),
            ["Coimbra", "Lisbon", "Porto"]
        );
        click("map-date-picker", cx);
        click("map-date-path-0", cx);
        settle(&shell, cx, "the months", |s, _| {
            s.time_lens(id).unwrap().state.months().is_some()
        });
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let first = cx.debug_bounds("map-brush-2020-10").unwrap().center();
        let last = cx.debug_bounds("map-brush-2021-12").unwrap().center();
        drag(first, last, cx);
        settle(&shell, cx, "the brushed polygon", |s, _| s.map_settled(id));
        assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon"]);
        assert!(drawn("map-selected-2021-12", cx));
        assert!(!drawn("map-selected-2022-01", cx));
        let detail = "Exclusive end ($to) · 2022-01-01";
        let map_query = shell
            .update(cx, |s, cx| s.open_show_cypher(id, cx))
            .unwrap()
            .unwrap();
        cx.run_until_parked();
        assert!(drawn(detail, cx));
        assert_eq!(
            map_query.exclusive_date_end.as_ref(),
            map_query.params.get("to")
        );
        shell.update(cx, |s, cx| s.close_explore_popover(id, cx));
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
        settle(&shell, cx, "the City table", |s, cx| {
            s.explore_lens_settled(id, cx)
        });
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.explore_match_count(id, cx), Some(1));
            let table = s.explore.get(id).unwrap().table.table().unwrap().read(cx);
            assert!(table.all_text().contains("Lisbon"));
            let filter = s.explore_frame(id).unwrap().filter().unwrap();
            let chip = chips(filter)
                .into_iter()
                .find(|c| c.kind == ChipKind::Dates)
                .unwrap();
            assert_eq!(chip.text, "Record.on · 1 Oct 2020 – 31 Dec 2021");
            assert_eq!(
                s.explore_dates_words(id).as_deref(),
                Some("1 Oct 2020 – 31 Dec 2021")
            );
        });

        click("explore-dates", cx);
        assert!(drawn(detail, cx));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!drawn(detail, cx));
        let query = shell
            .update(cx, |s, cx| s.open_show_cypher(id, cx))
            .unwrap()
            .unwrap();
        cx.run_until_parked();
        assert!(drawn(detail, cx));
        assert!(query.statement.contains("(n)<-[:`ABOUT`]-(d:`Record`)"));
        assert!(
            query
                .statement
                .contains("d[$dateProperty] >= $from AND d[$dateProperty] < $to")
        );
        assert_eq!(
            relatitor_core::query::param_row("from", &query.params["from"]).text,
            "2020-10-01"
        );
        assert_eq!(
            relatitor_core::query::param_row("to", &query.params["to"]).text,
            "2022-01-01"
        );
        assert_eq!(query.exclusive_date_end, map_query.exclusive_date_end);
        shell.update(cx, |s, cx| s.close_explore_popover(id, cx));
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
        settle(&shell, cx, "the City graph", |s, cx| {
            s.explore_lens_settled(id, cx)
        });
        assert_eq!(
            shell.read_with(cx, |s, cx| s.explore_match_count(id, cx)),
            Some(1)
        );
        let graph_query = shell
            .update(cx, |s, cx| s.open_show_cypher(id, cx))
            .unwrap()
            .unwrap();
        cx.run_until_parked();
        assert!(drawn(detail, cx));
        assert_eq!(graph_query.exclusive_date_end, map_query.exclusive_date_end);
        shell.update(cx, |s, cx| s.close_explore_popover(id, cx));
        cx.run_until_parked();
        click("explore-chip-dates-remove", cx);
        assert_eq!(frame_area(&shell, id, cx), Some(area));
        assert!(!drawn("explore-chip-dates", cx));
        assert!(drawn("explore-chip-area", cx));
    }
}

fn dated_places() -> Option<(Scratch, PathBuf)> {
    let (dir, path) = copy_of("typed")?;
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("MATCH (p:Place) SET p.opened = date({year:2024, month:p.id + 1, day:1})")
            .unwrap();
        // Only Lisbon and Nairobi have a second point to map.
        db.connect()
            .unwrap()
            .query("MATCH (p:Place) WHERE p.id < 2 SET p.second = p.location")
            .unwrap();
        db.checkpoint().unwrap();
    }
    Some((dir, path))
}

#[gpui::test]
fn map_brush_on_a_dated_place(cx: &mut TestAppContext) {
    let Some((_dir, path)) = dated_places() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    settle(&shell, cx, "schema", |s, _| s.map_line_paths_read(id));
    // A range made with the date picker should light the same months
    // without needing to pick the direct date a second time.
    let day = |month| relatitor_core::result::Date {
        year: 2024,
        month,
        day: 1,
    };
    shell.update(cx, |s, cx| {
        s.set_explore_dates(
            id,
            super::super::super::dates::Surface::Popover,
            (day(4), day(6)),
            cx,
        )
        .unwrap();
    });
    settle(&shell, cx, "direct month counts", |s, _| {
        s.map_settled(id) && s.time_lens(id).unwrap().state.months().is_some()
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn("map-selected-2024-04", cx));
    assert!(drawn("map-selected-2024-05", cx));
    assert_eq!(in_filter_names(&shell, id, cx), ["Sao Paulo", "Sydney"]);
    let jan = cx.debug_bounds("map-brush-2024-01").unwrap().center();
    let mar = cx.debug_bounds("map-brush-2024-03").unwrap().center();
    drag(jan, mar, cx);
    settle(&shell, cx, "three dated places", |s, _| s.map_settled(id));
    assert_eq!(
        in_filter_names(&shell, id, cx),
        ["Lisbon", "Nairobi", "Tokyo"]
    );

    // Choosing a different point on the same label keeps the date range
    // and changes the counts both on the brush and after switching to Time.
    shell.update(cx, |s, cx| {
        s.set_map_property(id, "Place", "second", cx).unwrap();
        super::super::prepare(s, id, cx);
        assert!(matches!(
            s.explore.get(id).unwrap().map.load.presentation(),
            Presentation::Loading { previous: None }
        ));
    });
    settle(&shell, cx, "two places with a second point", |s, _| {
        s.map_settled(id)
            && s.time_lens(id)
                .unwrap()
                .state
                .months()
                .is_some_and(|m| m.len() == 2)
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon", "Nairobi"]);
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Time, cx)));
    settle(&shell, cx, "Time on the second point", |s, cx| {
        s.time_lens(id)
            .unwrap()
            .state
            .days()
            .is_some_and(|d| d.total() == 2)
            && !s.explore_dates(id).unwrap().is_busy(cx)
    });
    shell.read_with(cx, |s, _| {
        use crate::shell::tabs::explore::lens_choice;
        use relatitor_core::explore::frame::LensChoice;
        assert!(
            matches!(lens_choice(s, id), LensChoice::Time { point: Some(p), .. } if p == "second")
        );
        assert!(
            s.explore_frame(id)
                .unwrap()
                .filter()
                .unwrap()
                .dates
                .is_some()
        );
    });
}

/// Direct dates need only the type profile. A failed schema read stays
/// visible alongside them and in Lines, unlike a valid empty schema.
fn check_schema(choice: ThemeChoice, cx: &mut TestAppContext) {
    use super::super::{MapPopover, schema::Read};

    let Some((_dir, path)) = dated_places() else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_lines(&shell, &path, cx);
    let snapshot = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .session()
            .unwrap()
            .snapshot_time()
    });
    shell.update(cx, |s, cx| {
        s.map_lens_mut(id).unwrap().schema.read = Read::Pending(snapshot);
        s.toggle_map_popover(id, MapPopover::Dates, cx);
    });
    cx.run_until_parked();
    assert!(drawn("map-date-path-0", cx));
    assert!(!drawn("map-date-path-1", cx));
    assert!(!drawn("map-schema-failed", cx));

    shell.update(cx, |s, cx| {
        s.map_lens_mut(id).unwrap().schema.read =
            Read::Finished(snapshot, Err("Read timed out".into()));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(drawn("map-date-path-0", cx));
    assert!(drawn("map-schema-failed", cx));
    shell.update(cx, |s, cx| s.toggle_map_popover(id, MapPopover::Lines, cx));
    cx.run_until_parked();
    assert!(drawn("map-schema-failed", cx));
    assert!(matches!(
        shell.read_with(cx, |s, _| s.map_line_paths(id)),
        Some(Err(_))
    ));

    shell.update(cx, |s, cx| {
        s.map_lens_mut(id).unwrap().schema.read = Read::Finished(snapshot, Ok(Vec::new()));
        cx.notify();
    });
    cx.run_until_parked();
    assert!(!drawn("map-schema-failed", cx));
    assert!(
        shell
            .read_with(cx, |s, _| s.map_line_paths(id))
            .unwrap()
            .unwrap()
            .is_empty()
    );

    // Many relationship types can expose the same date property.
    shell.update(cx, |s, cx| {
        use relatitor_core::catalog::SchemaPattern;
        use relatitor_core::explore::map::MAX_DATE_PATHS;
        let patterns = (0..MAX_DATE_PATHS)
            .map(|i| SchemaPattern::new("Event", &format!("AT_{i}"), "Place"))
            .collect();
        s.map_lens_mut(id).unwrap().schema.read = Read::Finished(snapshot, Ok(patterns));
        s.toggle_map_popover(id, MapPopover::Dates, cx);
    });
    cx.run_until_parked();
    assert!(drawn("map-date-limit", cx));
    assert!(drawn("map-date-path-0", cx));
}

#[gpui::test]
fn map_schema_dark(cx: &mut TestAppContext) {
    check_schema(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn map_schema_light(cx: &mut TestAppContext) {
    check_schema(ThemeChoice::Light, cx);
}
