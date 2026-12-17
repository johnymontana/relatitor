use super::*;
use crate::shell::tests::{focused_label, press};

#[gpui::test]
fn passages_first_keeps_matches_and_coverage_independent(cx: &mut TestAppContext) {
    let tree = |ui: &mut VisualTestContext| ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        // The three release stores plus a fourth, skipped, context.
        let busy = demo.sources.watched_folders[0].join("other.rl");
        let _writer = relate::Database::open(busy.to_str().unwrap()).unwrap();
        demo.click("fleet-check-0");
        demo.click("fleet-check-4");
        demo.click("fleet-search");
        let recorded = demo.record();
        demo.click("fleet-search-text");
        demo.ui.simulate_input(AGENT_QUERY);
        press("enter", demo.ui);
        demo.wait();
        let viewport = demo.ui.debug_bounds("fleet-passages").unwrap();
        let coverage = demo.ui.debug_bounds("fleet-coverage-0").unwrap();
        assert!(viewport.right() <= coverage.left() && coverage.right() <= px(1280.));
        for selector in ["fleet-coverage-1", "fleet-coverage-2", "fleet-coverage-3"] {
            let bounds = demo.ui.debug_bounds(selector).unwrap();
            assert_eq!(coverage.size.width, bounds.size.width);
            assert!(bounds.bottom() <= viewport.bottom());
        }
        for selector in [
            "fleet-passage-1-0",
            "fleet-method-1-0-0",
            "fleet-passage-3-0",
            "fleet-method-3-0-0",
        ] {
            let bounds = demo.ui.debug_bounds(selector).unwrap();
            assert!(
                bounds.left() >= viewport.left() && bounds.right() <= viewport.right(),
                "{selector} {bounds:?}"
            );
            assert!(
                bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom(),
                "{selector} {bounds:?}"
            );
        }
        let initial = tree(demo.ui);
        for label in [
            "Docs · 0 matches · Partial",
            "1 match · Partial",
            "Busy · Active writer",
            "Remove export API in 2.4",
            "Task #0 · T-42",
            "Local text · Task.title",
            "Export API compatibility test passed.",
            "TestResult #0 · R-81",
            "Local text · TestResult.result",
        ] {
            assert!(initial.contains(label), "{label}");
        }
        assert!(!initial.contains("limit 25"));
        // Start from the search input and select the task.
        press("tab tab tab tab tab space", demo.ui);
        assert_eq!(focused_label(demo.ui), "Deselect");
        let before = demo.ui.debug_bounds("fleet-passage-1-0").unwrap();
        demo.click("fleet-coverage-toggle-1");
        assert!(focused_label(demo.ui).starts_with("Hide coverage for "));
        let lines = tree(demo.ui);
        assert!(lines.contains("limit 25") && lines.contains("No vector index"));
        assert!(
            lines.contains("Readiness unchecked")
                && !lines.contains("Search by meaning unavailable")
        );
        assert!(demo.ui.debug_bounds("fleet-fields-1").is_some());
        assert_eq!(
            demo.ui.debug_bounds("fleet-coverage-1").unwrap().size.width,
            coverage.size.width
        );
        press("space", demo.ui);
        assert!(focused_label(demo.ui).starts_with("Show coverage for "));
        press("enter", demo.ui);
        assert_eq!(demo.ui.debug_bounds("fleet-passage-1-0").unwrap(), before);
        press("tab enter", demo.ui);
        assert_eq!(focused_label(demo.ui), "Show in graph");
        let focus = demo.ui.update(|w, cx| w.focused(cx).unwrap());
        press("enter", demo.ui);
        demo.wait();
        demo.shell.read_with(demo.ui, |s, _| {
            assert_eq!(s.route.tab(), DatabaseTab::Explore)
        });
        demo.click("fleet-graph-back");
        assert!(demo.ui.update(|w, _| focus.is_focused(w)));
        assert_eq!(demo.ui.debug_bounds("fleet-passage-1-0").unwrap(), before);
        assert!(demo.ui.debug_bounds("fleet-fields-1").is_some());
        demo.read(|tab| {
            assert_eq!(tab.selected.len(), 1);
            assert_eq!(tab.selected[0].db, 1);
        });
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn identifier_search_uses_keys_in_one_context_without_sending_text(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        let recorded = demo.record();
        demo.click("fleet-search-text");
        demo.ui.simulate_input("T-42");
        press("enter", demo.ui);
        demo.wait();
        demo.read(|tab| {
            let db = &tab.run.as_ref().unwrap().databases()[0];
            assert_eq!(db.state, State::Empty);
            assert!(
                db.report
                    .as_ref()
                    .unwrap()
                    .omitted
                    .contains(&evidence::Field::new("Task", "id"))
            );
        });
        // Local, review, passage list, coverage list, disclosure.
        press("tab tab tab tab tab enter", demo.ui);
        // Evidence, meaning, uncovered fields.
        press("tab tab tab enter", demo.ui);
        let panel = demo
            .ui
            .debug_bounds("fleet-fields-panel")
            .expect("field picker");
        assert!(panel.left() >= px(0.) && panel.right() <= px(1280.));
        assert!(panel.top() >= px(0.) && panel.bottom() <= px(800.));
        press("escape", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-fields-panel").is_none());
        press("enter", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-fields-panel").is_some());
        press("tab", demo.ui);
        demo.ui.simulate_input("task.ID");
        demo.ui.run_until_parked();
        press("tab space", demo.ui);
        press("tab enter", demo.ui);
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-fields-panel").is_none());
        assert!(demo.ui.debug_bounds("fleet-hit-0-0").is_some());
        demo.read(|tab| {
            let db = &tab.run.as_ref().unwrap().databases()[0];
            let report = db.report.as_ref().unwrap();
            assert_eq!(db.state, State::Partial);
            assert_eq!(report.hits[0].passage, "T-42");
            assert!(matches!(
                &report.hits[0].reasons[..],
                [Reason::Text {field, ..}] if *field == evidence::Field::new("Task", "id")
            ));
            assert_eq!(
                report.text.last().unwrap().limit,
                relatitor_core::search::FALLBACK_HITS
            );
            assert!(tab.overrides.is_empty());
            assert!(tab.pending_send.is_none());
        });
        // A second scan's queued reply cannot attach to changed text.
        demo.click("fleet-fields-0");
        press("tab", demo.ui);
        demo.ui.simulate_input("status");
        demo.ui.run_until_parked();
        press("tab space", demo.ui);
        press("tab enter", demo.ui);
        assert!(demo.read(Investigation::busy));
        demo.click("fleet-search-text");
        demo.ui.simulate_input("x");
        demo.wait();
        demo.read(|tab| {
            let db = &tab.run.as_ref().unwrap().databases()[0];
            assert_eq!(db.state, State::Stopped);
            let report = db.report.as_ref().unwrap();
            assert!(
                report
                    .omitted
                    .contains(&evidence::Field::new("Task", "status"))
            );
            assert_eq!(report.hits[0].passage, "T-42");
        });
        assert!(recorded.take_requests().is_empty());
    }
}
