use relatitor_core::explore::filter::PlaceWeight;

use super::*;

/// #417. Compare the whole compiled statement, then click Open in Query
/// and check what the Query tab actually ran.
pub(super) fn check_places_query(
    shell: &Entity<Shell>,
    id: DatabaseId,
    count: usize,
    cx: &mut VisualTestContext,
) {
    use relatitor_core::shell::ResultSlot;

    settle(shell, cx, "the current places", |s, _| s.map_settled(id));
    let Some(Presentation::Ready(read)) = shell.read_with(cx, |s, _| s.map_presentation(id)) else {
        panic!("no places");
    };
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("the places statement compiles");
    assert_eq!(shown, read.points.statement);
    cx.run_until_parked();
    assert!(drawn("explore-cypher-statement", cx));
    assert!(drawn("explore-cypher-params", cx));
    // #556: both actions are immediately available, even with all
    // eight parameters of a box. Only the statement and parameters move.
    cx.simulate_resize(size(px(1172.), px(762.)));
    cx.run_until_parked();
    let panel = cx.debug_bounds("explore-cypher-popover").unwrap();
    let details = cx.debug_bounds("explore-cypher-details").unwrap();
    let copy = cx.debug_bounds("explore-cypher-copy").unwrap();
    let open = cx.debug_bounds("explore-cypher-open-in-query").unwrap();
    for button in [copy, open] {
        assert!(button.top() >= details.bottom());
        assert!(button.bottom() < panel.bottom());
        assert!(button.bottom() < px(762.));
    }
    let params = cx.debug_bounds("explore-cypher-params").unwrap();
    cx.simulate_event(gpui::ScrollEvent {
        position: panel.center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), -panel.size.height)),
        ..Default::default()
    });
    cx.run_until_parked();
    assert_eq!(cx.debug_bounds("explore-cypher-open-in-query"), Some(open));
    assert_eq!(cx.debug_bounds("explore-cypher-copy"), Some(copy));
    if shown.params.len() >= 8 {
        let scrolled = cx.debug_bounds("explore-cypher-params").unwrap();
        assert!(scrolled.top() < params.top());
        assert!(scrolled.bottom() <= details.bottom());
    }
    cx.simulate_click(open.center(), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Query
    );
    settle(shell, cx, "the Query run", |s, cx| {
        !s.query.get(id).unwrap().is_busy(cx)
    });
    shell.read_with(cx, |s, _| match s.workspace().get(id).unwrap().result() {
        ResultSlot::Ready(result) => {
            assert_eq!(result.request.statement, shown.statement);
            assert_eq!(result.request.params, shown.params);
            assert_eq!(result.output.rows().expect("rows").rows.len(), count);
        }
        other => panic!("the run did not complete: {other:?}"),
    });
}

/// Show all eleven WGS-84 cities, then only Lisbon, for each size choice.
fn check_city_queries(theme: ThemeChoice, weight: PlaceWeight, cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    let (shell, cx) = open_shell(theme, cx);
    let id = open_map(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_map_weight(id, weight, cx));
    check_places_query(&shell, id, 11, cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Explore, cx);
        s.set_explore_text(id, "name", "lisbon", cx).unwrap();
    });
    check_places_query(&shell, id, 1, cx);
}

#[gpui::test]
fn show_cypher_runs_the_places_by_degree(cx: &mut TestAppContext) {
    check_city_queries(ThemeChoice::Dark, PlaceWeight::Degree, cx);
}

#[gpui::test]
fn show_cypher_runs_the_places_by_property(cx: &mut TestAppContext) {
    check_city_queries(ThemeChoice::Light, PlaceWeight::Property("id".into()), cx);
}

