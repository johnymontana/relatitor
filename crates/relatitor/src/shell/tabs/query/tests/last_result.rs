//! Retained Query results and their source (#714).

use super::*;
use crate::shell::{
    keys,
    tests::{focused_label, press},
};
use relatitor_core::graph::bridge::Layout;
use relatitor_core::shell::Selected;

#[gpui::test]
fn last_result_survives_a_failed_run_in_graph_and_table(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.run_label_sample(id, "Person", cx));
        settle_runner(&shell, id, cx);
        let (person, stamp, table) = shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            let graph = db.graph(DatabaseTab::Query).unwrap();
            assert_eq!(graph.nodes().len(), 25);
            let node = graph
                .nodes()
                .iter()
                .find(|n| n.caption == "Person 04")
                .unwrap();
            let tab = s.query.get(id).unwrap();
            assert!(tab.result_stamp.ends_with("25 rows"));
            (
                Selected::Node(node.id.as_str().into()),
                tab.result_stamp.clone(),
                tab.views.table.table.clone().unwrap(),
            )
        });
        shell.update(cx, |s, cx| {
            s.set_graph_layout(id, Layout::Hierarchical, cx);
            s.select_result_element(id, Some(person.clone()), cx);
        });
        assert!(!drawn("last-result", cx));
        let malformed = "MATCH (p:Person RETURN p LIMIT 3";
        set_statement(&shell, id, malformed, cx);
        assert!(drawn("last-result-Editor changed", cx));
        focus_editor(&shell, id, cx);
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(matches!(settle_runner(&shell, id, cx), RunState::Failed(_)));
        assert!(drawn("query-copy-error", cx));
        assert!(drawn("graph-view", cx));
        let check_retained = |cx: &mut VisualTestContext| {
            let strip = bounds("last-result", cx).unwrap();
            let area = bounds("query-tab", cx).unwrap();
            let reason = bounds("last-result-Current run failed", cx).unwrap();
            assert_eq!(area.left(), strip.left());
            assert_eq!(area.right(), strip.right());
            assert!(strip.top() >= area.top() && strip.bottom() <= area.bottom());
            assert!(strip.contains(&reason.origin) && strip.contains(&reason.bottom_right()));
            shell.read_with(cx, |s, cx| {
                let db = s.workspace().get(id).unwrap();
                let failure = db.query_failure().expect("expected failure");
                assert_eq!(failure.request.statement, malformed);
                let ResultSlot::Ready(result) = db.result() else {
                    panic!("expected sample")
                };
                assert_eq!(
                    result.request.statement,
                    query::sample::label_sample("Person")
                );
                assert_eq!(result.output.rows().unwrap().rows.len(), 25);
                assert_eq!(db.selection(), Some(&person));
                assert_eq!(s.graph_layout(id), Layout::Hierarchical);
                let tab = s.query.get(id).unwrap();
                assert_eq!(tab.views.table.table.as_ref(), Some(&table));
                assert_eq!(tab.result_stamp, stamp);
                assert!(tab.editor.read(cx).syntax_error().is_some());
            });
        };
        check_retained(cx);
        press("escape tab tab enter", cx);
        assert!(drawn("result-table", cx));
        check_retained(cx);
        press("tab tab tab tab enter", cx);
        assert!(drawn("last-result-statement", cx));
        press("enter", cx);
        assert!(!drawn("last-result-statement", cx));

        focus_editor(&shell, id, cx);
        press(keys("cmd-a", "ctrl-a"), cx);
        cx.simulate_input("MATCH (p:Person) RETURN p LIMIT 3");
        cx.run_until_parked();
        assert!(drawn("last-result-Editor changed since last attempt", cx));
        shell.read_with(cx, |s, cx| {
            assert!(
                s.query
                    .get(id)
                    .unwrap()
                    .editor
                    .read(cx)
                    .syntax_error()
                    .is_none()
            );
            assert_eq!(s.workspace().get(id).unwrap().selection(), Some(&person));
        });
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(matches!(
            settle_runner(&shell, id, cx),
            RunState::Finished { .. }
        ));
        assert!(!drawn("last-result", cx));
        assert!(!drawn("query-copy-error", cx));
        shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            assert_eq!(db.graph(DatabaseTab::Query).unwrap().nodes().len(), 3);
            assert_eq!(db.selection(), None);
            assert!(s.query.get(id).unwrap().result_stamp.ends_with("3 rows"));
        });
    }
}

