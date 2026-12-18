//! #694. The Time panel follows a heatmap choice once, including a repeated choice.
use super::*;
use relatitor_core::explore::calendar::range_count;
use relatitor_core::result::Value;

#[gpui::test]
fn inclusive_dates_day_and_keyboard(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_explore(&shell, &path, cx);
        shell.update(cx, |s, cx| {
            s.set_explore_label(id, "Record", cx);
            assert!(s.select_lens(id, Lens::Time, cx));
            s.set_time_property_named(id, "Record.on", cx).unwrap();
        });
        let panel = shell.read_with(cx, |s, _| s.explore_dates(id).unwrap().panel.clone());
        settle(&shell, cx, "the year of Record.on", |_, cx| {
            panel.read(cx).counts().is_some_and(|c| c.year == 2023)
        });
        panel.update(cx, |p, cx| p.move_to(day(2023, 10, 1), cx));
        let focus = shell.read_with(cx, |s, _| s.explore.get(id).unwrap().focus.clone());
        cx.update(|w, cx| w.focus(&focus, cx));
        cx.run_until_parked();
        assert_eq!(panel.read_with(cx, |p, _| p.state().shown), (2023, 10));

        click("time-cell-2023-03-11", cx);
        settle(&shell, cx, "the summary", |s, cx| {
            !s.explore_dates(id).unwrap().is_busy(cx)
        });
        let saturday = day(2023, 3, 11);
        let chosen = (saturday, day(2023, 3, 12));
        panel.read_with(cx, |p, _| {
            assert_eq!(p.state().shown, (2023, 3));
            assert_eq!(p.state().cursor, saturday);
            assert_eq!(p.state().range(), Some(chosen));
            assert_eq!(p.state().first, super::super::time::system_first_weekday());
            assert_eq!(range_count(p.counts().unwrap(), chosen), 1);
        });
        assert!(cx.update(|w, _| focus.is_focused(w)));
        assert!(drawn("explore-time-picker-chosen-2023-03-11", cx));
        assert!(drawn("explore-time-picker-summary-top", cx));
        assert_eq!(
            dates_chip(&shell, id, cx).as_deref(),
            Some("on · Sat 11 Mar 2023")
        );
        assert_eq!(
            shell
                .read_with(cx, |s, _| s.explore_dates_words(id))
                .as_deref(),
            Some("Sat 11 Mar 2023")
        );

        focus_picker(&panel, cx);
        assert!(drawn("explore-time-picker-cursor-2023-03-11", cx));
        for (keys, month) in [("pagedown", 4), ("pageup pageup", 2)] {
            cx.simulate_keystrokes(keys);
            shell.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            assert_eq!(panel.read_with(cx, |p, _| p.state().shown), (2023, month));
        }
        // The same day again supersedes even an unfinished keyboard range.
        cx.simulate_keystrokes("shift-right");
        click("time-cell-2023-03-11", cx);
        focus_picker(&panel, cx);
        cx.simulate_keystrokes("right left enter");
        assert_eq!(
            shared_dates(&shell, id, cx),
            Some((Value::Date(chosen.0), Value::Date(chosen.1)))
        );
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
        settle_lens(&shell, id, cx, "the filtered table");
        assert_eq!(table_page_at(&shell, id, cx).unwrap().total, Some(1));
        let table = shell.read_with(cx, |s, cx| {
            s.explore
                .get(id)
                .unwrap()
                .table
                .table()
                .unwrap()
                .read(cx)
                .all_text()
        });
        assert!(table.contains("Record 22"), "{table}");

        // #718. Extend from the first day in the filter popover.
        click("explore-dates", cx);
        assert!(drawn("Exclusive end ($to) · 2023-03-12", cx));
        cx.simulate_keystrokes("shift-right enter");
        cx.run_until_parked();
        assert_eq!(
            dates_chip(&shell, id, cx).as_deref(),
            Some("on · 11 – 12 Mar 2023")
        );
        assert!(drawn("Exclusive end ($to) · 2023-03-13", cx));
    }
}

#[gpui::test]
fn cross_year_drag_and_clear(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Record", cx);
        assert!(s.select_lens(id, Lens::Time, cx));
    });
    let panel = shell.read_with(cx, |s, _| s.explore_dates(id).unwrap().panel.clone());
    settle(&shell, cx, "the year of Record.on", |_, cx| {
        panel.read(cx).counts().is_some_and(|c| c.year == 2023)
    });
    let (dec, jan) = (day(2022, 12, 30), day(2023, 1, 3));
    // The heatmap paints one year at a time. Feed both endpoints to the
    // drag handlers, including the endpoint outside the year now shown.
    for (from, to) in [(jan, dec), (dec, jan)] {
        shell.update(cx, |s, cx| {
            s.time_begin_drag(id, from, cx);
            s.time_extend_drag(id, to, cx);
            s.time_finish_drag(id, cx);
        });
        cx.run_until_parked();
        assert_eq!(panel.read_with(cx, |p, _| p.state().cursor), to);
        settle(&shell, cx, "the active year's counts", |_, cx| {
            panel
                .read(cx)
                .counts()
                .is_some_and(|c| i64::from(c.year) == to.year)
        });
        assert_eq!(
            shell
                .read_with(cx, |s, _| s.explore_dates_words(id))
                .as_deref(),
            Some("30 Dec 2022 – 3 Jan 2023")
        );
        assert_eq!(
            shared_dates(&shell, id, cx),
            Some((Value::Date(dec), Value::Date(day(2023, 1, 4))))
        );
    }
    click("explore-chip-dates-remove", cx);
    assert_eq!(shared_dates(&shell, id, cx), None);
    assert_eq!(panel.read_with(cx, |p, _| p.state().range()), None);
    assert!(drawn("explore-time-picker-summary-empty", cx));
}
