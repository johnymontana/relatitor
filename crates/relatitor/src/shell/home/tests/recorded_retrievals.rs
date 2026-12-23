use super::*;
use crate::shell::tests::{focused_label, press};

fn review(demo: &mut Example<'_>) -> Arc<RecordedClient> {
    demo.ui.simulate_accessibility_activation();
    demo.click("fleet-check-1");
    demo.click("fleet-search");
    let recorded = demo.record();
    demo.click("fleet-search-text");
    demo.ui.simulate_input("2.4");
    press("enter", demo.ui);
    demo.wait();
    demo.click("fleet-retrievals-0-0-path-0-1");
    demo.read(|tab| {
        assert!(matches!(tab.page, Page::Retrievals(_)));
        assert!(!tab.busy());
    });
    for selector in [
        "fleet-retrieval-back",
        "fleet-retrieval-field-0",
        "fleet-retrieval-field-3",
        "fleet-retrieval-check",
    ] {
        let bounds = demo.ui.debug_bounds(selector).unwrap();
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(1280.) && bounds.bottom() <= px(800.),
            "{selector} {bounds:?}"
        );
    }
    press("tab tab tab tab", demo.ui);
    assert_eq!(focused_label(demo.ui), "Check recorded retrievals");
    press("enter", demo.ui);
    demo.wait();
    recorded
}

fn labels(demo: &mut Example<'_>) -> String {
    demo.ui
        .update(|window, _| window.debug_a11y_tree_json().unwrap())
}

#[gpui::test]
fn recorded_retrievals_follow_the_event_and_return_to_the_filtered_review(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let docs = demo._dir.0.join("agents/docs.rl");
        change_store(&docs, "MATCH (d:Decision {id:'D-17'}) CREATE
            (:Retrieval {id:'evt-1',run_id:'agent-7',timestamp:'2026-12-14T12:00:00Z'})-[:RETRIEVED]->(d),
            (:Retrieval {id:'evt-2',run_id:'agent-8',timestamp:'2026-12-14T13:00:00Z'})-[:CITES]->(d);");
        let recorded = review(&mut demo);
        let evidence = labels(&mut demo);
        for label in [
            "Recorded events · 1",
            "Docs",
            "D-17",
            "evt-1",
            "agent-7 (STRING)",
            "cannot establish that an agent followed",
            "2026-12-14T12:00:00Z",
            "RETRIEVED",
        ] {
            assert!(evidence.contains(label), "missing {label}");
        }
        assert!(!evidence.contains("agent-8"));
        demo.click("fleet-retrieval-query");
        assert!(labels(&mut demo).contains("id(d) = $target"));
        demo.click("fleet-retrieval-filter");
        demo.ui.simulate_input("AGENT-7");
        demo.ui.run_until_parked();
        let bounds = demo.ui.debug_bounds("fleet-retrieval-graph-0").unwrap();
        assert!(bounds.right() <= px(1280.) && bounds.bottom() <= px(800.));
        demo.ui.simulate_input("8");
        demo.ui.run_until_parked();
        assert!(demo.ui.debug_bounds("fleet-retrieval-graph-0").is_none());
        assert!(labels(&mut demo).contains("No displayed run IDs match this filter"));
        press("backspace", demo.ui);
        demo.click("fleet-retrieval-graph-0");
        demo.wait();
        demo.shell.read_with(demo.ui, |s, _| {
            assert_eq!(s.route.tab(), DatabaseTab::Explore)
        });
        demo.click("fleet-graph-back");
        demo.read(|tab| assert!(matches!(tab.page, Page::Retrievals(_))));
        assert!(labels(&mut demo).contains("agent-7"));
        demo.click("fleet-retrieval-back");
        demo.read(|tab| {
            assert!(matches!(tab.page, Page::Results));
            assert_eq!(tab.retrieval_mappings.len(), 1);
            assert!(tab.selected.is_empty());
        });
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn recorded_retrievals_leave_an_uninstrumented_source_searchable(cx: &mut TestAppContext) {
    let mut app = cx.new_app();
    let mut demo = example(ThemeChoice::Dark, &mut app);
    let recorded = review(&mut demo);
    assert!(labels(&mut demo).contains("Retrieval instrumentation not observed"));
    assert!(demo.ui.debug_bounds("fleet-retrieval-graph-0").is_none());
    demo.click("fleet-retrieval-edit");
    demo.click("fleet-retrieval-back");
    demo.click("fleet-search-local");
    demo.wait();
    assert!(demo.ui.debug_bounds("fleet-passage-0-0").is_some());
    demo.read(|tab| assert!(tab.retrieval_mappings.is_empty()));
    assert!(recorded.take_requests().is_empty());
}
