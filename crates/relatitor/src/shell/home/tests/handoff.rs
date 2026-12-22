use super::*;
use crate::shell::tests::{focused_label, press};
use crate::ui::text_clipboard;

const DECISION: &str = "Docs · Decision D-17";
const TASK: &str = "exporter · Task T-42";
const QUOTE: &str = "legacy download endpoint";
const BEFORE_COPY: &str = "Keep the previous clipboard";

fn select_decision_and_task(demo: &mut Example<'_>) -> Arc<RecordedClient> {
    demo.ui.simulate_accessibility_activation();
    demo.ui.update(|_, cx| {
        text_clipboard::isolate(cx);
        text_clipboard::write(BEFORE_COPY.into(), cx);
    });
    demo.click("fleet-check-1");
    demo.click("fleet-check-2");
    demo.click("fleet-search");
    let recorded = demo.record();
    demo.click("fleet-search-text");
    demo.ui.simulate_input("2.4");
    press("enter", demo.ui);
    demo.wait();
    demo.click("fleet-select-0-0-path-0-1");
    demo.click("fleet-jump-1");
    demo.click("fleet-select-1-0");
    recorded
}

fn review(demo: &mut Example<'_>) -> Arc<RecordedClient> {
    let recorded = select_decision_and_task(demo);
    demo.click("fleet-search-compare");
    demo.click("fleet-handoff-add-0");
    demo.read(|tab| {
        assert!(matches!(tab.page, Page::Compare));
        assert_eq!(tab.handoff.draft.preview(), DECISION);
    });
    demo.click("fleet-handoff-add-1");
    demo.click("fleet-handoff-review");
    demo.read(|tab| {
        assert!(matches!(tab.page, Page::Handoff));
        assert_eq!(tab.handoff.draft.preview(), format!("{DECISION}\n\n{TASK}"));
    });
    for selector in [
        "fleet-handoff-cancel",
        "fleet-handoff-copy",
        "fleet-handoff-source-0",
        "fleet-handoff-excerpt-0",
    ] {
        let bounds = demo.ui.debug_bounds(selector).unwrap();
        assert!(
            bounds.left() >= px(0.) && bounds.right() <= px(1280.),
            "{selector} {bounds:?}"
        );
        assert!(
            bounds.top() >= px(0.) && bounds.bottom() <= px(800.),
            "{selector} {bounds:?}"
        );
    }
    recorded
}

fn quote_decision(demo: &mut Example<'_>) {
    let source = demo.read(|tab| tab.handoff.sources[0].input.clone());
    demo.click("fleet-handoff-source-0");
    press("home", demo.ui);
    for _ in "Keep the ".chars() {
        press("right", demo.ui);
    }
    for _ in QUOTE.chars() {
        press("shift-right", demo.ui);
    }
    press("backspace", demo.ui);
    demo.ui.simulate_input("replacement");
    source.read_with(demo.ui, |input, _| {
        assert_eq!(
            input.text(),
            "Keep the legacy download endpoint available through 2.4"
        );
        assert_eq!(&input.text()[input.selection()], QUOTE);
    });
    demo.click("fleet-handoff-excerpt-0");
    // The exact output excludes paths, surrounding messages, unselected
    // fields, and even the rest of the selected decision's wording.
    demo.read(|tab| {
        assert_eq!(
            tab.handoff.draft.preview(),
            format!("{DECISION}\n{QUOTE}\n\n{TASK}")
        );
    });
}

fn clipboard(demo: &mut Example<'_>) -> String {
    demo.ui.update(|_, cx| text_clipboard::read(cx)).unwrap()
}

