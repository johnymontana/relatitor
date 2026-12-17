mod explain_failure;

use gpui::{TestAppContext, VisualTestContext, px, size};
use relatitor_core::model::{RecordedClient, RecordedReply};
use relatitor_core::result::Value;
use relatitor_core::settings::{ModelProvider, SecretKey, SecretValue, ThemeChoice};
use relatitor_core::shell::ShellLayout;
use std::time::Instant;

use super::super::query::tests::{basic_copy, open_query};
use super::*;
use crate::shell::SurfacePolicy;
use crate::{theme, ui};

const MISS: &str = r#"{"statement":"MATCH (p:Persson) RETURN count(p) AS people","params":{}}"#;
const COUNT: &str = r#"{"statement":"MATCH (p:Person) RETURN count(p) AS people","params":{}}"#;
const WRITE: &str = r#"{"statement":"CREATE (:Person {name: $name})","params":{"name":"Ada"}}"#;
const GRAPH: &str = r#"{"statement":"MATCH (p:Person) RETURN p LIMIT $n","params":{"n":2}}"#;

fn model() -> ModelChoice {
    ModelChoice {
        provider: ModelProvider::OpenAi,
        model: "recorded".into(),
    }
}

fn open(cx: &mut TestAppContext, theme: ThemeChoice) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(theme, cx);
        ui::init(cx);
        let service = AppSecrets::memory();
        service
            .secrets
            .set(
                SecretKey::ApiKey(model().provider),
                &SecretValue::new("sk-recorded"),
            )
            .unwrap();
        cx.set_global(service);
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    (shell, cx)
}

fn turn(
    shell: &Entity<Shell>,
    id: DatabaseId,
    question: &str,
    client: Arc<RecordedClient>,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        s.ask.threads[&id]
            .field
            .update(cx, |f, cx| f.set_text(question, cx));
        s.start_question(model(), client, cx);
        assert!(s.ask.threads[&id].running.is_some());
    });
    wait_for_answer(shell, id, cx);
}

