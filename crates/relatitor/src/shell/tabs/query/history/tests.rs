//! The query history and pins, headless (issue #29). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! Each test keeps its settings in a temporary folder (`SettingsStore::at`),
//! never the real settings folder. The database the statements run on is a
//! small store the embedded engine writes in another temporary folder: the
//! settings store's own file, made by saving once. The statements need no
//! data, so no fixture is needed.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AppContext as _, Entity, Focusable, Modifiers, TestAppContext, VisualTestContext, px, size,
};
use relatitor_core::query::history::MAX_PINS;
use relatitor_core::query::{QueryOutput, RunKind};
use relatitor_core::result::Value;
use relatitor_core::session::Params;
use relatitor_core::settings::{HistoryOutcome, SettingsStore, ThemeChoice};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, ResultSlot, ShellLayout,
};

use crate::query_runner::POLL_INTERVAL;
use crate::shell::{SAVE_DELAY, Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

/// A temporary folder, removed when dropped. (The app crate has no
/// `tempfile`.)
struct TempFolder(PathBuf);

impl TempFolder {
    fn new(what: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "relatitor-history-test-{what}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A single-file Relate store in a temporary folder, written by the embedded
/// engine: a settings store saved once.
fn small_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new("db");
    let maker = SettingsStore::at(dir.path());
    // A change from the defaults, so that there is something to write.
    maker.update_app(|app| app.theme = ThemeChoice::Light);
    maker.flush().expect("the store is written");
    drop(maker);
    let path = dir.path().join(relatitor_core::settings::STORE_FILE);
    assert!(path.is_file());
    (dir, path)
}

fn init(cx: &mut TestAppContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
}

/// A shell in a window, keeping its settings in `settings`.
fn open_shell<'a>(
    settings: &SettingsStore,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    init(cx);
    let store = settings.clone();
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            Some(store),
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

/// Advances the test clock and real time until `until` holds.
fn settle(cx: &mut VisualTestContext, mut until: impl FnMut(&mut VisualTestContext) -> bool) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if until(cx) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens `path` in `shell` and makes its Query tab, then waits for the saved
/// history to be read.
fn open_query(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
        })
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .map(|db| db.state().clone())),
        Some(OpenState::Open)
    );
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Query, cx);
        assert!(s.ensure_query_tab(id, cx));
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().history.loaded)
    });
    id
}

/// Loads `statement` and `params` into the editor and runs it to the end.
fn run(
    shell: &Entity<Shell>,
    id: DatabaseId,
    statement: &str,
    params: Params,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        s.open_in_query(id, statement.to_owned(), params, cx);
        s.run_query(id, RunKind::Run, cx);
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| !s.query.get(id).unwrap().is_busy(cx))
    });
}

