use super::*;

#[gpui::test]
fn ask_composer_reflows_and_expands_with_the_same_selection_and_sharing(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use gpui::ClipboardItem;
    const QUESTION: &str = "Which people work in the same office as Alice, excluding interns hired before 2020? List their names and start dates.";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        let switches = AiDataSwitches {
            sample_values: true,
            result_rows: true,
        };
        shell.update(cx, |s, cx| {
            s.change_preferences(id, |prefs| prefs.ai_data = switches, cx);
            s.set_panel_width(crate::shell::Side::Right, 290., cx);
            s.select_tab(DatabaseTab::Ask, cx);
        });
        cx.run_until_parked();
        let (field, focus) = focus_composer(&shell, id, cx);
        let empty = cx.debug_bounds("ask-composer").unwrap();
        cx.write_to_clipboard(ClipboardItem::new_string(QUESTION.into()));
        press(keys("cmd-v", "ctrl-v"), cx);
        press("shift-left shift-left", cx);
        let tab = cx.debug_bounds("ask-composer").unwrap();
        let verify = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, cx| {
                assert_eq!(sharing(s, id), Some(switches));
                assert_eq!(s.ask.threads[&id].field, field);
                assert_eq!(field.read(cx).text(), QUESTION);
            });
            let selected = cx.update(|window, cx| {
                field.update(cx, |input, cx| {
                    input.selected_text_range(false, window, cx).unwrap()
                })
            });
            assert!(selected.reversed);
            assert_eq!(selected.range, QUESTION.len() - 2..QUESTION.len());
        };
        verify(cx);
        press(keys("cmd-2", "ctrl-2"), cx);
        let rail_button = cx.debug_bounds("rail-ask").unwrap();
        cx.simulate_click(rail_button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        let rail = cx.debug_bounds("ask-composer").unwrap();
        let shortcut = cx.debug_bounds("ask-shortcut").unwrap();
        assert!(
            rail.size.height > tab.size.height && tab.size.height >= empty.size.height,
            "{empty:?} {tab:?} {rail:?}"
        );
        // The entire 117-character question fits without moving the caret.
        cx.update(|window, cx| {
            field.update(cx, |input, cx| {
                for offset in [0, QUESTION.len()] {
                    let bounds = input
                        .bounds_for_range(offset..offset, rail, window, cx)
                        .unwrap();
                    assert!(rail.contains(&bounds.center()));
                }
            })
        });
        assert!(rail.bottom() <= shortcut.top());
        assert!(
            cx.debug_bounds("right-panel")
                .unwrap()
                .contains(&shortcut.center())
        );
        verify(cx);

        let other_path = path.with_file_name("other.rl");
        std::fs::copy(&path, &other_path).unwrap();
        let other = open_query(&shell, &other_path, cx);
        shell.update(cx, |s, cx| {
            let other_field = &s.ask.threads[&other].field;
            assert!(other_field.read(cx).text().is_empty());
            other_field.update(cx, |input, cx| input.set_text("Other draft", cx));
            s.activate_database(id, cx);
        });
        cx.run_until_parked();
        verify(cx);
        cx.update(|window, cx| window.focus(&focus, cx));
        press("home down", cx);
        cx.update(|window, cx| {
            field.update(cx, |input, cx| {
                let selected = input.selected_text_range(false, window, cx).unwrap().range;
                assert!(selected.start > 0 && selected.start < QUESTION.len());
                let caret = input.bounds_for_range(selected, rail, window, cx).unwrap();
                assert!(caret.top() > rail.top() + px(crate::typography::BODY.line_height_px()));
            })
        });
        press("end shift-left shift-left", cx);
        // With no configured model the disabled Ask button is skipped.
        press("tab enter", cx);
        assert!(
            shell.read_with(cx, |s, _| s.route.is_showing(DatabaseTab::Ask)
                && !s.route.ask_open())
        );
        assert!(cx.update(|window, _| focus.is_focused(window)));
        verify(cx);
        cx.simulate_input("X");
        assert_eq!(
            field.read_with(cx, |input, _| input.text().to_owned()),
            format!("{}X", &QUESTION[..QUESTION.len() - 2])
        );
    }
}

