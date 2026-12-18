use super::*;
use crate::shell::tabs::query::tests::settle_runner;
use crate::shell::tests::{focused_label, press};
use relatitor_core::model::{Message, RecordedRequest};
use relatitor_core::query::RunKind;
use relatitor_core::session::Params;

const FAILED: &str = "MATCH (p:Person {name:$name, city:'private literal'} RETURN p LIMIT 8237";
const EDITED: &str = "RETURN 'local unsent edit'";
const FIX: &str =
    r#"{"statement":"MATCH (p:Person {name:$name}) RETURN p LIMIT 1","params":{"name":"example"}}"#;

fn ordinary_thread(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Entity<TextInput> {
    shell.update(cx, |s, cx| {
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
        shell,
        id,
        "unrelated history",
        Arc::new(RecordedClient::new([RecordedReply::text(GRAPH)])),
        cx,
    );
    shell.update(cx, |s, cx| {
        s.ask.threads[&id]
            .field
            .update(cx, |f, cx| f.set_text("previous draft", cx));
        s.select_tab(DatabaseTab::Query, cx);
        s.ask.threads[&id].field.clone()
    })
}

fn assert_ordinary(shell: &Shell, id: DatabaseId, original: &Entity<TextInput>, cx: &gpui::App) {
    let thread = &shell.ask.threads[&id];
    assert_eq!(&thread.field, original);
    assert_eq!(thread.field.read(cx).text(), "previous draft");
    assert_eq!(thread.questions, ["unrelated history"]);
    assert!(matches!(
        thread.answer.as_ref().unwrap().outcome,
        Ok(Outcome::Rows(_))
    ));
    assert!(thread.table.is_some());
    assert_eq!(
        shell
            .workspace()
            .get(id)
            .unwrap()
            .graph(DatabaseTab::Ask)
            .unwrap()
            .nodes()
            .len(),
        2
    );
}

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
    focus_composer(shell, id, cx);
}

#[gpui::test]
fn explain_failure_reviews_only_the_failed_attempt_and_replaces_with_undo(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.simulate_accessibility_activation();
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([FIX, FIX].map(RecordedReply::text)));
        let store = configure_model(&shell, &path, client.clone(), cx);
        let ordinary = ordinary_thread(&shell, id, cx);
        let editor = shell.update(cx, |s, cx| {
            s.run_label_sample(id, "Person", cx);
            s.query.get(id).unwrap().editor.clone()
        });
        settle_runner(&shell, id, cx);
        failed_query(&shell, id, cx);
        begin(cx);
        shell.read_with(cx, |s, cx| {
            assert_ordinary(s, id, &ordinary, cx);
            assert_ne!(s.ask.composer(id).unwrap().field, ordinary);
        });
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(shell.read_with(cx, |s, _| s.ask.composer(id).unwrap().running.is_none()));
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
                assert_eq!(db.query_failure().unwrap().request.statement, FAILED);
                let request = s
                    .ask
                    .composer(id)
                    .unwrap()
                    .review
                    .as_ref()
                    .unwrap()
                    .preview()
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
                assert_ordinary(s, id, &ordinary, cx);
                let answer = s.ask.composer(id).unwrap().answer.as_ref().unwrap();
                assert!(matches!(answer.outcome, Ok(Outcome::Suggestion)));
                assert!(answer.trace.run_time.is_none());
                let diff = s
                    .ask
                    .correction
                    .as_ref()
                    .unwrap()
                    .comparison
                    .diff()
                    .unwrap();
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
                assert_ordinary(s, id, &ordinary, cx);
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
    let other = open_query(&shell, &second, cx);
    let id = open_query(&shell, &path, cx);
    let client = Arc::new(RecordedClient::new([FIX, WRITE].map(RecordedReply::text)));
    let store = configure_model(&shell, &path, client.clone(), cx);
    let ordinary = ordinary_thread(&shell, id, cx);
    failed_query(&shell, id, cx);
    begin(cx);
    review(&shell, id, cx);
    press(keys("cmd-enter", "ctrl-enter"), cx);
    let owner = shell.read_with(cx, |s, _| s.ask.composer(id).unwrap().field.entity_id());
    // Generate a reply, but switch targets before the polling task sees it.
    shell.update(cx, |s, cx| assert!(s.poll_ask(id, owner, cx)));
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
        assert_ordinary(s, id, &ordinary, cx);
        assert_eq!(s.query.get(id).unwrap().editor.read(cx).text(), EDITED);
        assert!(!s.poll_ask(id, owner, cx));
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

#[gpui::test]
fn explain_failure_edit_cancels_the_pending_correction_and_requires_a_new_review(
    cx: &mut TestAppContext,
) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        let (client, requests) = mpsc::channel();
        let store = configure_model(&shell, &path, Arc::new(Delayed(client)), cx);
        let ordinary = ordinary_thread(&shell, id, cx);
        failed_query(&shell, id, cx);
        begin(cx);
        review(&shell, id, cx);
        let (field, focus) = focus_composer(&shell, id, cx);
        // Expand to the tab from the rail with the approved draft still open.
        press("tab tab enter", cx);
        assert!(
            shell.read_with(cx, |s, _| s.route.is_showing(DatabaseTab::Ask)
                && s.ask.composer(id).unwrap().field == field)
        );
        assert!(cx.update(|window, _| focus.is_focused(window)));
        let pending = send_and_hold(&requests, cx);
        shell.read_with(cx, |s, cx| {
            assert_ordinary(s, id, &ordinary, cx);
            assert!(s.ask.threads[&id].running.is_none());
            assert!(s.ask.correction(id).unwrap().composer.running.is_some());
        });
        cx.simulate_input(" Keep the filter.");
        cx.run_until_parked();
        assert!(pending.cancel.is_cancelled());
        pending.reply.send(FIX).unwrap();
        press(keys("cmd-enter", "ctrl-enter"), cx);
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        shell.update(cx, |s, cx| {
            assert_ordinary(s, id, &ordinary, cx);
            let thread = s.ask.composer(id).unwrap();
            assert!(thread.running.is_none());
            assert!(thread.review.is_none());
            assert!(thread.answer.is_none());
            assert!(thread.field.read(cx).text().contains("Keep the filter."));
            assert!(s.checked_replacement(cx).is_none());
            assert_eq!(s.query.get(id).unwrap().editor.read(cx).text(), EDITED);
            s.persist.store = None;
        });
        assert!(requests.try_recv().is_err());
        store.flush().unwrap();
    }
}