fn copy_and_wait(demo: &mut Example<'_>) {
    assert_eq!(clipboard(demo), BEFORE_COPY);
    demo.click("fleet-handoff-copy");
    for _ in 0..500 {
        demo.ui.executor().advance_clock(Duration::from_millis(60));
        demo.ui.run_until_parked();
        if demo.read(|tab| tab.handoff.pending.is_none()) {
            return;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    panic!("handoff check did not finish");
}

#[gpui::test]
fn copy_matches_reviewed_passage_without_writes_or_model_calls(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let stores = ["docs.rl", "exporter.rl"].map(|name| demo._dir.0.join("agents").join(name));
        let before = stores.each_ref().map(|path| fs::read(path).unwrap());
        let recorded = review(&mut demo);
        quote_decision(&mut demo);

        demo.click("fleet-handoff-source-0");
        press("shift-tab shift-tab", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Move down · {DECISION}"));
        press("enter", demo.ui);
        let preview = demo.read(|tab| tab.handoff.draft.preview());
        assert_eq!(preview, format!("{TASK}\n\n{DECISION}\n{QUOTE}"));
        let tree = demo.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let nodes = tree["nodes"].as_object().unwrap();
        assert!(nodes.values().any(|node| node["aria"]["label"] == preview));
        copy_and_wait(&mut demo);
        assert_eq!(clipboard(&mut demo), preview);
        assert!(recorded.take_requests().is_empty());
        for (path, original) in stores.iter().zip(before) {
            assert!(
                fs::read(path).unwrap() == original,
                "{} changed",
                path.display()
            );
        }
    }
}

#[gpui::test]
fn remove_and_cancel_by_keyboard_discard_the_draft(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let recorded = review(&mut demo);
        demo.click("fleet-handoff-source-0");
        press("shift-tab", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Remove · {DECISION}"));
        press("space", demo.ui);
        demo.read(|tab| assert_eq!(tab.handoff.draft.preview(), TASK));

        demo.click("fleet-handoff-source-0");
        // Disabled move buttons may be skipped in the tab order.
        for _ in 0..5 {
            press("shift-tab", demo.ui);
            if focused_label(demo.ui) == "Cancel handoff" {
                break;
            }
        }
        assert_eq!(focused_label(demo.ui), "Cancel handoff");
        press("enter", demo.ui);
        demo.read(|tab| {
            assert!(matches!(tab.page, Page::Compare));
            assert!(tab.handoff.draft.items().is_empty());
            assert!(tab.handoff.sources.is_empty());
            assert_eq!(tab.selected.len(), 2);
        });
        assert_eq!(clipboard(&mut demo), BEFORE_COPY);
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn keyboard_focus_follows_the_moved_record_and_reveals_the_next_card(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let recorded = select_decision_and_task(&mut demo);
        demo.click("fleet-jump-0");
        demo.click("fleet-select-0-0");
        demo.click("fleet-search-compare");
        demo.click("fleet-handoff-add-0");
        demo.click("fleet-handoff-add-1");
        demo.click("fleet-handoff-add-2");
        demo.click("fleet-handoff-review");
        demo.click("fleet-handoff-source-0");
        press("shift-tab shift-tab enter", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Move down · {DECISION}"));
        press("enter", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Move up · {DECISION}"));
        let statement = "Docs · Statement S-1";
        demo.read(|tab| {
            assert_eq!(
                tab.handoff.draft.preview(),
                format!("{TASK}\n\n{statement}\n\n{DECISION}")
            );
        });

        let viewport = demo.ui.debug_bounds("fleet-handoff-editor").unwrap();
        let visible = |ui: &mut VisualTestContext, selector| {
            let bounds = ui.debug_bounds(selector).unwrap();
            assert!(
                bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom(),
                "{selector} {bounds:?} outside {viewport:?}"
            );
        };
        visible(demo.ui, "fleet-handoff-up-2");
        press("shift-tab", demo.ui);
        assert_eq!(
            focused_label(demo.ui),
            format!("Include Date · {statement}")
        );
        visible(demo.ui, "fleet-handoff-up-1");
        press("tab tab", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Remove · {DECISION}"));
        visible(demo.ui, "fleet-handoff-Date-2");
        press("space", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Remove · {statement}"));
        press("space", demo.ui);
        assert_eq!(focused_label(demo.ui), format!("Remove · {TASK}"));
        press("space", demo.ui);
        assert_eq!(focused_label(demo.ui), "Cancel handoff");
        assert_eq!(clipboard(&mut demo), BEFORE_COPY);
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn leaving_and_reopening_a_review_invalidates_an_in_flight_copy(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let recorded = review(&mut demo);
        // Keep the foreground callback queued while replacing the review.
        // The preview and selection are identical on either side of Back.
        demo.shell.update(demo.ui, |s, cx| {
            s.copy_handoff(cx);
            let tab = s.fleet.investigation().unwrap();
            let first = tab.handoff.pending.clone().unwrap();
            s.close_handoff(false);
            s.review_handoff(cx);
            assert!(first.is_cancelled());
        });
        demo.ui.run_until_parked();
        demo.read(|tab| {
            assert!(matches!(tab.page, Page::Handoff));
            assert!(tab.notice.is_none());
            assert!(tab.handoff.pending.is_none());
            assert_eq!(tab.handoff.draft.preview(), format!("{DECISION}\n\n{TASK}"));
        });
        assert_eq!(clipboard(&mut demo), BEFORE_COPY);
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn changed_decision_blocks_the_entire_copy(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        let recorded = review(&mut demo);
        quote_decision(&mut demo);
        change_store(
            &demo._dir.0.join("agents/docs.rl"),
            "MATCH (d:Decision) SET d.text = 'Superseded'",
        );
        copy_and_wait(&mut demo);
        demo.read(|tab| {
            assert!(tab.notice.as_deref().unwrap().contains("changed"));
        });
        assert!(demo.ui.debug_bounds("fleet-search-notice").is_some());
        assert_eq!(clipboard(&mut demo), BEFORE_COPY);
        assert!(recorded.take_requests().is_empty());
    }
}
