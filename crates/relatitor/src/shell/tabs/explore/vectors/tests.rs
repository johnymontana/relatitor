//! Headless, with the real indexed fixture and actual canvas events.
use super::super::tests::{click, copy_of, drawn, open_explore, open_shell, settle};
use super::*;
use gpui::{Modifiers, MouseButton, TestAppContext, point, px};
use relatitor_core::settings::ThemeChoice;

#[gpui::test]
fn vectors_dark(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Dark, cx);
}
#[gpui::test]
fn vectors_light(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Light, cx);
}

fn exercise(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path, _settings)) = copy_of("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(choice, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Item", cx);
        assert!(s.select_lens(id, Lens::Vectors, cx));
    });
    settle(&shell, cx, "projection read", |s, _| {
        s.vector_view(id).is_some_and(|v| v.settled())
    });
    let compiled = shell.update(cx, |s, cx| {
        let query = s.open_show_cypher(id, cx).unwrap().unwrap();
        s.close_explore_popover(id, cx);
        query
    });
    let at = shell.read_with(cx, |s, _| {
        let v = s.vector_view(id).unwrap();
        assert!(v.error.is_none(), "{:?}", v.error);
        let plot = v.plot.as_ref().unwrap();
        assert_eq!(plot.dots.len(), 19);
        assert_eq!(
            compiled,
            scatter::metadata(&Filter::label("Item"), &plot.projection, Some("group")).unwrap()
        );
        assert_eq!(plot.projection.property.name, "embedding");
        assert_eq!(v.colour.as_deref(), Some("group"));
        v.surface.at(plot, 0)
    });
    for selector in [
        "vectors-legend",
        "vectors-note",
        "vectors-plot",
        "vectors-inspector",
    ] {
        assert!(drawn(selector, cx), "{selector}");
    }
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    settle(&shell, cx, "neighbours", |s, cx| {
        s.vector_view(id).is_some_and(|v| v.settled())
            && s.inspector.get(id).is_some_and(|state| !state.is_busy(cx))
    });
    let (pending, hits) = shell.read_with(cx, |s, _| {
        let view = s.vector_view(id).unwrap();
        assert_eq!(view.selection.len(), 1);
        assert!(
            view.neighbours.error.is_none(),
            "{:?}",
            view.neighbours.error
        );
        let pending = similar::find_similar(
            s.workspace().get(id).unwrap().session().unwrap(),
            view.neighbours.request.as_ref().unwrap(),
            RunOptions::background(),
        );
        (pending, view.neighbours.hits.clone())
    });
    assert_eq!(pending.wait().unwrap(), hits);
    assert_eq!(hits.len(), 10);
    assert!(drawn("vectors-hit-0", cx));
    assert!(drawn("vectors-statement", cx));
    click("vectors-select-neighbours", cx);
    shell.read_with(cx, |s, _| {
        let v = s.vector_view(id).unwrap();
        assert_eq!(v.selection.len(), hits.len());
        assert!(v.neighbours.hits.is_empty());
    });
    click("vectors-colour", cx);
    let index = shell.read_with(cx, |s, _| {
        scatter::colours(super::super::state::profile(s, id).unwrap(), "Item")
            .iter()
            .position(|name| name == "id")
            .unwrap()
            + 1
    });
    let at = cx
        .debug_bounds(
            [
                "vectors-colour-0",
                "vectors-colour-1",
                "vectors-colour-2",
                "vectors-colour-3",
                "vectors-colour-4",
                "vectors-colour-5",
            ][index],
        )
        .unwrap()
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    settle(&shell, cx, "colour read", |s, _| {
        s.vector_view(id).is_some_and(|v| v.settled())
    });
    shell.read_with(cx, |s, _| {
        let v = s.vector_view(id).unwrap();
        let plot = v.plot.as_ref().unwrap();
        assert_eq!(v.selection.len(), hits.len());
        assert_eq!(v.colour.as_deref(), Some("id"));
        assert_eq!(plot.legend.len(), 6);
        assert_eq!(plot.legend[5].value, "Other");
        assert_eq!(plot.legend[5].count, 14);
    });
    assert!(drawn("vectors-group-8", cx));
    shell.update(cx, |s, cx| {
        let db = s.route.workspace_mut().get_mut(id).unwrap();
        db.select_many(SelectedElements::none());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.is_empty()));
    click("vectors-tool", cx);
    let b = cx.debug_bounds("vectors-plot").unwrap();
    let start = b.origin + point(px(2.), px(2.));
    let end = b.bottom_right() - point(px(2.), px(2.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(end.x, start.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(start.x, end.y), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.len()),
        19
    );
    let graph = choice == ThemeChoice::Dark;
    click(
        if graph {
            "vectors-graph"
        } else {
            "vectors-table"
        },
        cx,
    );
    settle(&shell, cx, "selected results", |s, cx| {
        s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().active().unwrap().tab(), DatabaseTab::Query);
        let tab = s.query.get(id).unwrap();
        assert!(
            tab.summary.is_some(),
            "{:?}",
            tab.notice.as_ref().map(|n| (&n.text, &n.detail))
        );
        let summary = tab.summary.as_ref().unwrap();
        assert_eq!(summary.rows, 19);
        assert_eq!(summary.nodes, if graph { 19 } else { 0 });
    });
}
