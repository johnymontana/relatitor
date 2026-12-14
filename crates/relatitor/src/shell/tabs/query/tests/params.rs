//! The Params panel, from statement binding to rendered controls.

use super::*;
use gpui::Modifiers;

#[gpui::test]
fn a_missing_parameter_is_reported_and_nothing_runs(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "RETURN $x AS x", cx);
    run(&shell, id, RunKind::Run, cx);
    assert_eq!(runner_state(&shell, id, cx), RunState::Idle);
    let text = notice_text(&shell, id, cx);
    assert!(text.contains("$x"), "{text}");
    assert_eq!(slot(&shell, id, cx), ResultSlot::Empty);
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().params.is_open()));
    redraw(&shell, cx);
    assert!(drawn("query-notice", cx));
    assert!(drawn("query-params-panel", cx));

    // Explain checks too.
    run(&shell, id, RunKind::Explain, cx);
    assert_eq!(runner_state(&shell, id, cx), RunState::Idle);

    // With a value in the row the editor made, it runs.
    shell.update(cx, |s, cx| {
        let tab = s.query.get_mut(id).unwrap();
        assert_eq!(tab.params.rows().len(), 1);
        tab.params.set_kind(0, query::ParamKind::Integer, cx);
        tab.params.set_rows(
            &[query::ParamRow {
                name: "x".into(),
                kind: query::ParamKind::Integer,
                text: "7".into(),
            }],
            cx,
        );
    });
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a result");
    };
    assert_eq!(result.output.rows().unwrap().rows, [[Value::Integer(7)]]);
    assert_eq!(result.request.params["x"], Value::Integer(7));
    assert_eq!(notice(&shell, id, cx), None);
}

#[gpui::test]
fn params_show_a_skipped_time_only_while_it_needs_moving(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "RETURN $p", cx);
    let skipped = "2024-03-31T02:30[Europe/Berlin]";
    let field = shell.update(cx, |s, cx| {
        let params = &mut s.query.get_mut(id).unwrap().params;
        params.set_open(true);
        params.set_kind(0, query::ParamKind::Datetime, cx);
        params.rows()[0].value.clone()
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        redraw(&shell, cx);
        field.update(cx, |input, cx| input.set_text(skipped, cx));
        cx.run_until_parked();
        let panel = cx.debug_bounds("query-params-panel").unwrap();
        let notice = cx
            .debug_bounds("param-moved-0")
            .expect("time change notice");
        assert!(notice.size.height > px(0.));
        assert!(panel.contains(&notice.origin) && panel.contains(&notice.bottom_right()));
        assert_eq!(
            field.read_with(cx, |input, _| input.text().to_owned()),
            skipped
        );

        field.update(cx, |input, cx| {
            input.set_text("2024-10-27T02:30[Europe/Berlin]", cx)
        });
        cx.run_until_parked();
        assert!(!drawn("param-moved-0", cx));
    }
}

#[gpui::test]
fn the_params_rows_follow_the_statement(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    let names = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, cx| {
            s.query
                .get(id)
                .unwrap()
                .params
                .to_rows(cx)
                .into_iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        })
    };
    set_statement(&shell, id, "RETURN $a, $b", cx);
    assert_eq!(names(&shell, cx), ["a", "b"]);
    set_statement(&shell, id, "RETURN $b // $c is a comment", cx);
    assert_eq!(names(&shell, cx), ["b"]);
}

/// The ten choices wrap at the narrowest width and stay on one line when
/// there is room. Every choice is reachable without scrolling (#452).
#[gpui::test]
fn the_kinds_stay_inside_the_params_panel_at_every_width(cx: &mut TestAppContext) {
    use relatitor_core::shell::{MIN_CENTRE_WIDTH, MIN_WINDOW};

    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    set_statement(&shell, id, "RETURN $t AS t", cx);
    shell.update(cx, |s, _| {
        s.query.get_mut(id).unwrap().params.set_open(true)
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        for (width, height) in [MIN_WINDOW, (1600., 800.)] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.run_until_parked();
            redraw(&shell, cx);
            let panel = bounds("query-params-panel", cx).expect("the Params panel");
            let narrow = width == MIN_WINDOW.0;
            if narrow {
                assert_eq!(panel.size.width, px(MIN_CENTRE_WIDTH));
            }
            let first = bounds("param-kind-0-0", cx).expect("String");
            let mut wraps = false;
            for (index, kind) in query::ParamKind::ALL.into_iter().enumerate() {
                let segment = bounds(&format!("param-kind-0-{index}"), cx)
                    .unwrap_or_else(|| panic!("missing {kind:?} segment"));
                assert!(
                    panel.contains(&segment.origin) && panel.contains(&segment.bottom_right()),
                    "{kind:?} at {segment:?} outside {panel:?}"
                );
                wraps |= segment.top() > first.top();
                cx.simulate_click(segment.center(), Modifiers::none());
                cx.run_until_parked();
                assert_eq!(
                    shell.read_with(cx, |s, _| s.query.get(id).unwrap().params.rows()[0].kind),
                    kind
                );
            }
            assert_eq!(wraps, narrow, "at window width {width}");
        }
    }
}
