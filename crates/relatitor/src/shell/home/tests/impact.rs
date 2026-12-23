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
        // The task and the replacement are visible, but the link belongs
        // to the original decision selected through the mapped evidence path.
        let expected = demo.read(|tab| {
            let record = tab.selected[0].record(tab);
            assert_eq!(record.reference.as_deref(), Some("D-17"));
            Selected::Node(record.node.id.to_string().into())
        });
        let source = demo.ui.debug_bounds("fleet-reference-source").unwrap();
        assert!(source.right() <= px(1280.) && source.bottom() <= px(800.));
        let focus = demo.ui.update(|w, cx| w.focused(cx).unwrap());
        press("shift-tab", demo.ui);
        assert_eq!(focused_label(demo.ui), "Open source in graph");
        press("enter", demo.ui);
        demo.wait();
        let docs = dir.join("docs.rl").canonicalize().unwrap();
        demo.shell.read_with(demo.ui, |s, _| {
            assert_eq!(s.route.scope(), Scope::Database);
            assert_eq!(s.route.tab(), DatabaseTab::Explore);
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            assert_eq!(s.route.selection(), Some(&expected));
            assert_eq!(s.workspace().active().unwrap().database().path(), docs);
        });
        demo.click("fleet-graph-back");
        demo.read(|tab| assert!(matches!(tab.page, Page::Impact(_))));
        assert!(demo.ui.update(|w, _| focus.is_focused(w)));
        assert!(labels(demo.ui).contains("T-77"));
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
fn decision_impact_refuses_a_changed_source_before_explore(cx: &mut TestAppContext) {
    let mut demo = example(ThemeChoice::Light, cx);
    let requests = decisions(&mut demo);
    demo.click("fleet-references-0-0-path-0-1");
    demo.wait();
    change_store(
        &demo._dir.0.join("agents/docs.rl"),
        "MATCH (d:Decision {id:'D-17'}) SET d.text = 'Different wording after review'",
    );
    demo.click("fleet-reference-source");
    demo.wait();
    demo.read(|tab| {
        assert!(matches!(tab.page, Page::Impact(_)));
        assert!(tab.graph.is_none());
        assert!(
            [Issue::Changed, Issue::Unverifiable]
                .into_iter()
                .any(|issue| tab.notice.as_deref() == Some(inspect::unavailable(issue))),
            "{:?}",
            tab.notice
        );
    });
    assert!(demo.ui.debug_bounds("fleet-search-notice").is_some());
    demo.shell.read_with(demo.ui, |s, _| {
        assert!(showing(&s.route));
        assert!(s.workspace().is_empty());
    });
    assert!(requests.take_requests().is_empty());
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
