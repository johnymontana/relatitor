use super::*;
use crate::shell::tests::{focused_label, press};

fn select_both_decision_routes(demo: &mut Example<'_>) -> Arc<RecordedClient> {
    demo.click("fleet-check-1");
    demo.click("fleet-check-2");
    demo.click("fleet-search");
    let recorded = demo.record();
    demo.click("fleet-search-text");
    demo.ui.simulate_input("2.4");
    press("enter", demo.ui);
    demo.wait();
    demo.click("fleet-select-0-0-path-0-1");
    demo.scroll(1);
    demo.click("fleet-select-0-1");
    recorded
}

#[gpui::test]
fn evidence_routes_compare_one_decision_and_cite_the_selected_origin(cx: &mut TestAppContext) {
    let mapped = "Mapped source · Statement #0 · S-1 —EXTRACTED_FROM→ Message #1 · M-8 —CITES→ Decision #2 · D-17";
    let direct = "Direct hit · Decision #2 · D-17";
    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        let recorded = select_both_decision_routes(&mut demo);
        demo.click("fleet-search-compare");
        let comparison = tree(demo.ui);
        assert!(comparison.contains("1 record · 2 occurrences"));
        assert!(comparison.contains("same node in this snapshot"));
        assert!(!comparison.contains("Shared reference"));
        assert!(comparison.contains(mapped) && comparison.contains(direct));
        assert!(demo.ui.debug_bounds("fleet-comparison-1").is_none());
        for selector in ["fleet-origin-0", "fleet-origin-1"] {
            let bounds = demo.ui.debug_bounds(selector).unwrap();
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
        }

        demo.click("fleet-origin-details-0");
        assert!(demo.ui.debug_bounds("fleet-origin-passage-0").is_some());
        assert!(demo.ui.debug_bounds("fleet-origin-passage-1").is_none());
        press("tab tab tab tab tab space", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-origin-passage-0").is_some());
        assert!(demo.ui.debug_bounds("fleet-origin-passage-1").is_some());
        press("tab tab enter", demo.ui);
        assert_eq!(
            demo.read(Investigation::citation_route).as_deref(),
            Some(direct)
        );
        // A citation disables both same-store task buttons.
        press("shift-tab shift-tab shift-tab shift-tab enter", demo.ui);
        assert_eq!(
            demo.read(Investigation::citation_route).as_deref(),
            Some(mapped)
        );
        press("shift-tab shift-tab space", demo.ui);
        press("tab tab tab tab space", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-origin-passage-0").is_none());
        assert!(demo.ui.debug_bounds("fleet-origin-passage-1").is_none());

        demo.click("fleet-results-back");
        demo.click("fleet-jump-1");
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-compare");
        let comparison = tree(demo.ui);
        assert!(comparison.contains("2 records · 3 occurrences"));
        assert!(!comparison.contains("Shared reference"));
        let task = demo.ui.debug_bounds("fleet-task-2").unwrap();
        assert!(task.bottom() <= px(800.), "{task:?}");
        demo.click("fleet-task-2");
        demo.read(|tab| assert!(tab.task_record().is_some(), "{task:?}"));
        demo.click("fleet-clarify");
        demo.wait();
        demo.read(|tab| {
            assert!(
                matches!(tab.page, Page::Clarification(_)),
                "{:?}",
                tab.notice
            )
        });
        assert!(tree(demo.ui).contains(&format!("Citation route · {mapped} · Local only")));
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn record_roles_keep_both_references_and_the_selected_route(cx: &mut TestAppContext) {
    let tree = |ui: &mut VisualTestContext| ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
    let citation = "Citation · Docs · Decision #2 · D-17";
    let task = "Task · agents · exporter · Task #0 · T-42";
    let alternative = "Task · agents · exporter · Task #2 · No ID";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        change_store(
            &demo._dir.0.join("agents/exporter.rl"),
            "CREATE (:Task {title: 'Review the 2.4 release and every compatibility test across the whole exporter project before deciding whether to change the public API or retain the old endpoint.', status: 'Proposed'});",
        );
        let recorded = select_both_decision_routes(&mut demo);
        demo.click("fleet-jump-1");
        demo.click("fleet-select-1-0");
        demo.scroll(3);
        demo.click("fleet-select-1-1");
        demo.click("fleet-search-compare");
        let initial = tree(demo.ui);
        for label in [
            "3 records · 4 occurrences",
            "Wording",
            "Project",
            "Release",
            "Status",
            "Date",
            "Source",
            "2026-11-30",
            "Open",
            "Proposed",
            "retain the old endpoint.",
        ] {
            assert!(initial.contains(label), "{label}");
        }
        for field in 0..6 {
            let bounds = |ui: &mut VisualTestContext, i| {
                ui.debug_bounds(Box::leak(
                    format!("fleet-field-{i}-{field}").into_boxed_str(),
                ))
                .unwrap()
            };
            let first = bounds(demo.ui, 0);
            let second = bounds(demo.ui, 1);
            let third = bounds(demo.ui, 2);
            assert_eq!(first.top(), second.top());
            assert_eq!(second.top(), third.top());
            assert!(first.right() <= second.left() && second.right() <= third.left());
            assert!(
                third.right() <= px(1280.) && third.bottom() < px(800.),
                "{third:?}"
            );
        }
        // Select the mapped occurrence and the first task by keyboard.
        demo.click("fleet-origin-details-0");
        press("tab tab enter", demo.ui);
        assert!(focused_label(demo.ui).starts_with("Clear citation · Docs · Mapped source"));
        let route = demo.read(Investigation::citation_route).unwrap();
        assert!(route.contains("M-8") && route.contains("D-17"));
        press("tab tab tab tab tab", demo.ui);
        assert!(focused_label(demo.ui).starts_with("Add to handoff · "));
        press("tab tab tab tab space", demo.ui);
        assert!(
            focused_label(demo.ui).ends_with("T-42"),
            "{}",
            focused_label(demo.ui)
        );
        let selected = tree(demo.ui);
        assert!(selected.contains(citation) && selected.contains(task));
        press("tab tab tab tab enter", demo.ui);
        let changed = tree(demo.ui);
        assert!(changed.contains(alternative) && !changed.contains(task));
        assert_eq!(
            demo.read(Investigation::citation_route).as_ref(),
            Some(&route)
        );
        press("shift-tab shift-tab shift-tab shift-tab enter", demo.ui);
        demo.click("fleet-origin-details-0");
        for width in [620., 1280.] {
            demo.ui.simulate_resize(size(px(width), px(800.)));
            demo.ui.run_until_parked();
            let summary = tree(demo.ui);
            assert!(summary.contains(citation) && summary.contains(task));
            let roles = demo.ui.debug_bounds("fleet-roles").unwrap();
            let add = demo.ui.debug_bounds("fleet-clarify").unwrap();
            let list = demo.ui.debug_bounds("fleet-compare-records").unwrap();
            assert!(roles.right() <= px(width) && roles.bottom() <= list.top());
            assert!(add.right() <= roles.right() && add.bottom() <= roles.bottom());
            if width < 1280. {
                assert!(roles.size.height > add.size.height);
                let first = demo.ui.debug_bounds("fleet-field-0-5").unwrap();
                let second = demo.ui.debug_bounds("fleet-comparison-1").unwrap();
                assert!(first.bottom() <= second.top() && second.right() <= px(width));
            }
        }
        demo.click("fleet-clarify");
        demo.wait();
        assert!(tree(demo.ui).contains(&format!("Citation route · {route} · Local only")));
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn unlabelled_neighbour_explains_missing_wording_and_binding(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        demo.click("fleet-check-2");
        let path = demo
            .shell
            .read_with(demo.ui, |s, _| s.fleet.table.targets()[0].path.clone());
        change_store(&path, "MATCH (n:Note) REMOVE n.text, n:Note");
        demo.search();
        demo.read(|tab| {
            let (_, _, hit) = tab.result_at(&tab.results_id, 0).unwrap();
            assert!(results::link_text(&hit.trace.neighbours[0]).ends_with("Wording unavailable"));
            assert!(matches!(
                hit.neighbour_reference(0),
                Err(Issue::Unverifiable)
            ));
        });
        demo.click("fleet-select-0-0-near-0");
        demo.click("fleet-search-compare");
        let tree = demo.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(tree.contains(inspect::unavailable(Issue::Unverifiable)));
    }
}