fn wait_for_answer(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    let start = Instant::now();
    while shell.read_with(cx, |s, _| s.ask.threads[&id].running.is_some()) {
        assert!(start.elapsed() < Duration::from_secs(30));
        cx.executor().advance_clock(Duration::from_millis(30));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.run_until_parked();
}

#[gpui::test]
fn repair_then_follow_up_in_the_panel_and_hold_writes_for_approval(cx: &mut TestAppContext) {
    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
    cx.run_until_parked();
    let client = Arc::new(RecordedClient::new(
        [MISS, COUNT, WRITE, COUNT].map(RecordedReply::text),
    ));
    turn(&shell, id, "How many people?", client.clone(), cx);
    shell.update(cx, |s, cx| {
        let thread = &s.ask.threads[&id];
        let answer = thread.answer.as_ref().unwrap();
        assert_eq!(answer.trace.attempts.len(), 2);
        let Ok(Outcome::Rows(rows)) = &answer.outcome else {
            panic!("expected rows")
        };
        assert_eq!(rows.rows, [[Value::Integer(30)]]);
        assert_eq!(view::rows_shown(rows.rows.len()), "1 row shown");
        assert!(thread.table.is_some());
        let draft = answer.trace.final_draft().unwrap().clone();
        let earlier = view::diagnostic(&answer.trace, 0);
        assert!(earlier.starts_with("Draft 1\nMATCH (p:Persson)"));
        assert!(!earlier.contains(&draft.statement));
        let checked = view::diagnostic(&answer.trace, 1);
        assert!(checked.starts_with("EXPLAIN"));
        assert!(!checked.contains(&draft.statement));
        use relatitor_core::session::Namespace;
        s.set_query_namespace(id, Namespace::System, cx);
        s.open_ask_in_query(id, cx);
        assert_eq!(s.ask_guardrails(id).namespace, Namespace::Data);
        assert_eq!(
            s.query.get(id).unwrap().editor.read(cx).text(),
            draft.statement
        );
        s.route.toggle_ask();
        cx.notify();
    });
    cx.run_until_parked();
    turn(&shell, id, "Add Ada", client.clone(), cx);
    shell.read_with(cx, |s, _| {
        let thread = &s.ask.threads[&id];
        assert_eq!(thread.questions.len(), 2);
        let answer = thread.answer.as_ref().unwrap();
        assert!(matches!(answer.outcome, Ok(Outcome::NeedsApproval)));
        assert!(answer.trace.run_time.is_none());
        assert!(thread.table.is_none());
    });
    assert!(cx.debug_bounds("ask-approval").is_some());
    turn(&shell, id, "Count again", client, cx);
    shell.update(cx, |s, cx| {
        let answer = s.ask.threads[&id].answer.as_ref().unwrap();
        let Ok(Outcome::Rows(rows)) = &answer.outcome else {
            panic!("expected rows")
        };
        assert_eq!(rows.rows, [[Value::Integer(30)]]);
        assert_eq!(answer.trace.attempts.len(), 1);
        let draft = answer.trace.final_draft().unwrap();
        let checked = view::diagnostic(&answer.trace, 0);
        assert!(checked.starts_with("EXPLAIN"));
        assert!(!checked.contains(&draft.statement));
        s.new_question(cx);
        assert!(s.ask.threads[&id].questions.is_empty());
        assert!(s.ask.threads[&id].answer.is_none());
    });
}

#[gpui::test]
fn skipped_draft_explains_the_retry_and_discloses_diagnostics_on_request(cx: &mut TestAppContext) {
    const INLINE: &str = r#"{"statement":"RETURN 'Climate' AS section","params":{}}"#;
    const REPAIRED: &str =
        r#"{"statement":"RETURN $section AS section","params":{"section":"Climate"}}"#;
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open(&mut app, theme);
        cx.simulate_resize(size(px(1280.), px(1200.)));
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
        cx.run_until_parked();
        let client = Arc::new(RecordedClient::new(
            [INLINE, REPAIRED, COUNT].map(RecordedReply::text),
        ));
        turn(&shell, id, "Show Climate", client.clone(), cx);
        shell.update(cx, |s, cx| {
            let thread = s.ask.threads.get_mut(&id).unwrap();
            let answer = thread.answer.as_ref().unwrap();
            assert!(matches!(answer.outcome, Ok(Outcome::Rows(_))));
            assert_eq!(answer.trace.attempts[0].reply, INLINE);
            let detail = view::diagnostic(&answer.trace, 0);
            assert!(detail.contains("RETURN 'Climate' AS section"));
            assert!(detail.contains("parameter"));
            assert!(detail.contains("automatically in Draft 2"));
            assert!(!detail.contains("Pass data values"));
            assert!(!detail.contains("params"));
            thread.expanded = Some(1);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-raw-response").is_none());
        for visible in [true, false, true] {
            let toggle = cx.debug_bounds("ask-toggle-diagnostics").unwrap();
            cx.simulate_click(toggle.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("ask-raw-response").is_some(), visible);
        }
        turn(&shell, id, "Count people", client, cx);
        assert!(!shell.read_with(cx, |s, _| s.ask.threads[&id].show_diagnostics));
    }
}

#[gpui::test]
fn the_ask_graph_is_independent_and_a_sharing_change_cancels_the_turn(cx: &mut TestAppContext) {
    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Light);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
    cx.run_until_parked();
    let client = Arc::new(RecordedClient::new([RecordedReply::text(GRAPH)]));
    turn(&shell, id, "Show two people", client.clone(), cx);
    shell.update(cx, |s, cx| {
        let db = s.workspace().get(id).unwrap();
        assert_eq!(db.graph(DatabaseTab::Ask).unwrap().nodes().len(), 2);
        assert!(db.graph(DatabaseTab::Query).unwrap().nodes().is_empty());
        s.ask.threads[&id]
            .field
            .update(cx, |f, cx| f.set_text("Next", cx));
        s.start_question(model(), client.clone(), cx);
        s.change_preferences(id, |prefs| prefs.ai_data.sample_values = true, cx);
        assert!(!s.poll_ask(id, cx));
        assert!(s.ask.threads[&id].running.is_none());
        assert_eq!(client.take_requests().len(), 1);
        let other = relatitor_core::session::Session::open_snapshot(
            &relatitor_core::engine::RelateEngine,
            &relatitor_core::session::Location::path(&path),
        )
        .unwrap();
        assert!(
            s.route
                .workspace_mut()
                .swap_session(id, other, relatitor_core::shell::Mode::ReadOnlySnapshot)
                .is_ok()
        );
        prepare(s, cx);
        assert!(s.ask.threads[&id].questions.is_empty());
        assert!(s.ask.threads[&id].notice.is_some());
        s.close_database(id, cx);
        assert!(!s.ask.threads.contains_key(&id));
    });
}

#[test]
fn sharing_words_name_only_enabled_options() {
    for sample_values in [false, true] {
        for result_rows in [false, true] {
            let words = view::disclosure(AiDataSwitches {
                sample_values,
                result_rows,
            });
            assert_eq!(words.contains("sample property values"), sample_values);
            assert_eq!(words.contains("result rows"), result_rows);
        }
    }
}

#[gpui::test]
fn revoking_sharing_also_reaches_an_open_alias_of_the_same_store(cx: &mut TestAppContext) {
    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let via = path.parent().unwrap().join("via");
    std::fs::create_dir(&via).unwrap();
    let alias = via.join("..").join("basic.rl");
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    let first = open_query(&shell, &path, cx);
    let second = open_query(&shell, &alias, cx);
    assert_ne!(first, second);
    shell.update(cx, |s, cx| {
        let both = AiDataSwitches {
            sample_values: true,
            result_rows: true,
        };
        for id in [first, second] {
            s.change_preferences(id, |p| p.ai_data = both, cx);
            assert_eq!(sharing(s, id), Some(both));
        }
        s.change_preferences(second, |p| p.ai_data.sample_values = false, cx);
        assert_eq!(
            sharing(s, first),
            Some(AiDataSwitches {
                sample_values: false,
                result_rows: true
            })
        );
        s.change_preferences(first, |p| p.ai_data.result_rows = false, cx);
        assert_eq!(sharing(s, second), Some(AiDataSwitches::default()));
        // A later opt-in must not grant permission in another open tab.
        s.change_preferences(second, |p| p.ai_data = both, cx);
        assert_eq!(sharing(s, first), Some(AiDataSwitches::default()));
        s.route
            .workspace_mut()
            .get_mut(first)
            .unwrap()
            .set_preferences(PreferencesState::Loading);
        s.change_preferences(second, |p| p.ai_data.result_rows = false, cx);
        assert_eq!(sharing(s, first), Some(AiDataSwitches::default()));
    });
}

#[gpui::test]
fn changing_the_provider_cancels_before_a_model_request(cx: &mut TestAppContext) {
    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
    cx.run_until_parked();
    let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
    shell.update(cx, |s, cx| {
        let store = relatitor_core::settings::SettingsStore::at(path.parent().unwrap());
        store.update_app(|app| app.model = Some(model()));
        s.persist.store = Some(store.clone());
        s.ask.threads[&id]
            .field
            .update(cx, |f, cx| f.set_text("Count", cx));
        s.start_question(model(), client.clone(), cx);
        store.update_app(|app| {
            app.model = Some(ModelChoice {
                provider: ModelProvider::Anthropic,
                model: "other".into(),
            })
        });
        assert!(!s.poll_ask(id, cx));
        assert!(client.take_requests().is_empty());
        assert!(s.ask.threads[&id].running.is_none());
        s.persist.store = None;
        store.flush().unwrap();
    });
}

#[gpui::test]
fn review_stages_an_ask_write_before_the_separate_commit(cx: &mut TestAppContext) {
    use gpui::Modifiers;
    use relatitor_core::{
        catalog::Count,
        session::{Params, RunOptions},
    };
    fn click(selector: &'static str, cx: &mut VisualTestContext) {
        let at = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} should be visible"))
            .center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }
    fn poll(cx: &mut VisualTestContext, mut done: impl FnMut(&mut VisualTestContext) -> bool) {
        let start = Instant::now();
        while !done(cx) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "review did not complete"
            );
            cx.executor().advance_clock(Duration::from_millis(30));
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open(&mut app, choice);
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
        cx.run_until_parked();
        turn(
            &shell,
            id,
            "Add Ada",
            Arc::new(RecordedClient::new([RecordedReply::text(WRITE)])),
            cx,
        );
        click("ask-approve", cx);
        poll(cx, |cx| {
            shell.read_with(cx, |s, _| s.edits.validation(id).is_some())
        });
        assert!(cx.debug_bounds("review-commit").is_some());
        assert!(cx.debug_bounds("review-remove-0").is_some());
        let count = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, _| {
                s.workspace()
                    .get(id)
                    .unwrap()
                    .session()
                    .unwrap()
                    .run(
                        "MATCH (n:Person) RETURN count(n)",
                        Params::new(),
                        RunOptions::default(),
                    )
                    .wait()
                    .unwrap()
                    .rows
            })
        };
        assert_eq!(count(cx), [[Value::Integer(30)]]);
        click("review-copy", cx);
        let script = cx.read_from_clipboard().unwrap().text().unwrap();
        assert!(
            script.contains("CREATE") && script.contains("Ada") && script.contains("Parameters")
        );
        click("review-commit", cx);
        poll(cx, |cx| shell.read_with(cx, |s, _| !s.edits.busy(id)));
        assert_eq!(count(cx), [[Value::Integer(31)]]);
        assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
        poll(cx, |cx| {
            shell.read_with(cx, |s, _| {
                let db = s.workspace().get(id).unwrap();
                db.catalog().is_loaded()
                    && db
                        .catalog()
                        .catalog()
                        .unwrap()
                        .label("Person")
                        .unwrap()
                        .count
                        == Count::Known(31)
            })
        });
        shell.update(cx, |s, cx| s.close_database(id, cx));
        poll(cx, |cx| {
            shell.read_with(cx, |s, _| s.workspace().is_empty())
        });
    }
}

