use super::*;

#[gpui::test]
fn ask_preview_keyboard_in_tab_and_rail_keeps_the_draft_and_sends_only_on_request(
    cx: &mut TestAppContext,
) {
    use crate::shell::tests::press;
    use relatitor_core::model::RecordedRequest;

    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([RecordedReply::text(WRITE)]));
        let store = configure_model(&shell, &path, client.clone(), cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
        cx.run_until_parked();
        let (field, focus) = focus_composer(&shell, id, cx);
        cx.simulate_input("Add Ada");
        for rail in [false, true] {
            if rail {
                shell.update(cx, |s, cx| {
                    s.select_tab(DatabaseTab::Query, cx);
                    s.set_panel_width(crate::shell::Side::Right, 290., cx);
                    s.route.toggle_ask();
                    cx.notify();
                });
                cx.run_until_parked();
            }
            cx.update(|window, cx| window.focus(&focus, cx));
            press("shift-tab enter", cx);
            assert!(cx.debug_bounds("ask-preview").is_some());
            wait_for_preview(cx);
            let body = cx.debug_bounds("ask-body").unwrap();
            for key in [
                "ask-review-context",
                "ask-preview-question",
                "ask-preview-schema",
                "ask-preview-indexes",
                "ask-preview-instructions",
            ] {
                let bounds = cx.debug_bounds(key).unwrap();
                assert!(
                    body.contains(&bounds.center()),
                    "{key} {bounds:?} outside {body:?}"
                );
            }
            assert!(cx.debug_bounds("ask-preview-text").is_none());
            assert!(cx.debug_bounds("ask-preview-rows").is_none());
            assert!(cx.debug_bounds("ask-preview-samples").is_none());
            press("tab enter", cx);
            assert!(cx.debug_bounds("ask-preview-text").is_some());
            // The thread has no exchanges and is skipped in the tab order.
            press("tab tab tab enter", cx);
            let top = cx.debug_bounds("ask-preview-content").unwrap().top();
            press("tab pagedown", cx);
            assert!(cx.debug_bounds("ask-preview-content").unwrap().top() < top);
            press("pageup", cx);
            assert_eq!(cx.debug_bounds("ask-preview-content").unwrap().top(), top);
            press(
                "shift-tab shift-tab shift-tab shift-tab shift-tab enter",
                cx,
            );
            assert!(cx.debug_bounds("ask-preview").is_none());
            assert_eq!(
                field.read_with(cx, |input, _| input.text().to_owned()),
                "Add Ada"
            );
            assert!(client.take_requests().is_empty());
        }

        press("enter", cx);
        wait_for_preview(cx);
        shell.update(cx, |s, cx| {
            s.change_preferences(id, |p| p.ai_data.sample_values = true, cx)
        });
        cx.run_until_parked();
        wait_for_preview(cx);
        assert!(cx.debug_bounds("ask-preview-samples").is_some());
        assert!(cx.debug_bounds("ask-preview-rows").is_none());
        assert!(cx.debug_bounds("ask-preview-text").is_none());
        let expected = shell.read_with(cx, |s, _| {
            let review = s.ask.threads[&id].review.as_ref().unwrap();
            let request = review.preview().request().unwrap().unwrap();
            assert!(request.context.samples() > 0);
            request.prompt()
        });
        assert!(client.take_requests().is_empty());
        cx.update(|window, cx| window.focus(&focus, cx));
        press(keys("cmd-enter", "ctrl-enter"), cx);
        wait_for_answer(&shell, id, cx);
        let requests = client.take_requests();
        assert!(matches!(&requests[..], [RecordedRequest::Prompt(actual)] if *actual == expected));
        assert!(cx.debug_bounds("ask-preview").is_none());
        assert!(cx.debug_bounds("ask-approval").is_some());
        shell.update(cx, |s, _| {
            let answer = s.ask.threads[&id].answer.as_ref().unwrap();
            assert!(answer.trace.run_time.is_none());
            s.persist.store = None;
        });
        store.flush().unwrap();
    }
}

#[gpui::test]
fn ask_preview_drops_stale_reads_after_question_thread_session_model_or_target_changes(
    cx: &mut TestAppContext,
) {
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::session::{Location, Session};
    use relatitor_core::shell::Mode;

    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    let id = open_query(&shell, &path, cx);
    let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
    let store = configure_model(&shell, &path, client.clone(), cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
    cx.run_until_parked();
    let begin = |s: &mut Shell, cx: &mut Context<Shell>| {
        s.ask.threads[&id]
            .field
            .update(cx, |f, cx| f.set_text("A draft", cx));
        s.review_ask_context(cx);
        assert!(s.ask.threads[&id].review.is_some());
    };
    shell.update(cx, |s, cx| {
        begin(s, cx);
        s.ask.threads[&id]
            .field
            .update(cx, |f, cx| f.set_text("New draft", cx));
        s.send_question(cx);
        prepare(s, cx);
        assert!(s.ask.threads[&id].review.is_none());
        assert!(s.ask.threads[&id].running.is_none());
        begin(s, cx);
        s.new_question(cx);
        assert!(s.ask.threads[&id].review.is_none());
        begin(s, cx);
        let other = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        assert!(
            s.route
                .workspace_mut()
                .swap_session(id, other, Mode::ReadOnlySnapshot)
                .is_ok()
        );
        prepare(s, cx);
        assert!(s.ask.threads[&id].review.is_none());
        begin(s, cx);
        store.update_app(|app| app.model.as_mut().unwrap().provider = ModelProvider::Anthropic);
        s.provider = crate::shell::provider_settings::ProviderSettings::new(Some(&store), cx);
        prepare(s, cx);
        assert!(s.ask.threads[&id].review.is_none());
        begin(s, cx);
    });
    wait_for_preview(cx);
    let other_path = path.with_file_name("second.rl");
    std::fs::copy(&path, &other_path).unwrap();
    let other = open_query(&shell, &other_path, cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Ask, cx);
        prepare(s, cx);
        assert!(s.ask.threads[&id].review.is_none());
        assert!(s.ask.threads[&other].review.is_none());
        s.persist.store = None;
    });
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert!(cx.debug_bounds("ask-preview").is_none());
    assert!(client.take_requests().is_empty());
    store.flush().unwrap();
}
