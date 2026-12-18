mod composer;
mod explain_failure;
mod preview;
mod readiness;
mod starters;

use gpui::{TestAppContext, VisualTestContext, px, size};
use relatitor_core::model::{Embedding, ModelError, Prompt, RecordedClient, RecordedReply, Usage};
use relatitor_core::result::Value;
use relatitor_core::session::CancelToken;
use relatitor_core::settings::{ModelProvider, SecretKey, SecretValue, SettingsStore, ThemeChoice};
use relatitor_core::shell::ShellLayout;
use std::sync::mpsc;
use std::time::Instant;

use super::super::query::tests::{basic_copy, open_query, settle};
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
        cx.bind_keys(crate::shell::key_bindings());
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

fn configure_model(
    shell: &Entity<Shell>,
    path: &std::path::Path,
    client: Arc<dyn ModelClient>,
    cx: &mut VisualTestContext,
) -> SettingsStore {
    let store = SettingsStore::at(path.parent().unwrap());
    store.update_app(|app| app.model = Some(model()));
    shell.update(cx, |s, _| {
        s.persist.store = Some(store.clone());
        s.ask.client = Some(client);
    });
    store
}

fn focus_composer(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (Entity<TextInput>, gpui::FocusHandle) {
    let field = shell.read_with(cx, |s, _| s.ask.composer(id).unwrap().field.clone());
    let focus = field.read_with(cx, |input, cx| input.focus_handle(cx));
    cx.update(|window, cx| window.focus(&focus, cx));
    (field, focus)
}

/// A worker holds each response until the test has edited the live composer.
struct Delayed(mpsc::Sender<PendingReply>);

struct PendingReply {
    prompt: Prompt,
    cancel: CancelToken,
    reply: mpsc::Sender<&'static str>,
}

impl ModelClient for Delayed {
    fn stream(
        &self,
        prompt: &Prompt,
        cancel: &CancelToken,
        on_text: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        let (reply, response) = mpsc::channel();
        self.0
            .send(PendingReply {
                prompt: prompt.clone(),
                cancel: cancel.clone(),
                reply,
            })
            .map_err(|_| ModelError::Cancelled)?;
        on_text(
            response
                .recv_timeout(Duration::from_secs(30))
                .map_err(|_| ModelError::Timeout)?,
        );
        Ok(Usage::default())
    }

    fn embed(&self, _: &str, _: &str, _: &CancelToken) -> Result<Embedding, ModelError> {
        panic!("unexpected embedding request")
    }
}

fn send_and_hold(
    requests: &mpsc::Receiver<PendingReply>,
    cx: &mut VisualTestContext,
) -> PendingReply {
    crate::shell::tests::press(keys("cmd-enter", "ctrl-enter"), cx);
    let mut pending = None;
    settle(cx, |_| {
        pending = requests.try_recv().ok();
        pending.is_some()
    });
    pending.unwrap()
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
    while shell.read_with(cx, |s, _| s.ask.composer(id).unwrap().running.is_some()) {
        assert!(start.elapsed() < Duration::from_secs(30));
        cx.executor().advance_clock(Duration::from_millis(30));
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.run_until_parked();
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
        assert!(!s.poll_ask(id, s.ask.threads[&id].field.entity_id(), cx));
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
        assert!(!s.poll_ask(id, s.ask.threads[&id].field.entity_id(), cx));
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
