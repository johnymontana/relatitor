use super::*;
use crate::shell::tests::{focused_label, press};

fn labels(ui: &mut VisualTestContext) -> String {
    ui.update(|w, _| w.debug_a11y_tree_json().unwrap())
}

fn decisions(demo: &mut Example<'_>) -> Arc<RecordedClient> {
    demo.ui.simulate_accessibility_activation();
    demo.click("fleet-check-0");
    demo.click("fleet-check-4");
    demo.click("fleet-search");
    let requests = demo.record();
    demo.click("fleet-search-text");
    demo.ui.simulate_input("2.4");
    press("enter", demo.ui);
    demo.wait();
    requests
}

#[gpui::test]
fn decision_impact_reviews_originals_and_preserves_results(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let dir = demo._dir.0.join("agents");
        change_store(
            &dir.join("docs.rl"),
            "MATCH (d:Decision {id:'D-17'}) CREATE (n:Decision {id:'D-18', project:'Exporter', release:'2.5', text:'Retire the endpoint'})-[:SUPERSEDES]->(d)",
        );
        change_store(
            &dir.join("other.rl"),
            "MATCH (d:Decision {id:'D-17'}) CREATE (t:Task {id:'T-77', title:'Keep endpoint', status:'Open', project:'Exporter', release:'2.5'})-[:CITES]->(d)",
        );
        let requests = decisions(&mut demo);
        demo.click("fleet-select-0-0-path-0-1");
        demo.click("fleet-references-0-0-path-0-1");
        demo.wait();
        demo.read(|tab| assert!(matches!(tab.page, Page::Impact(_)), "{:?}", tab.notice));
        let bounds = demo.ui.debug_bounds("fleet-reference-list").unwrap();
        assert!(bounds.right() <= px(1280.) && bounds.bottom() <= px(800.));
        let top = labels(demo.ui);
        for word in ["1 active in scope", "D-18", "D-17", "SUPERSEDES", "2.5"] {
            assert!(top.contains(word), "missing {word}");
        }
        assert_eq!(
            focused_label(demo.ui),
            "Decision references by context and task"
        );
        press("end", demo.ui);
        let bottom = labels(demo.ui);
        for word in ["Other agent", "Active task", "T-77", "CITES"] {
            assert!(bottom.contains(word), "missing {word}");
        }
        press("home", demo.ui);
        demo.click("fleet-results-back");
        demo.read(|tab| {
            assert_eq!(tab.selected.len(), 1);
            assert_eq!(tab.text, "2.4");
        });
        assert!(requests.take_requests().is_empty());
    }
}

#[gpui::test]
fn decision_impact_cannot_infer_replacement_or_clear_a_busy_source(cx: &mut TestAppContext) {
    let mut demo = example(ThemeChoice::Dark, cx);
    let busy = demo._dir.0.join("agents/other.rl");
    let _writer = relate::Database::open(busy.to_str().unwrap()).unwrap();
    decisions(&mut demo);
    demo.click("fleet-references-0-0-path-0-1");
    demo.wait();
    let review = labels(demo.ui);
    assert!(review.contains("Partial coverage"));
    assert!(review.contains("No confirmed replacement"));
    assert!(review.contains("0 active in scope"));
}