fn entries(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<String> {
    shell.read_with(cx, |s, _| {
        s.query
            .get(id)
            .unwrap()
            .history
            .entries
            .iter()
            .map(|e| e.statement.clone())
            .collect()
    })
}

fn secret() -> Params {
    Params::from([("token".to_owned(), Value::String("hunter2-secret".into()))])
}

fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

#[gpui::test]
fn history_survives_a_restart_and_keeps_values_only_with_the_switch(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);
    assert!(entries(&shell, id, cx).is_empty());

    run(&shell, id, "RETURN $token AS t", secret(), cx);
    run(&shell, id, "RETURN 2 AS two", Params::new(), cx);
    assert_eq!(
        entries(&shell, id, cx),
        ["RETURN 2 AS two", "RETURN $token AS t"]
    );
    let first = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().history.entries[1].clone()
    });
    assert_eq!(first.outcome, HistoryOutcome::Succeeded);
    assert_eq!(first.rows, Some(1));
    assert_eq!(first.parameter_names, ["token"]);
    assert_eq!(first.parameter_values, None, "values are off by default");
    // The first shell stays open below, with its own store over the same
    // folder, as a second app would be. Its own saves must be done before the
    // restart: its layout, saved `SAVE_DELAY` after the window was sized,
    // carries its copy of the app settings, with the switch off, and would
    // overwrite the switch the restarted shell saves; and once its catalog
    // loads it saves the labels' colour slots (issue #30).
    cx.executor().advance_clock(SAVE_DELAY);
    cx.run_until_parked();
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .and_then(|db| db.label_colours())
                .is_some_and(|colours| !colours.is_empty())
        })
    });
    settings.flush().unwrap();

    // The next launch: a new store over the same folder, and a new shell.
    let reopened = SettingsStore::at(settings_dir.path());
    let restarted = cx.update(|window, cx| {
        let store = reopened.clone();
        cx.new(|cx| {
            Shell::new(
                ShellLayout::default(),
                Some(store),
                SurfacePolicy::Never,
                window,
                cx,
            )
        })
    });
    let again = open_query(&restarted, &path, cx);
    assert_eq!(
        entries(&restarted, again, cx),
        ["RETURN 2 AS two", "RETURN $token AS t"]
    );
    let kept = restarted.read_with(cx, |s, _| {
        s.query.get(again).unwrap().history.entries[1].clone()
    });
    assert_eq!(kept.parameter_names, ["token"]);
    assert_eq!(kept.parameter_values, None);

    // With the switch on, the value is kept.
    restarted.update(cx, |s, cx| s.set_history_stores_values(true, cx));
    assert!(restarted.read_with(cx, |s, _| s.history_stores_values()));
    run(&restarted, again, "RETURN $token AS t", secret(), cx);
    reopened.flush().unwrap();
    let read = SettingsStore::at(settings_dir.path())
        .history(&relatitor_core::query::history::store_identity(
            &DatabaseRef::from_path(&path),
        ))
        .unwrap();
    assert_eq!(read.len(), 3);
    assert_eq!(
        relatitor_core::query::history::params_of(&read[0]),
        secret(),
        "kept with the switch on"
    );
    assert_eq!(read[2].parameter_values, None, "still absent from before");
    assert!(
        SettingsStore::at(settings_dir.path())
            .load_app()
            .history_stores_values,
        "the switch is saved"
    );
}

#[gpui::test]
fn clicking_an_entry_fills_the_editor_and_runs_nothing(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, "RETURN 'first' AS a", Params::new(), cx);
    run(&shell, id, "RETURN 'second' AS b", Params::new(), cx);
    let before = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone());
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.clone();
        editor.update(cx, |e, cx| e.set_text("RETURN 3", cx));
    });
    redraw(&shell, cx);

    // The older entry is the second row.
    let row = cx
        .debug_bounds("history-row-1")
        .expect("the history row is drawn in the sidebar");
    cx.simulate_click(row.center(), Modifiers::none());
    cx.run_until_parked();

    let text = shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).text().to_owned()
    });
    assert_eq!(text, "RETURN 'first' AS a");
    // Nothing ran: no new entry, the runner is idle, the result is the same.
    assert_eq!(entries(&shell, id, cx).len(), 2);
    assert!(shell.read_with(cx, |s, cx| !s.query.get(id).unwrap().is_busy(cx)));
    let after = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone());
    assert_eq!(after, before);
}

#[gpui::test]
fn search_and_clear(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, "RETURN 'apple' AS fruit", Params::new(), cx);
    run(&shell, id, "RETURN 'pear' AS fruit", Params::new(), cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("history-section").is_some());

    // Typing in the search keeps the rows that match.
    let search = shell.read_with(cx, |s, _| s.query.get(id).unwrap().history.search.clone());
    cx.update(|window, cx| {
        let handle = search.focus_handle(cx);
        window.focus(&handle, cx);
    });
    cx.simulate_input("APPLE");
    cx.run_until_parked();
    let rows = shell.read_with(cx, |s, _| s.query.get(id).unwrap().history.rows.len());
    assert_eq!(rows, 1);

    // Clear asks first, then empties the list and the saved history.
    shell.update(cx, |s, cx| s.ask_to_clear_history(id, cx));
    redraw(&shell, cx);
    assert!(cx.debug_bounds("history-confirm-clear").is_some());
    assert_eq!(entries(&shell, id, cx).len(), 2, "nothing cleared yet");
    shell.update(cx, |s, cx| s.clear_history(id, cx));
    cx.run_until_parked();
    assert!(entries(&shell, id, cx).is_empty());
    settings.flush().unwrap();
    let read = SettingsStore::at(settings_dir.path())
        .history(&relatitor_core::query::history::store_identity(
            &DatabaseRef::from_path(&path),
        ))
        .unwrap();
    assert!(read.is_empty());
}