#[gpui::test]
fn compact_ask_rail_keeps_a_row_below_the_graph_and_export_actions(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| {
            s.select_tab(DatabaseTab::Overview, cx);
            s.set_panel_width(crate::shell::Side::Right, 220., cx);
            s.route.toggle_ask();
            cx.notify();
        });
        cx.simulate_resize(size(px(968.), px(584.)));
        cx.run_until_parked();
        turn(
            &shell,
            id,
            "Show two people",
            Arc::new(RecordedClient::new([RecordedReply::text(GRAPH)])),
            cx,
        );
        let panel = cx.debug_bounds("right-panel").unwrap();
        let graph = cx.debug_bounds("ask-switch-view").unwrap();
        let json = cx.debug_bounds("table-json-control").unwrap();
        let row = cx.debug_bounds("cell-0-0").unwrap();
        assert!(graph.bottom() < json.top() && json.bottom() < row.top());
        assert!(row.bottom() <= panel.bottom(), "{row:?} outside {panel:?}");
        assert!(shell.read_with(
            cx,
            |s, _| s.ask.threads[&id].controls_scroll.bounds().size.height > px(80.)
        ));
    }
}

#[gpui::test]
fn graph_switch_stays_above_the_result_when_the_draft_overflows(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open(&mut app, theme);
        let id = open_query(&shell, &path, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
        cx.simulate_resize(size(px(1172.), px(762.)));
        cx.run_until_parked();
        turn(
            &shell,
            id,
            "Show two people",
            Arc::new(RecordedClient::new([RecordedReply::text(GRAPH)])),
            cx,
        );
        shell.update(cx, |s, cx| {
            let thread = s.ask.threads.get_mut(&id).unwrap();
            thread.expanded = Some(0);
            thread
                .questions
                .push("A long follow-up question. ".repeat(100));
            cx.notify();
        });
        cx.run_until_parked();
        let scroll = shell.read_with(cx, |s, _| s.ask.threads[&id].controls_scroll.clone());
        assert!(scroll.max_offset().y > px(0.));
        for graph in [true, false] {
            let switch = cx.debug_bounds("ask-switch-view").unwrap();
            let bar = cx.debug_bounds("ask-answer-toolbar").unwrap();
            assert!(bar.top() >= scroll.bounds().bottom());
            assert!(bar.bottom() <= cx.debug_bounds("ask-body").unwrap().bottom());
            assert!(bar.contains(&switch.center()));
            cx.simulate_click(switch.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            assert_eq!(shell.read_with(cx, |s, _| s.ask.showing_graph(id)), graph);
        }
        assert!(cx.debug_bounds("result-table").is_some());
    }
}

#[gpui::test]
fn long_database_names_leave_room_for_the_rail_chevron(cx: &mut TestAppContext) {
    use relatitor_core::shell::DatabaseRef;
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
        shell.update(cx, |s, cx| {
            s.route.workspace_mut().begin_open(DatabaseRef::from_path(
                "/data/simon-willison-2.0-bolt-extracted-with-a-very-long-suffix.rl",
            ));
            s.route.show_database();
            s.route.toggle_ask();
            cx.notify();
        });
        cx.run_until_parked();
        let panel = cx.debug_bounds("right-panel").unwrap();
        let target = cx.debug_bounds("ask-target-0").unwrap();
        let label = cx.debug_bounds("ask-target-label-0").unwrap();
        let chevron = cx.debug_bounds("ask-target-chevron").unwrap();
        assert!(panel.left() < target.left() && panel.right() > target.right());
        assert!(label.left() >= target.left() + px(10.));
        assert!(label.right() + px(6.) <= chevron.left());
        assert!(chevron.right() + px(10.) <= target.right());
        for _ in 0..30 {
            if cx.debug_bounds("ask-target-full-0").is_some() {
                break;
            }
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("ask-target-full-0").is_some());
        cx.simulate_click(chevron.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(shell.read_with(cx, |s, _| s.ask.picking));
    }
}

#[test]
fn answer_summary_counts_rows_in_the_tab_and_panel() {
    for (count, expected) in [
        (0, "0 rows shown"),
        (1, "1 row shown"),
        (2, "2 rows shown"),
        (1000, "1,000 rows shown"),
    ] {
        assert_eq!(view::rows_shown(count), expected);
    }
}

#[gpui::test]
fn ask_composer_reflows_and_expands_with_the_same_selection_and_sharing(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use gpui::{ClipboardItem, EntityInputHandler, Focusable};
    const QUESTION: &str = "Which people work in the same office as Alice, excluding interns hired before 2020? List their names and start dates.";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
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
        let field = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
        let focus = field.read_with(cx, |input, cx| input.focus_handle(cx));
        cx.update(|window, cx| window.focus(&focus, cx));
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
    use gpui::{ClipboardItem, EntityInputHandler, Focusable};
    use relatitor_core::model::{Message, RecordedRequest};
    use relatitor_core::settings::SettingsStore;
    use relatitor_core::shell::ResultSlot;

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
        let store = SettingsStore::at(path.parent().unwrap());
        store.update_app(|app| app.model = Some(model()));
        shell.update(cx, |s, cx| {
            s.persist.store = Some(store.clone());
            s.ask.client = Some(client.clone());
            s.open_in_query(id, "RETURN 42".into(), Default::default(), cx);
            s.route.toggle_ask();
        });
        cx.run_until_parked();
        let field = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
        let focus = field.read_with(cx, |input, cx| input.focus_handle(cx));
        cx.update(|window, cx| window.focus(&focus, cx));
        let empty = cx.debug_bounds("ask-composer").unwrap();
        let shortcut = crate::shell::registry()
            .get("ask.send")
            .unwrap()
            .primary_shortcut()
            .unwrap();
        assert_eq!(shortcut.keys, keys("cmd-enter", "ctrl-enter"));
        assert!(cx.debug_bounds("ask-shortcut").is_some());
        let snippet = "MATCH (p:Person)\nRETURN p.name\n".repeat(15);
        cx.write_to_clipboard(ClipboardItem::new_string(snippet.clone()));
        press(keys("cmd-v", "ctrl-v"), cx);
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

fn wait_for_preview(cx: &mut VisualTestContext) {
    let start = Instant::now();
    while cx.debug_bounds("ask-preview-question").is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "missing local preview"
        );
        cx.executor().advance_clock(Duration::from_millis(30));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[gpui::test]
fn ask_preview_keyboard_in_tab_and_rail_keeps_the_draft_and_sends_only_on_request(
    cx: &mut TestAppContext,
) {
    use crate::shell::tests::press;
    use gpui::Focusable;
    use relatitor_core::model::RecordedRequest;
    use relatitor_core::settings::SettingsStore;

    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
        let id = open_query(&shell, &path, cx);
        let store = SettingsStore::at(path.parent().unwrap());
        store.update_app(|app| app.model = Some(model()));
        let client = Arc::new(RecordedClient::new([RecordedReply::text(WRITE)]));
        shell.update(cx, |s, cx| {
            s.persist.store = Some(store.clone());
            s.ask.client = Some(client.clone());
            s.select_tab(DatabaseTab::Ask, cx);
        });
        cx.run_until_parked();
        let field = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
        let focus = field.read_with(cx, |input, cx| input.focus_handle(cx));
        cx.update(|window, cx| window.focus(&focus, cx));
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
            let request = review.preview.request().unwrap().unwrap();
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
    use relatitor_core::settings::SettingsStore;
    use relatitor_core::shell::Mode;

    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    let id = open_query(&shell, &path, cx);
    let store = SettingsStore::at(path.parent().unwrap());
    store.update_app(|app| app.model = Some(model()));
    let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
    shell.update(cx, |s, cx| {
        s.persist.store = Some(store.clone());
        s.ask.client = Some(client.clone());
        s.select_tab(DatabaseTab::Ask, cx);
    });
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

#[gpui::test]
fn ask_readiness_keyboard_returns_to_the_draft_in_tab_and_rail(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use gpui::Focusable;
    use relatitor_core::settings::SettingsStore;
    use relatitor_core::shell::Scope;

    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
        cx.simulate_accessibility_activation();
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([]));
        let store = SettingsStore::at(path.parent().unwrap());
        shell.update(cx, |s, cx| {
            s.persist.store = Some(store.clone());
            s.ask.client = Some(client.clone());
            s.select_tab(DatabaseTab::Ask, cx);
            s.prepare_provider(cx);
            assert_eq!(s.provider.readiness(id, None), AskReadiness::Checking);
        });
        cx.run_until_parked();
        let field = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
        let focus = field.read_with(cx, |f, cx| f.focus_handle(cx));
        cx.update(|w, cx| w.focus(&focus, cx));
        cx.simulate_input("Which people work together?");
        for rail in [false, true] {
            if rail {
                shell.update(cx, |s, cx| {
                    s.select_tab(DatabaseTab::Query, cx);
                    s.route.toggle_ask();
                });
                cx.run_until_parked();
                cx.update(|w, cx| w.focus(&focus, cx));
            }
            let view = tree(cx);
            assert!(view.contains("OpenAI · No model selected."));
            assert!(view.contains("Choose model"));
            assert!(!view.contains("API key") && !view.contains("Replace key"));
            assert!(!view.contains("sk-recorded"));
            press(keys("cmd-enter", "ctrl-enter"), cx);
            press("shift-tab shift-tab enter", cx);
            assert_eq!(focused_label(cx), "Enter a model ID");
            let bounds = cx.debug_bounds("provider-model").unwrap();
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
            assert!(!tree(cx).contains("sk-recorded"));
            if rail {
                cx.simulate_input("recorded");
                press("tab enter", cx);
                assert_eq!(store.load_app().model, Some(model()));
            }
            press("tab enter", cx);
            assert!(cx.update(|w, _| focus.is_focused(w)));
            shell.read_with(cx, |s, cx| {
                assert_eq!(s.route.scope(), Scope::Database);
                assert_eq!(s.route.ask_open(), rail);
                assert_eq!(s.route.is_showing(DatabaseTab::Ask), !rail);
                assert_eq!(field.read(cx).text(), "Which people work together?");
                assert!(s.ask.threads[&id].running.is_none());
            });
            assert!(client.take_requests().is_empty());
        }
        assert!(tree(cx).contains("OpenAI · recorded"));

        // An external key removal is noticed when the rail changes targets.
        let other = path.with_file_name("second.rl");
        std::fs::copy(&path, &other).unwrap();
        cx.update(|_, cx| {
            cx.global::<AppSecrets>()
                .secrets
                .delete(SecretKey::ApiKey(model().provider))
                .unwrap()
        });
        let second = open_query(&shell, &other, cx);
        assert!(tree(cx).contains("Add API key"));
        let other_field = shell.read_with(cx, |s, _| s.ask.threads[&second].field.clone());
        cx.update(|w, cx| w.focus(&other_field.focus_handle(cx), cx));
        cx.simulate_input("Another draft");
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert_eq!(
            other_field.read_with(cx, |f, _| f.text().to_owned()),
            "Another draft"
        );
        press("shift-tab shift-tab shift-tab enter", cx);
        assert_eq!(focused_label(cx), "Enter API key");
        let bounds = cx.debug_bounds("provider-key").unwrap();
        assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
        cx.simulate_input("sk-hidden-draft");
        cx.run_until_parked();
        assert!(!tree(cx).contains("sk-hidden-draft"));
        let button = cx.debug_bounds("providers-1").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(tree(cx).contains("Anthropic · No API key saved."));
        assert!(shell.read_with(cx, |s, _| choice(s).is_none()));
        // Returning also works if the user closed the rail while in Settings.
        cx.dispatch_action(crate::shell::ToggleAsk);
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-composer").is_none());
        let input = cx.debug_bounds("provider-model").unwrap();
        cx.simulate_click(input.center(), gpui::Modifiers::none());
        press("tab enter", cx);
        assert!(cx.update(|w, cx| other_field.focus_handle(cx).is_focused(w)));
        assert!(tree(cx).contains("Another draft"));
        assert!(client.take_requests().is_empty());
        shell.update(cx, |s, _| s.persist.store = None);
        store.flush().unwrap();
    }
}

#[gpui::test]
fn ask_readiness_unavailable_retries_locally_without_sending(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use gpui::Focusable;
    use relatitor_core::settings::{Secrets, SecretsError, SettingsStore};

    struct Locked;
    impl Secrets for Locked {
        fn get(&self, _: SecretKey) -> Result<Option<SecretValue>, SecretsError> {
            Err(SecretsError::Unavailable("sensitive detail".into()))
        }
        fn set(&self, _: SecretKey, _: &SecretValue) -> Result<(), SecretsError> {
            panic!("setup must not write a key")
        }
        fn delete(&self, _: SecretKey) -> Result<(), SecretsError> {
            panic!("setup must not remove a key")
        }
    }

    let Some((_temp, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open(cx, ThemeChoice::Dark);
    cx.simulate_accessibility_activation();
    let service = cx.update(|_, cx| {
        cx.bind_keys(crate::shell::key_bindings());
        let service = cx.global::<AppSecrets>().clone();
        cx.set_global(AppSecrets {
            secrets: Arc::new(Locked),
            memory: true,
        });
        service
    });
    let id = open_query(&shell, &path, cx);
    let client = Arc::new(RecordedClient::new([]));
    let store = SettingsStore::at(path.parent().unwrap());
    store.update_app(|app| app.model = Some(model()));
    shell.update(cx, |s, cx| {
        s.persist.store = Some(store.clone());
        s.ask.client = Some(client.clone());
        s.select_tab(DatabaseTab::Ask, cx);
    });
    cx.run_until_parked();
    let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    assert!(tree.contains("Keychain unavailable") && tree.contains("Retry"));
    assert!(!tree.contains("sensitive detail") && !tree.contains("Add API key"));
    let draft = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
    cx.update(|w, cx| {
        w.focus(&draft.focus_handle(cx), cx);
        cx.set_global(service);
    });
    cx.simulate_input("Keep this question");
    press(keys("cmd-enter", "ctrl-enter"), cx);
    assert!(client.take_requests().is_empty());
    assert_eq!(
        draft.read_with(cx, |f, _| f.text().to_owned()),
        "Keep this question"
    );
    // Local review is available even while the keychain is locked.
    press("shift-tab shift-tab shift-tab enter", cx);
    assert!(
        cx.update(|w, _| w.debug_a11y_tree_json().unwrap())
            .contains("OpenAI · recorded")
    );
    assert!(client.take_requests().is_empty());
    shell.update(cx, |s, _| s.persist.store = None);
    store.flush().unwrap();
}

#[gpui::test]
fn schema_starters_follow_the_database_and_edit_without_sending(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use relatitor_core::catalog::CatalogState;
    use relatitor_core::settings::SettingsStore;

    const JOBS: &str = "How many people work at each company?";
    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.update(|_, cx| cx.bind_keys(crate::shell::key_bindings()));
        cx.simulate_accessibility_activation();
        let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
        shell.update(cx, |s, _| s.ask.client = Some(client.clone()));
        let show = |path: &std::path::Path, cx: &mut VisualTestContext| {
            let id = open_query(&shell, path, cx);
            let start = Instant::now();
            while !shell.read_with(cx, |s, cx| {
                s.overview.get(id).is_some_and(|tab| !tab.is_busy(cx))
                    && s.workspace().get(id).unwrap().catalog().is_loaded()
            }) {
                assert!(start.elapsed() < Duration::from_secs(30));
                cx.executor().advance_clock(Duration::from_millis(30));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
            shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
            cx.run_until_parked();
            id
        };
        let id = show(&path, cx);
        let field = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
        let focus = field.read_with(cx, |input, cx| input.focus_handle(cx));
        cx.update(|w, cx| w.focus(&focus, cx));
        assert!(tree(cx).contains(JOBS));
        assert!(!tree(cx).contains("WORKS_AT"));
        cx.simulate_input("Keep this 🔎");
        press(keys("cmd-a", "ctrl-a"), cx);
        // No model selected. Tab past both sharing switches to the disclosure.
        press("tab tab tab", cx);
        assert_eq!(focused_label(cx), "Show relevant schema");
        press("enter", cx);
        assert!(tree(cx).contains("Person — WORKS_AT → Company"));
        let body = cx.debug_bounds("ask-body").unwrap();
        for key in ["ask-starter-0", "ask-starter-1", "ask-starter-2"] {
            let bounds = cx.debug_bounds(key).unwrap();
            assert!(bounds.left() >= body.left() && bounds.right() <= body.right());
            assert!(bounds.top() >= body.top() && bounds.bottom() <= body.bottom());
        }
        assert!(cx.debug_bounds("ask-starter-3").is_none());
        press("tab", cx);
        assert_eq!(focused_label(cx), JOBS);
        press("enter", cx);
        assert!(cx.update(|w, _| focus.is_focused(w)));
        field.read_with(cx, |f, _| {
            assert_eq!(f.text(), format!("Keep this 🔎\n{JOBS}"))
        });
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(client.take_requests().is_empty());
        press(keys("cmd-z", "ctrl-z"), cx);
        field.read_with(cx, |f, _| assert_eq!(f.text(), "Keep this 🔎"));

        // The synthesized schema would combine these two links into Person → Company.
        let other = path.with_file_name("unrelated.rl");
        {
            let db = relate::Database::open(other.to_str().unwrap()).unwrap();
            db.connect()
                .unwrap()
                .query("CREATE (:Person)-[:WORKS_AT]->(:Lab), (:Artist)-[:WORKS_AT]->(:Company)")
                .unwrap();
            db.checkpoint().unwrap();
        }
        let store = SettingsStore::at(path.parent().unwrap());
        store.update_app(|app| app.model = Some(model()));
        shell.update(cx, |s, _| s.persist.store = Some(store.clone()));
        let second = show(&other, cx);
        assert!(!tree(cx).contains(JOBS));
        assert!(tree(cx).contains("How many nodes have the label `Artist`?"));
        assert!(!tree(cx).contains("Keep this"));
        assert!(tree(cx).contains("Show relevant schema"));
        shell.update(cx, |s, cx| {
            s.route
                .workspace_mut()
                .get_mut(second)
                .unwrap()
                .set_catalog(CatalogState::NotRead);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-starter-0").is_none());

        shell.update(cx, |s, cx| s.activate_database(id, cx));
        cx.run_until_parked();
        assert!(tree(cx).contains(JOBS));
        assert!(tree(cx).contains("Hide relevant schema"));
        cx.update(|w, cx| w.focus(&focus, cx));
        // With a configured model, Tab also visits Ask before the switches.
        press("tab tab tab tab tab enter", cx);
        assert!(cx.update(|w, _| focus.is_focused(w)));
        cx.simulate_input(" Include all companies.");
        let draft = format!("Keep this 🔎\n{JOBS} Include all companies.");
        field.read_with(cx, |f, _| assert_eq!(f.text(), draft));
        assert!(client.take_requests().is_empty());
        press(keys("cmd-enter", "ctrl-enter"), cx);
        wait_for_answer(&shell, id, cx);
        assert_eq!(client.take_requests().len(), 1);
        assert!(cx.debug_bounds("ask-starter-0").is_none());
        shell.update(cx, |s, _| {
            assert_eq!(s.ask.threads[&id].questions, [draft]);
            s.persist.store = None;
        });
        store.flush().unwrap();
    }
}
