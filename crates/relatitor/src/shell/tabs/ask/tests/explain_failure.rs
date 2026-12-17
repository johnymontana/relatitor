use super::*;
use crate::shell::tabs::query::tests::{settle, settle_runner};
use crate::shell::tests::{focused_label, press};
use relatitor_core::model::{Message, RecordedRequest};
use relatitor_core::query::RunKind;
use relatitor_core::session::Params;
use relatitor_core::settings::SettingsStore;
use relatitor_core::shell::ResultSlot;

const FAILED: &str = "MATCH (p:Person {name:$name, city:'private literal'} RETURN p LIMIT 8237";
const EDITED: &str = "RETURN 'local unsent edit'";
const FIX: &str =
    r#"{"statement":"MATCH (p:Person {name:$name}) RETURN p LIMIT 1","params":{"name":"example"}}"#;

fn failed_query(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            FAILED.into(),
            Params::from([("name".into(), Value::String("private parameter".into()))]),
            cx,
        );
        s.run_query(id, RunKind::Run, cx);
    });
    settle_runner(shell, id, cx);
    assert!(cx.debug_bounds("explain-failure").is_some());
    shell.update(cx, |s, cx| {
        s.query
            .get(id)
            .unwrap()
            .editor
            .update(cx, |e, cx| e.set_text(EDITED, cx));
    });
    cx.run_until_parked();
}

fn begin(cx: &mut VisualTestContext) {
    let button = cx.debug_bounds("explain-failure").unwrap();
    assert!(
        cx.debug_bounds("query-tab")
            .unwrap()
            .contains(&button.center())
    );
    cx.simulate_click(button.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ask-failure-attachment").is_some());
}

fn review(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    press("shift-tab enter", cx);
    wait_for_preview(cx);
    let body = cx.debug_bounds("ask-body").unwrap();
    for selector in ["ask-preview-question", "ask-composer", "ask-shortcut"] {
        let bounds = cx.debug_bounds(selector).unwrap();
        assert!(
            body.contains(&bounds.center()),
            "{selector} {bounds:?} outside {body:?}"
        );
    }
    let field = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
    cx.update(|window, cx| window.focus(&field.focus_handle(cx), cx));
}

#[gpui::test]
fn explain_failure_reviews_only_the_failed_attempt_and_replaces_with_undo(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
        cx.simulate_accessibility_activation();
        let id = open_query(&shell, &path, cx);
        let store = SettingsStore::at(path.parent().unwrap());
        store.update_app(|app| app.model = Some(model()));
        let client = Arc::new(RecordedClient::new([FIX, FIX].map(RecordedReply::text)));
        shell.update(cx, |s, cx| {
            s.persist.store = Some(store.clone());
            s.ask.client = Some(client.clone());
            s.select_tab(DatabaseTab::Ask, cx);
            s.change_preferences(
                id,
                |p| {
                    p.ai_data = AiDataSwitches {
                        sample_values: true,
                        result_rows: true,
                    }
                },
                cx,
            );
        });
        cx.run_until_parked();
        turn(
            &shell,
            id,
            "unrelated history",
            Arc::new(RecordedClient::new([RecordedReply::text(GRAPH)])),
            cx,
        );
        let editor = shell.update(cx, |s, cx| {
            s.ask.threads[&id]
                .field
                .update(cx, |f, cx| f.set_text("previous draft", cx));
            s.select_tab(DatabaseTab::Query, cx);
            s.run_label_sample(id, "Person", cx);
            s.query.get(id).unwrap().editor.clone()
        });
        settle_runner(&shell, id, cx);
        failed_query(&shell, id, cx);
        begin(cx);
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(shell.read_with(cx, |s, _| s.ask.threads[&id].running.is_none()));
        press("shift-tab shift-tab enter", cx);
        assert!(cx.debug_bounds("ask-failure-attachment").is_none());
        assert!(client.take_requests().is_empty());
        assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), EDITED);
        for replace in [false, true] {
            begin(cx);
            cx.simulate_input(" keep the name");
            review(&shell, id, cx);
            let expected = shell.read_with(cx, |s, _| {
                let db = s.workspace().get(id).unwrap();
                assert_eq!(db.graph(DatabaseTab::Query).unwrap().nodes().len(), 25);
                assert!(matches!(db.result(), ResultSlot::Failed(_)));
                let request = s.ask.threads[&id]
                    .review
                    .as_ref()
                    .unwrap()
                    .preview
                    .request()
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    (
                        request.exchanges,
                        request.context.samples(),
                        request.context.rows()
                    ),
                    (0, 0, 0)
                );
                assert!(request.question.contains("p:Person"));
                assert!(request.question.contains("$name"));
                assert!(request.question.contains("keep the name"));
                let prompt = request.prompt();
                let [Message::User(text)] = &prompt.messages[..] else {
                    panic!()
                };
                for secret in [
                    "private",
                    "8237",
                    "unrelated history",
                    EDITED,
                    "Person 04",
                    "previous draft",
                ] {
                    assert!(!text.contains(secret), "{text}");
                }
                prompt
            });
            assert!(client.take_requests().is_empty());
            press(keys("cmd-enter", "ctrl-enter"), cx);
            wait_for_answer(&shell, id, cx);
            assert!(
                matches!(&client.take_requests()[..], [RecordedRequest::Prompt(p)] if *p == expected)
            );
            shell.read_with(cx, |s, cx| {
                let answer = s.ask.threads[&id].answer.as_ref().unwrap();
                assert!(matches!(answer.outcome, Ok(Outcome::Suggestion)));
                assert!(answer.trace.run_time.is_none());
                let (_, diff) = s.ask.correction.as_ref().unwrap().diff.as_ref().unwrap();
                assert!(diff.contains(&format!("-{EDITED}")) && diff.contains("+MATCH"));
                assert_eq!(editor.read(cx).text(), EDITED);
            });
            let body = cx.debug_bounds("ask-body").unwrap();
            for key in [
                "ask-correction-diff",
                "ask-replace",
                "ask-cancel-correction",
            ] {
                let bounds = cx.debug_bounds(key).unwrap();
                assert!(
                    body.contains(&bounds.center()),
                    "{key} {bounds:?} outside {body:?}"
                );
            }
            if replace {
                for _ in 0..8 {
                    press("tab", cx);
                    if focused_label(cx) == "Replace in editor" {
                        break;
                    }
                }
                assert_eq!(focused_label(cx), "Replace in editor");
                press("enter", cx);
                shell.read_with(cx, |s, cx| {
                    let tab = s.query.get(id).unwrap();
                    assert!(!tab.is_busy(cx));
                    assert_eq!(tab.params.to_rows(cx)[0].text, "private parameter");
                    assert_eq!(
                        editor.read(cx).text(),
                        "MATCH (p:Person {name:$name}) RETURN p LIMIT 1"
                    );
                });
                press(keys("cmd-z", "ctrl-z"), cx);
            } else {
                press("shift-tab shift-tab enter", cx);
            }
            shell.read_with(cx, |s, cx| {
                assert_eq!(editor.read(cx).text(), EDITED);
                assert_eq!(s.ask.threads[&id].field.read(cx).text(), "previous draft");
                assert_eq!(
                    s.workspace()
                        .get(id)
                        .unwrap()
                        .graph(DatabaseTab::Query)
                        .unwrap()
                        .nodes()
                        .len(),
                    25
                );
            });
        }
        shell.update(cx, |s, _| s.persist.store = None);
        store.flush().unwrap();
    }
}