fn pin(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.pin_result(id, cx));
    cx.run_until_parked();
}

fn pin_count(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> usize {
    shell.read_with(cx, |s, _| s.query.get(id).unwrap().history.pins.len())
}

#[gpui::test]
fn a_pinned_result_stays_unchanged_and_closing_it_frees_it(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);
    run(
        &shell,
        id,
        "UNWIND range(1, 3) AS n RETURN n",
        Params::new(),
        cx,
    );
    let rows = shell.read_with(cx, |s, _| match s.workspace().get(id).unwrap().result() {
        ResultSlot::Ready(result) => match &result.output {
            QueryOutput::Rows(rows) => rows.clone(),
            QueryOutput::Plan(_) => panic!("rows"),
        },
        other => panic!("a result: {other:?}"),
    });

    pin(&shell, id, cx);
    assert_eq!(pin_count(&shell, id, cx), 1);
    let (pin_id, held, table) = shell.read_with(cx, |s, cx| {
        let history = &s.query.get(id).unwrap().history;
        let pin = &history.pins[0];
        assert_eq!(history.shown_pin, Some(pin.id), "the pin shows");
        (
            pin.id,
            Arc::downgrade(pin.result(cx)),
            pin.table.downgrade(),
        )
    });
    // Moved, not copied: the main view is empty.
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone()),
        ResultSlot::Empty
    );
    redraw(&shell, cx);
    assert!(cx.debug_bounds("pin-view").is_some());
    assert!(cx.debug_bounds("pin-tab-0").is_some());

    // A new statement leaves the pin as it was and shows its own result.
    run(
        &shell,
        id,
        "UNWIND range(1, 7) AS m RETURN m",
        Params::new(),
        cx,
    );
    shell.read_with(cx, |s, cx| {
        let history = &s.query.get(id).unwrap().history;
        let pin = &history.pins[0];
        assert_eq!(**pin.result(cx), rows);
        assert!(Arc::ptr_eq(pin.result(cx), &held.upgrade().unwrap()));
        assert_eq!(pin.request.statement, "UNWIND range(1, 3) AS n RETURN n");
        assert_eq!(history.shown_pin, None, "the new result shows");
    });
    redraw(&shell, cx);
    assert!(cx.debug_bounds("pin-view").is_none());

    // Closing the pin frees the result and its table.
    shell.update(cx, |s, cx| s.close_pin(id, pin_id, cx));
    cx.run_until_parked();
    assert_eq!(pin_count(&shell, id, cx), 0);
    assert!(held.upgrade().is_none(), "the result is freed");
    assert!(table.upgrade().is_none(), "the table is released");
}