#[gpui::test]
fn ask_composer_sends_only_on_the_scoped_shortcut_after_composition(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use crate::typography::BODY;
    use gpui::ClipboardItem;
    use relatitor_core::model::{Message, RecordedRequest};
    use relatitor_core::shell::ResultSlot;

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
        let store = configure_model(&shell, &path, client.clone(), cx);
        shell.update(cx, |s, cx| {
            s.open_in_query(id, "RETURN 42".into(), Default::default(), cx);
            s.route.toggle_ask();
        });
        cx.run_until_parked();
        let (field, _) = focus_composer(&shell, id, cx);
        let empty = cx.debug_bounds("ask-composer").unwrap();
        let shortcut = crate::shell::registry()
            .get("ask.send")
            .unwrap()
            .primary_shortcut()
            .unwrap();
        assert_eq!(shortcut.keys, keys("cmd-enter", "ctrl-enter"));
        assert!(cx.debug_bounds("ask-shortcut").is_some());
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.ask.threads[&id].ready_text(cx), None)
        });
        let snippet = "MATCH (p:Person)\nRETURN p.name\n".repeat(15);
        cx.write_to_clipboard(ClipboardItem::new_string(snippet.clone()));
        press(keys("cmd-v", "ctrl-v"), cx);
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.ask.threads[&id].ready_text(cx), Some(snippet.trim()))
        });
        let full = cx.debug_bounds("ask-composer").unwrap();
        assert_eq!(
            full.size.height,
            empty.size.height + px(5. * BODY.line_height_px())
        );
        let cursor = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.simulate_next_frame(cx));
            cx.update(|window, cx| {
                field.update(cx, |input, cx| {
                    let range = input.selected_text_range(false, window, cx).unwrap().range;
                    let caret = input
                        .bounds_for_range(range.clone(), full, window, cx)
                        .unwrap();
                    assert!(full.contains(&caret.center()), "{caret:?} outside {full:?}");
                    range.start
                })
            })
        };
        assert_eq!(cursor(cx), snippet.len());
        press("home", cx);
        assert_eq!(cursor(cx), 0);
        press("down", cx);
        assert_eq!(cursor(cx), "MATCH (p:Person)\n".len());
        press("up", cx);
        assert_eq!(cursor(cx), 0);
        press("end enter", cx);
        assert_eq!(cursor(cx), snippet.len() + 1);
        cx.update(|window, cx| {
            field.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(None, "ni", None, window, cx);
            })
        });
        cx.run_until_parked();
        press("enter", cx);
        press(shortcut.keys, cx);
        assert!(field.read_with(cx, |input, _| input.composing()));
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.ask.threads[&id].ready_text(cx), None)
        });
        assert!(shell.read_with(cx, |s, _| s.ask.threads[&id].questions.is_empty()));
        assert!(client.take_requests().is_empty());
        cx.update(|window, cx| {
            field.update(cx, |input, cx| {
                input.replace_text_in_range(None, "你", window, cx);
            })
        });
        cx.run_until_parked();
        let expected = format!("{snippet}\n你");
        field.read_with(cx, |input, _| assert_eq!(input.text(), expected));
        press(shortcut.keys, cx);
        wait_for_answer(&shell, id, cx);
        let requests = client.take_requests();
        let [RecordedRequest::Prompt(prompt)] = requests.as_slice() else {
            panic!("expected one model request, got {}", requests.len())
        };
        assert!(
            matches!(prompt.messages.as_slice(), [Message::User(msg)] if msg.ends_with(&expected))
        );
        shell.update(cx, |s, cx| {
            assert_eq!(s.ask.threads[&id].questions, [expected]);
            assert!(field.read(cx).text().is_empty());
            assert!(matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Empty
            ));
            s.persist.store = None;
        });
        store.flush().unwrap();
    }
}

#[gpui::test]
fn ask_composer_keeps_the_answer_and_unsent_follow_up_in_tab_and_rail(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::model::Message;

    const FIRST: &str = "How many people?";
    const NEXT: &str = "Where do they work?";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for rail in [false, true] {
            let Some((_temp, path)) = basic_copy() else {
                return;
            };
            let mut app = cx.new_app();
            let (shell, cx) = open(&mut app, theme);
            let id = open_query(&shell, &path, cx);
            let (client, requests) = mpsc::channel();
            let store = configure_model(&shell, &path, Arc::new(Delayed(client)), cx);
            shell.update(cx, |s, cx| {
                if rail {
                    s.route.toggle_ask();
                    cx.notify();
                } else {
                    s.select_tab(DatabaseTab::Ask, cx);
                }
            });
            cx.run_until_parked();
            let (field, focus) = focus_composer(&shell, id, cx);
            cx.simulate_input("How many");
            press("shift-tab enter", cx);
            wait_for_preview(cx);
            cx.update(|window, cx| window.focus(&focus, cx));
            cx.simulate_input(" people?");
            cx.run_until_parked();
            assert!(cx.debug_bounds("ask-preview").is_none());
            assert!(shell.read_with(cx, |s, _| s.ask.threads[&id].review.is_none()));
            assert!(requests.try_recv().is_err());

            let pending = send_and_hold(&requests, cx);
            assert!(
                matches!(pending.prompt.messages.as_slice(), [Message::User(text)] if text.ends_with(FIRST))
            );
            cx.simulate_input(NEXT);
            cx.run_until_parked();
            assert!(!pending.cancel.is_cancelled());
            pending.reply.send(COUNT).unwrap();
            wait_for_answer(&shell, id, cx);
            shell.read_with(cx, |s, cx| {
                let thread = &s.ask.threads[&id];
                assert_eq!(thread.questions, [FIRST]);
                let Ok(Outcome::Rows(rows)) = &thread.answer.as_ref().unwrap().outcome else {
                    panic!("expected the first answer")
                };
                assert_eq!(rows.rows, [[Value::Integer(30)]]);
                assert_eq!(thread.field, field);
                assert_eq!(field.read(cx).text(), NEXT);
            });

            // Verify the follow-up would use the answered thread without sending it.
            press("shift-tab enter", cx);
            wait_for_preview(cx);
            shell.update(cx, |s, cx| {
                let thread = &s.ask.threads[&id];
                let request = thread
                    .review
                    .as_ref()
                    .unwrap()
                    .preview()
                    .request()
                    .unwrap()
                    .unwrap();
                assert_eq!(request.exchanges, 1);
                assert!(request.thread.contains(FIRST));
                assert_eq!(request.question, NEXT);
                assert_eq!(field.read(cx).text(), NEXT);
                assert!(thread.running.is_none());
                s.persist.store = None;
            });
            assert!(requests.try_recv().is_err());
            store.flush().unwrap();
        }
    }
}