#[gpui::test]
fn explain_failure_switch_discards_late_reply_and_write_stops_for_review(cx: &mut TestAppContext) {
    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let Some((_other, second)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
    let other = open_query(&shell, &second, cx);
    let id = open_query(&shell, &path, cx);
    let store = SettingsStore::at(path.parent().unwrap());
    store.update_app(|app| app.model = Some(model()));
    let client = Arc::new(RecordedClient::new([FIX, WRITE].map(RecordedReply::text)));
    shell.update(cx, |s, _| {
        s.persist.store = Some(store.clone());
        s.ask.client = Some(client.clone());
    });
    failed_query(&shell, id, cx);
    begin(cx);
    review(&shell, id, cx);
    press(keys("cmd-enter", "ctrl-enter"), cx);
    // Generate a reply, but switch targets before the polling task sees it.
    shell.update(cx, |s, cx| assert!(s.poll_ask(id, cx)));
    let start = Instant::now();
    while client.take_requests().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::yield_now();
    }
    shell.update(cx, |s, cx| s.activate_database(other, cx));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    shell.update(cx, |s, cx| {
        assert!(s.ask.correction.is_none());
        assert!(!s.poll_ask(id, cx));
        assert!(s.ask.threads.get(&other).is_none_or(|t| t.answer.is_none()));
        s.activate_database(id, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ask-correction-diff").is_none());
    begin(cx);
    review(&shell, id, cx);
    press(keys("cmd-enter", "ctrl-enter"), cx);
    wait_for_answer(&shell, id, cx);
    assert!(cx.debug_bounds("ask-approval").is_some());
    assert!(cx.debug_bounds("ask-replace").is_none());
    let review = cx.debug_bounds("ask-approve").unwrap();
    assert!(
        cx.debug_bounds("ask-body")
            .unwrap()
            .contains(&review.center()),
        "{review:?}"
    );
    cx.simulate_click(review.center(), gpui::Modifiers::none());
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| s.edits.validation(id).is_some())
    });
    assert!(cx.debug_bounds("review-commit").is_some());
    shell.update(cx, |s, cx| {
        assert_eq!(s.edits.stage(id).unwrap().len(), 1);
        assert_eq!(s.query.get(id).unwrap().editor.read(cx).text(), EDITED);
        s.persist.store = None;
    });
    store.flush().unwrap();
}