#[gpui::test]
fn a_refresh_retains_dots_by_source_even_without_a_camera_fit(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        let lens = s.map_lens_mut(id).unwrap();
        lens.fitted = None;
        lens.hovered = Some(0);
        let generation = lens.generation;
        let original = lens.load.retained().unwrap().clone();

        let mut reread = (*original).clone();
        reread.took += std::time::Duration::from_millis(1);
        let updated = Presentation::Ready(std::rc::Rc::new(reread));
        assert_ne!(updated, lens.load.presentation());
        assert!(updated.same_dots(&lens.load.presentation()));

        // Keep the same result through two filter changes in one turn,
        // including the time the first refresh takes to stop.
        for (text, waiting_for_stop) in [("lisbon", false), ("tokyo", true)] {
            s.set_explore_text(id, "name", text, cx).unwrap();
            super::super::prepare(s, id, cx);
            let lens = s.map_lens_mut(id).unwrap();
            assert_eq!(
                matches!(lens.load, super::super::load::PlacesLoad::Starting { .. }),
                waiting_for_stop
            );
            let current = lens.load.retained().unwrap();
            assert!(std::rc::Rc::ptr_eq(current, &original));
            assert!(lens.is_loading());
            assert_eq!(lens.generation, generation);
            assert_eq!(lens.hovered, Some(0));
        }
        s.set_map_weight(id, PlaceWeight::Property("id".into()), cx);
        super::super::prepare(s, id, cx);
        let lens = s.map_lens_mut(id).unwrap();
        assert!(lens.load.retained().is_none());
        assert_eq!(lens.generation, generation + 1);
        assert_eq!(lens.hovered, None);
    });
}

fn check_invalid_filter(theme: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(theme, cx);
    let id = open_map(&shell, &path, cx);
    // Reconcile twice in one turn so the first completion cannot be
    // delivered between the two requests, even on a very fast machine.
    shell.update(cx, |s, cx| {
        s.set_explore_text(id, "name", "lisbon", cx).unwrap();
        super::super::prepare(s, id, cx);
        assert!(matches!(
            s.explore.get(id).unwrap().map.load.presentation(),
            Presentation::Loading { previous: Some(_) }
        ));
        s.set_explore_text(id, "", "lisbon", cx).unwrap();
        super::super::prepare(s, id, cx);
        let lens = &s.explore.get(id).unwrap().map;
        assert!(matches!(lens.load.presentation(), Presentation::Failed(_)));
        assert!(matches!(
            lens.runner.read(cx).state(),
            crate::query_runner::RunState::Stopping { .. }
        ));
    });
    settle(&shell, cx, "the old read to stop", |s, cx| {
        s.map_settled(id) && !s.explore.get(id).unwrap().map.runner.read(cx).is_busy()
    });
    assert!(drawn("explore-map-failed", cx));
    assert!(drawn("explore-map-side-failed", cx));
    assert!(matches!(
        shell.read_with(cx, |s, _| s.map_presentation(id)),
        Some(Presentation::Failed(_))
    ));
    assert!(places(&shell, id, cx).is_empty());
    shell.update(cx, |s, cx| {
        s.set_explore_text(id, "name", "lisbon", cx).unwrap();
        super::super::prepare(s, id, cx);
        assert!(matches!(
            s.explore.get(id).unwrap().map.load.presentation(),
            Presentation::Loading { previous: None }
        ));
    });
    // Draw this frame before polling the replacement query, even when
    // the session has already finished it.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(drawn("explore-map-loading", cx));
    assert!(drawn("explore-map-side-loading", cx));
    assert!(!drawn("explore-map-side-failed", cx));
    settle(&shell, cx, "the corrected filter", |s, _| {
        s.map_settled(id) && s.map_places(id).iter().filter(|p| p.in_filter).count() == 1
    });
    assert_eq!(in_filter_names(&shell, id, cx), ["Lisbon"]);
    assert!(drawn("explore-map-statement", cx));
    assert!(!drawn("explore-map-failed", cx));
    assert!(!drawn("explore-map-side-failed", cx));
}