#[gpui::test]
fn explain_failure_keeps_the_sent_editor_and_ignores_ordinary_sharing(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        let (client, requests) = mpsc::channel();
        let store = configure_model(&shell, &path, Arc::new(Delayed(client)), cx);
        let ordinary = ordinary_thread(&shell, id, cx);
        failed_query(&shell, id, cx);
        begin(cx);
        review(&shell, id, cx);
        let pending = send_and_hold(&requests, cx);
        shell.update(cx, |s, cx| {
            s.change_preferences(id, |p| p.ai_data = AiDataSwitches::default(), cx);
            s.query
                .get(id)
                .unwrap()
                .editor
                .update(cx, |e, cx| e.set_text("RETURN 77", cx));
        });
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        assert!(!pending.cancel.is_cancelled());
        pending.reply.send(FIX).unwrap();
        wait_for_answer(&shell, id, cx);
        assert!(cx.debug_bounds("ask-correction-diff").is_some());
        shell.update(cx, |s, cx| {
            let diff = s.ask.correction(id).unwrap().comparison.diff().unwrap();
            assert!(diff.contains(EDITED) && !diff.contains("RETURN 77"));
            assert!(s.checked_replacement(cx).is_none());
            assert_ordinary(s, id, &ordinary, cx);
            s.persist.store = None;
        });
        assert!(requests.try_recv().is_err());
        store.flush().unwrap();
    }
}
