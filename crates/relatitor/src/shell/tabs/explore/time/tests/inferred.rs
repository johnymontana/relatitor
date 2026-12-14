use super::*;

fn inferred_heatmap_and_unparsed(choice: ThemeChoice, cx: &mut TestAppContext) {
    use relatitor_core::explore::time::{INFERRED_NOTE, inferred_statement, unparsed_words};
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_explore_on(&shell, &path, "Record", cx);
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    settle(&shell, cx, "the property", |s, _| {
        s.time_lens(id)
            .is_some_and(|l| l.state.property().is_some())
    });
    // The real date comes first; the text date is listed after it.
    let first = shell.read_with(cx, |s, _| {
        s.time_lens(id).unwrap().state.property().cloned().unwrap()
    });
    assert_eq!(first.name(), "Record.on");
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Record.noted", cx)
            .expect("Record.noted is listed")
    });
    settle(&shell, cx, "the inferred counts", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.inferred().is_some())
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();

    let (property, counts, days) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (
            state.property().cloned().unwrap(),
            state.inferred().unwrap().as_ref().clone(),
            state.days().unwrap().as_ref().clone(),
        )
    });
    assert!(property.is_inferred());
    assert_eq!(property.kind_words(), "TEXT · inferred");
    assert_eq!(counts.total(), 18);
    assert_eq!(counts.unparsed.count, 6);
    assert_eq!(counts.unparsed.samples.len(), 5);
    assert!(
        unparsed_words(&counts.unparsed).starts_with("6 nodes hold 6 values that were not read: ")
    );
    // The latest year with data, on the heatmap like a real date.
    assert_eq!(days.year, 2023);
    assert!(days.total() > 0);
    assert!(drawn(cx, "explore-time-heatmap".into()));
    assert!(drawn(cx, "explore-time-inferred".into()));
    assert!(drawn(cx, "explore-time-inferred-note".into()));
    assert!(drawn(cx, "explore-time-unparsed".into()));
    // No date picker: it would set a filter the engine cannot run.
    assert!(drawn(cx, "explore-time-no-picker".into()));
    assert!(!drawn(cx, "explore-time-picker".into()));
    assert!(!INFERRED_NOTE.is_empty());

    // The note's colours are tokens of the theme in use.
    let theme = cx.update(|_, cx| cx.theme().clone());
    let expected = match choice {
        ThemeChoice::Light => Theme::light(),
        _ => Theme::dark(),
    };
    assert_eq!(theme, expected);
    assert_eq!(
        super::super::inferred_colours(&theme),
        (expected.warn, expected.raised, expected.line)
    );

    // A click on a day sets no filter and says why.
    let (day, _) = days.by_day.iter().next().map(|(d, c)| (*d, *c)).unwrap();
    let at = bounds(cx, cell_selector(day)).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    let dates = shell.read_with(cx, |s, _| {
        s.explore_frame(id)
            .and_then(|f| f.filter())
            .and_then(|f| f.dates.clone())
    });
    assert_eq!(dates, None);
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(cx, "explore-time-inferred-refused".into()));
    assert!(
        shell
            .update(cx, |s, cx| s.time_select_days(id, day, day, cx))
            .is_err()
    );

    // Show Cypher shows the one statement the lens ran.
    let frame_filter = shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter().cloned());
    let expected =
        inferred_statement(&lens_filter_of(frame_filter.as_ref(), &property), "noted").unwrap();
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown, expected);
}

fn lens_filter_of(
    frame: Option<&relatitor_core::explore::filter::Filter>,
    property: &relatitor_core::explore::time::TimeProperty,
) -> relatitor_core::explore::filter::Filter {
    relatitor_core::explore::time::lens_filter(frame, property)
}

/// Issue #336, acceptance 1: choosing the text-date property shows the
/// heatmap marked as inferred and lists the unparsed values; acceptance 2:
/// the note reads its colours from tokens. Dark theme.
#[gpui::test]
fn choosing_the_text_date_property_shows_an_inferred_heatmap_and_the_unparsed_values(
    cx: &mut TestAppContext,
) {
    inferred_heatmap_and_unparsed(ThemeChoice::Dark, cx);
}