#[gpui::test]
fn last_result_tracks_parameter_edits_and_keeps_pins_independent(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            "RETURN $n".into(),
            Params::from([("n".into(), Value::Integer(3))]),
            cx,
        );
    });
    run(&shell, id, RunKind::Run, cx);
    settle_runner(&shell, id, cx);
    assert!(!drawn("last-result", cx));
    let field = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().params.rows()[0].value.clone()
    });
    cx.update(|window, cx| window.focus(&field.focus_handle(cx), cx));
    press(keys("cmd-a", "ctrl-a"), cx);
    cx.simulate_input("4");
    cx.run_until_parked();
    assert!(drawn("last-result-Parameters changed", cx));
    field.update(cx, |input, cx| input.set_text("3", cx));
    cx.run_until_parked();
    assert!(!drawn("last-result", cx));
    shell.update(cx, |s, cx| {
        s.set_query_param_kind(id, 0, query::ParamKind::String, cx)
    });
    cx.run_until_parked();
    assert!(drawn("last-result-Parameters changed", cx));
    set_statement(&shell, id, "MATCH (p RETURN p LIMIT 3", cx);
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(settle_runner(&shell, id, cx), RunState::Failed(_)));
    shell.update(cx, |s, cx| {
        s.open_in_query(id, "RETURN 1".into(), Params::new(), cx);
    });
    cx.run_until_parked();
    assert!(drawn("last-result-Editor changed", cx));
    assert!(!drawn("query-copy-error", cx));
    shell.update(cx, |s, cx| s.pin_result(id, cx));
    cx.run_until_parked();
    assert!(drawn("pin-view", cx));
    assert!(!drawn("last-result", cx));
    shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).unwrap();
        let pin = tab.history.shown().unwrap();
        assert_eq!(tab.empty, EmptyReason::Pinned);
        assert_eq!(pin.request.statement, "RETURN $n");
        assert_eq!(pin.result(cx).rows, [[Value::Integer(3)]]);
    });
}

#[gpui::test]
fn last_result_pin_after_a_failed_rerun_keeps_the_success_and_diagnostic(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.simulate_accessibility_activation();
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.run_label_sample(id, "Person", cx));
        settle_runner(&shell, id, cx);
        let (success, table, summary) = shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            let ResultSlot::Ready(result) = db.result() else {
                panic!("expected sample")
            };
            let tab = s.query.get(id).unwrap();
            assert_eq!(db.graph(DatabaseTab::Query).unwrap().nodes().len(), 25);
            (
                result.clone(),
                tab.views.table.table.clone().unwrap(),
                tab.summary,
            )
        });
        let invalid = "MATCH (p:Person RETURN p LIMIT 3";
        set_statement(&shell, id, invalid, cx);
        focus_editor(&shell, id, cx);
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(matches!(settle_runner(&shell, id, cx), RunState::Failed(_)));
        press("escape tab tab tab tab tab", cx);
        assert_eq!(focused_label(cx), "Pin");
        press("enter", cx);
        assert!(drawn("pin-view", cx));
        assert!(drawn("result-table", cx));
        assert!(drawn("explain-failure", cx));
        assert!(!drawn("last-result", cx));
        shell.read_with(cx, |s, cx| {
            let db = s.workspace().get(id).unwrap();
            assert_eq!(db.query_failure().unwrap().request.statement, invalid);
            assert_eq!(db.result(), &ResultSlot::Empty);
            assert!(db.graph(DatabaseTab::Query).unwrap().nodes().is_empty());
            let tab = s.query.get(id).unwrap();
            assert!(tab.views.table.table.is_none());
            assert!(tab.summary.is_none());
            let pin = tab.history.shown().unwrap();
            assert_eq!(pin.table, table);
            assert_eq!(pin.request.statement, query::sample::label_sample("Person"));
            assert_eq!(pin.request, success.request);
            assert_eq!(pin.result(cx).as_ref(), success.output.rows().unwrap());
            assert_eq!(pin.result(cx).rows.len(), 25);
            assert_eq!(pin.snapshot_at, success.snapshot_at);
            assert_eq!(pin.took, success.took);
            assert_eq!(pin.summary, summary.unwrap());
        });
    }
}

#[gpui::test]
fn last_result_uses_the_submitted_snapshot_during_a_session_change(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(&mut app);
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        let id = open_query(&shell, &path, cx);
        set_statement(&shell, id, "RETURN 42", cx);
        let session = shell.update(cx, |s, cx| {
            s.run_query(id, RunKind::Run, cx);
            s.route.workspace_mut().begin_session_change(id).unwrap()
        });
        let snapshot = session.snapshot_time();
        settle_runner(&shell, id, cx);
        let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
            panic!("rows")
        };
        assert_eq!(result.snapshot_at, snapshot);
        shell.update(cx, |s, cx| {
            assert!(
                s.route
                    .workspace_mut()
                    .finish_open(id, Ok(session))
                    .is_none()
            );
            s.set_query_timeout(id, Duration::from_secs(17), cx);
        });
        cx.run_until_parked();
        assert!(drawn("last-result-Guardrails changed", cx));
        shell.update(cx, |s, cx| s.set_query_safe_mode(id, false, cx));
        settle(cx, |cx| !reopen_busy(&shell, id, cx));
        assert!(drawn("query-earlier-snapshot", cx));
        shell.update(cx, |s, cx| s.pin_result(id, cx));
        cx.run_until_parked();
        assert!(drawn("pin-historical", cx));
        shell.read_with(cx, |s, _| {
            let pin = s.query.get(id).unwrap().history.shown().unwrap();
            assert_eq!(pin.snapshot_at, snapshot);
            assert_eq!(pin.summary.rows, 1);
        });
    }
}