#[gpui::test]
fn a_sixth_pin_closes_the_oldest_and_a_plan_cannot_be_pinned(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);

    // Explain gives a plan, which is not pinned.
    shell.update(cx, |s, cx| {
        s.open_in_query(id, "RETURN 1 AS one".into(), Params::new(), cx);
        s.run_query(id, RunKind::Explain, cx);
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| !s.query.get(id).unwrap().is_busy(cx))
    });
    pin(&shell, id, cx);
    assert_eq!(pin_count(&shell, id, cx), 0);
    let notice = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().notice.clone().unwrap().text
    });
    assert!(notice.contains("Only a result with rows"), "{notice}");
    // With nothing pinned there is no row of pins, and Pin is still drawn.
    redraw(&shell, cx);
    assert!(cx.debug_bounds("query-pins").is_none(), "no pin row");
    assert!(cx.debug_bounds("query-pin").is_some(), "Pin is drawn");

    for n in 0..MAX_PINS {
        run(&shell, id, &format!("RETURN {n} AS n"), Params::new(), cx);
        pin(&shell, id, cx);
    }
    assert_eq!(pin_count(&shell, id, cx), MAX_PINS);
    let (oldest, oldest_at) = shell.read_with(cx, |s, _| {
        let first = &s.query.get(id).unwrap().history.pins[0];
        (first.id, first.pinned_at)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().notice.clone()),
        None,
        "no notice while there is room"
    );

    // Refusing an empty slot or a plan must not evict an older pin.
    pin(&shell, id, cx);
    assert_eq!(pin_count(&shell, id, cx), MAX_PINS);
    shell.update(cx, |s, cx| s.run_query(id, RunKind::Explain, cx));
    settle(cx, |cx| {
        shell.read_with(cx, |s, cx| !s.query.get(id).unwrap().is_busy(cx))
    });
    pin(&shell, id, cx);
    shell.read_with(cx, |s, _| {
        let pins = &s.query.get(id).unwrap().history.pins;
        assert_eq!(pins.len(), MAX_PINS);
        assert_eq!(pins[0].id, oldest);
        let slot = s.workspace().get(id).unwrap().result();
        assert!(matches!(slot, ResultSlot::Ready(result) if matches!(result.output, QueryOutput::Plan(_))));
    });

    // With five pinned, the Pin button is still live: a click on it pins the
    // sixth.
    run(&shell, id, "RETURN 'sixth' AS n", Params::new(), cx);
    run(&shell, id, "CREATE (:Blocked)", Params::new(), cx);
    redraw(&shell, cx);
    let at = five_pins_are_readable(&shell, id, cx);
    cx.simulate_click(at.center(), Modifiers::none());
    cx.run_until_parked();

    assert_eq!(pin_count(&shell, id, cx), MAX_PINS, "still five pinned");
    shell.read_with(cx, |s, cx| {
        let db = s.workspace().get(id).unwrap();
        let tab = s.query.get(id).unwrap();
        assert_eq!(
            db.query_failure().unwrap().request.statement,
            "CREATE (:Blocked)"
        );
        assert!(
            super::super::messages::diagnostic(db, tab, cx)
                .unwrap()
                .text
                .contains("read-only")
        );
    });
    shell.read_with(cx, |s, _| {
        let history = &s.query.get(id).unwrap().history;
        assert!(
            history.pins.iter().all(|pin| pin.id != oldest),
            "the oldest pin is closed"
        );
        let newest = history.pins.last().unwrap();
        assert_eq!(newest.request.statement, "RETURN 'sixth' AS n");
        assert_eq!(history.shown_pin, Some(newest.id), "the new pin shows");
        let statements: Vec<&str> = history
            .pins
            .iter()
            .map(|p| p.request.statement.as_str())
            .collect();
        assert_eq!(
            statements,
            [
                "RETURN 1 AS n",
                "RETURN 2 AS n",
                "RETURN 3 AS n",
                "RETURN 4 AS n",
                "RETURN 'sixth' AS n"
            ]
        );
    });
    let notice = shell.read_with(cx, |s, _| s.query.get(id).unwrap().notice.clone().unwrap());
    assert_eq!(
        notice.text,
        format!(
            "Pinned. The oldest pinned result, from {}, was closed to make room.",
            relatitor_core::query::history::clock_text(oldest_at)
        )
    );
    assert!(
        matches!(
            shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone()),
            ResultSlot::Empty
        ),
        "the result moved into the pin"
    );
}