/// The same in the light theme.
#[gpui::test]
fn choosing_the_text_date_property_shows_an_inferred_heatmap_in_light(cx: &mut TestAppContext) {
    inferred_heatmap_and_unparsed(ThemeChoice::Light, cx);
}

/// A year property shows the Year grain only, and refuses the others.
#[gpui::test]
fn a_year_property_shows_the_year_grain_only(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_explore_on(&shell, &path, "Record", cx);
    shell.update(cx, |s, cx| {
        assert!(s.select_lens(id, Lens::Time, cx));
    });
    settle(&shell, cx, "the property", |s, _| {
        s.time_lens(id)
            .is_some_and(|l| l.state.property().is_some())
    });
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Record.year", cx)
            .expect("Record.year is listed")
    });
    settle(&shell, cx, "the years", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.inferred().is_some())
    });
    shell.update(cx, |s, cx| s.set_time_grain(id, TimeGrain::Day, cx));
    cx.run_until_parked();
    let (grain, years) = shell.read_with(cx, |s, _| {
        let state = &s.time_lens(id).unwrap().state;
        (state.grain, state.years().unwrap().as_ref().clone())
    });
    assert_eq!(grain, TimeGrain::Year);
    assert_eq!(years.iter().map(|(_, c)| c).sum::<u64>(), 24);
    assert!(drawn(cx, "explore-time-bars-year".into()));
    assert!(drawn(cx, "explore-time-year-only".into()));
    // #552: the only available grain remains visible next to the property,
    // even with the Inspector open at the minimum window width.
    for width in [1172., 968.] {
        cx.simulate_resize(size(px(width), px(762.)));
        cx.run_until_parked();
        let bar = bounds(cx, "explore-time-bar".into());
        let grain = bounds(cx, "explore-time-grain".into());
        assert!(grain.right() <= bar.right() - px(8.));
        assert!(grain.size.width >= px(30.));
        assert!(grain.bottom() <= bar.bottom());
        assert!(!drawn(cx, "explore-time-previous".into()));
        assert!(!drawn(cx, "explore-time-next".into()));
    }
    assert!(drawn(cx, "explore-time-inferred".into()));
    assert!(!drawn(cx, "explore-time-unparsed".into()));
}

/// #553: a sparse historical outlier and a long modern run, as in books.rl.
/// Never depend on horizontal scrolling to see the end of the year axis.
#[gpui::test]
fn dense_year_chart_keeps_the_last_bar_and_tick_inside_the_pane(cx: &mut TestAppContext) {
    let (_dir, path) = temporary_store("publication-years");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        let mut connection = db.connect().unwrap();
        connection
            .query("CREATE (:Book {first_publish_year: 1050})")
            .unwrap();
        connection
            .query("UNWIND range(1907, 2026) AS y CREATE (:Book {first_publish_year: y})")
            .unwrap();
        db.checkpoint().unwrap();
    }
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_explore_on(&shell, &path, "Book", cx);
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    settle(&shell, cx, "inferred publication years", |s, cx| {
        s.time_lens(id)
            .is_some_and(|lens| !lens.is_busy(cx) && lens.state.inferred().is_some())
    });
    for width in [1172., 968., 1600.] {
        cx.simulate_resize(size(px(width), px(762.)));
        cx.run_until_parked();
        let pane = bounds(cx, "explore-time".into());
        let right = bounds(cx, "explore-time-right".into()).left();
        let first = bounds(cx, "time-tick-year-1050".into());
        let last = bounds(cx, "time-tick-year-2026".into());
        assert!(first.left() >= pane.left() + px(12.));
        assert!(
            last.right() <= right - px(12.),
            "{width}: {last:?} at {right:?}"
        );
        assert!(last.size.width >= px(24.));
        for index in 0..121 {
            let bar = bounds(cx, bar_selector("year", index));
            assert!(bar.size.width >= px(1.));
            assert!(bar.left() >= pane.left() && bar.right() <= right);
        }
    }
}