#[gpui::test]
fn an_invalid_filter_supersedes_a_running_places_read(cx: &mut TestAppContext) {
    check_invalid_filter(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn an_invalid_filter_and_retry_in_light(cx: &mut TestAppContext) {
    check_invalid_filter(ThemeChoice::Light, cx);
}

#[gpui::test]
fn a_lens_change_cannot_reclassify_an_already_shown_query(cx: &mut TestAppContext) {
    use crate::shell::tabs::explore::{lens_choice, shown_query};
    use relatitor_core::shell::ResultSlot;

    let Some((_dir, path)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_map(&shell, &path, cx);
    let shown = shell.read_with(cx, |s, _| {
        shown_query(s.explore_frame(id).unwrap(), lens_choice(s, id))
            .unwrap()
            .unwrap()
    });
    shell.update(cx, |s, cx| {
        assert!(s.select_lens(id, Lens::Graph, cx));
        shown.open(s, id, cx);
    });
    settle(&shell, cx, "the captured Map query", |s, cx| {
        !s.query.get(id).unwrap().is_busy(cx)
    });
    shell.read_with(cx, |s, _| {
        let ResultSlot::Ready(result) = s.workspace().get(id).unwrap().result() else {
            panic!("the Map query should have run");
        };
        assert_eq!(result.request.statement, shown.compiled.statement);
        assert_eq!(result.request.params, shown.compiled.params);
    });
}

#[gpui::test]
fn top_places_keep_duplicate_names_separate_and_ignore_a_missing_place(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("MATCH (p:City) WHERE p.id IN [0, 1] SET p.name = 'Same place'")
            .unwrap();
        db.checkpoint().unwrap();
    }
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, &mut app);
        let id = open_map(&shell, &path, cx);
        shell.update(cx, |s, cx| {
            s.set_explore_text(id, "name", "Same place", cx).unwrap()
        });
        settle(&shell, cx, "the matching places", |s, _| s.map_settled(id));
        let matching = places(&shell, id, cx)
            .into_iter()
            .filter(|p| p.in_filter)
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), 2);
        assert!(matching.iter().all(|p| p.caption == "Same place"));
        for place in &matching {
            let selector = format!("explore-map-top-{}", place.id);
            let target = cx
                .debug_bounds(Box::leak(selector.into_boxed_str()))
                .unwrap();
            cx.simulate_click(target.center(), Modifiers::none());
            cx.run_until_parked();
            assert_eq!(
                selection(&shell, id, cx),
                Some(Selected::Node(place.id.as_str().into()))
            );
        }
        let before = selection(&shell, id, cx);
        shell.update(cx, |s, cx| s.select_map_place(id, "missing".into(), cx));
        assert_eq!(selection(&shell, id, cx), before);
    }
}

#[gpui::test]
fn graph_and_table_match_counts_wait_for_the_current_read(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("lens") else {
        return;
    };
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, &mut app);
        let id = open_map(&shell, &path, cx);
        for lens in [Lens::Graph, Lens::Table] {
            shell.update(cx, |s, cx| {
                assert!(s.select_lens(id, lens, cx));
                s.set_explore_text(id, "name", "o", cx).unwrap();
            });
            settle(&shell, cx, "the initial count", |s, cx| {
                s.explore_match_count(id, cx).is_some()
            });
            shell.update(cx, |s, cx| {
                use super::super::super::{graph, table};
                let snapshot = s
                    .workspace()
                    .get(id)
                    .unwrap()
                    .session()
                    .unwrap()
                    .snapshot_time();
                let count_at = |s: &Shell, at, cx: &gpui::App| {
                    let tab = s.explore.get(id).unwrap();
                    match lens {
                        Lens::Graph => tab.graph.match_count(at, cx),
                        Lens::Table => tab.table.match_count(at, cx),
                        _ => unreachable!(),
                    }
                };
                assert!(count_at(s, snapshot, cx).is_some());
                assert_eq!(count_at(s, snapshot - Duration::from_secs(1), cx), None);
                s.set_explore_text(id, "name", "Lisbon", cx).unwrap();
                assert_eq!(s.explore_match_count(id, cx), None);
                match lens {
                    Lens::Graph => graph::prepare(s, id, cx),
                    Lens::Table => table::prepare(s, id, cx),
                    _ => unreachable!(),
                }
                let tab = s.explore.get(id).unwrap();
                assert!(match lens {
                    Lens::Graph => tab.graph.is_busy(cx),
                    Lens::Table => tab.table.is_busy(cx),
                    _ => unreachable!(),
                });
                assert_eq!(count_at(s, snapshot, cx), None);
                assert_eq!(s.explore_match_count(id, cx), None);
            });
            settle(&shell, cx, "the new count", |s, cx| {
                s.explore_match_count(id, cx) == Some(1)
            });
        }
    }
}