/// Checks the result tab row and the pin row with five pins, in the window of
/// 1280 by 800 with the sidebar and the inspector open (issue #310): Pin is in
/// the result tab row and in the window, and each pin tab is whole, in the
/// pin row, on one line, with its time drawn. Returns where Pin is.
fn five_pins_are_readable(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> gpui::Bounds<gpui::Pixels> {
    let window = gpui::Bounds::new(gpui::point(px(0.), px(0.)), size(px(1280.), px(800.)));
    let inside = |inner: gpui::Bounds<gpui::Pixels>, outer: gpui::Bounds<gpui::Pixels>| {
        inner.left() >= outer.left()
            && inner.right() <= outer.right()
            && inner.top() >= outer.top()
            && inner.bottom() <= outer.bottom()
    };
    assert!(cx.debug_bounds("sidebar").is_some(), "the sidebar is open");
    assert!(
        cx.debug_bounds("right-panel").is_some(),
        "the inspector is open"
    );

    let row = cx
        .debug_bounds("query-result-row")
        .expect("the result tab row is drawn");
    let pin = cx
        .debug_bounds("query-pin")
        .expect("the Pin button is drawn");
    assert!(
        inside(pin, row),
        "Pin is in the result tab row: {pin:?} in {row:?}"
    );
    assert!(inside(pin, window), "Pin is in the window: {pin:?}");

    let pins_row = cx.debug_bounds("query-pins").expect("the pin row is drawn");
    assert!(
        pins_row.top() >= row.bottom(),
        "the pins are under the result tabs: {pins_row:?} under {row:?}"
    );
    assert!(inside(pins_row, window), "the pin row is in the window");

    let (ids, labels): (Vec<u64>, Vec<String>) = shell.read_with(cx, |s, _| {
        s.query
            .get(id)
            .unwrap()
            .history
            .pins
            .iter()
            .map(|pin| (pin.id.0, super::pins::pin_tab_label(pin)))
            .unzip()
    });
    assert_eq!(ids.len(), MAX_PINS);
    let tabs: Vec<_> = ids
        .iter()
        .map(|n| {
            let tab = cx
                .debug_bounds(Box::leak(format!("pin-tab-{n}").into_boxed_str()))
                .unwrap_or_else(|| panic!("pin tab {n} is drawn"));
            let label = cx
                .debug_bounds(Box::leak(format!("pin-tab-label-{n}").into_boxed_str()))
                .unwrap_or_else(|| panic!("the time of pin {n} is drawn"));
            assert!(inside(tab, pins_row), "pin tab {n} is in the pin row");
            assert!(
                label.size.width > px(0.) && label.size.height > px(0.),
                "the time of pin {n} is visible: {label:?}"
            );
            assert!(inside(label, tab), "the time of pin {n} is inside its tab");
            tab
        })
        .collect();
    for pair in tabs.windows(2) {
        assert!(
            pair[0].right() <= pair[1].left(),
            "pin tabs are in order and do not overlap: {pair:?}"
        );
        assert_eq!(pair[0].top(), pair[1].top(), "five pins sit on one line");
    }
    for label in &labels {
        assert!(
            !label.contains("Pinned"),
            "the tab shows the time only: {label}"
        );
    }
    pin
}

#[test]
fn a_pin_tooltip_names_the_pin_and_its_statement() {
    use super::pins::tooltip_text;
    assert_eq!(
        tooltip_text("Pinned · 14:02", "RETURN 1 AS n"),
        "Pinned · 14:02 · RETURN 1 AS n"
    );
    assert_eq!(
        tooltip_text("Pinned · 14:02", "MATCH (n)\nRETURN n"),
        "Pinned · 14:02 · MATCH (n) …"
    );
    let long = format!("RETURN '{}'", "x".repeat(200));
    let text = tooltip_text("Pinned · 14:02", &long);
    assert!(text.ends_with('…'), "{text}");
    assert_eq!(
        text.chars().count(),
        "Pinned · 14:02 · ".chars().count() + 80
    );
}

#[gpui::test]
fn a_pin_tab_shows_the_time_it_was_pinned(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    let id = open_query(&shell, &path, cx);
    run(&shell, id, "RETURN 1 AS n", Params::new(), cx);
    pin(&shell, id, cx);
    shell.read_with(cx, |s, _| {
        let pin = &s.query.get(id).unwrap().history.pins[0];
        let time = relatitor_core::query::history::clock_text(pin.pinned_at);
        assert_eq!(super::pins::pin_tab_label(pin), time);
        assert_eq!(super::pins::pin_label(pin), format!("Pinned · {time}"));
        assert_eq!(
            super::pins::pin_tooltip(pin),
            format!("Pinned · {time} · RETURN 1 AS n")
        );
    });
}

#[gpui::test]
fn settings_offer_the_history_values_switch_off_by_default(cx: &mut TestAppContext) {
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(&settings, cx);
    shell.update(cx, |s, cx| {
        s.navigate(cx, relatitor_core::shell::Route::show_settings)
    });
    redraw(&shell, cx);
    assert!(cx.debug_bounds("history-values-switch").is_some());
    assert!(!shell.read_with(cx, |s, _| s.history_stores_values()));
    let at = cx.debug_bounds("history-values-switch").unwrap();
    cx.simulate_click(at.center(), Modifiers::none());
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.history_stores_values()));
    assert_eq!(
        crate::shell::pages::HISTORY_VALUES_NOTE,
        "Values can hold secrets; names are always kept."
    );
}
