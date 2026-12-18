//! The Overview tab, headless (issue #18). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open copies of fixtures from `fixtures/out` in a
//! temporary folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::catalog::{
    Catalog, CatalogSource, CatalogState, Count, Evidence, Finding, FindingKind, IndexKind,
    headline as headline_of,
};
use relatitor_core::query::ParamKind;
use relatitor_core::session::{Params, RunOptions, SessionError, SnapshotFormat, StoreForm};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, ResultSlot, ShellLayout,
};

use super::catalog_list::{kind_heading, target};
use super::findings::{describe, how_many, skipped_summary};
use super::headline::{UNKNOWN_TOOLTIP, count_text, form_text, load_notice};
use crate::query_runner::{POLL_INTERVAL, QueryRunner, RunState};
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

/// A statement that runs until it is stopped, as in the query runner tests.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// How long a test waits in real time before it gives up.
const PATIENCE: Duration = Duration::from_secs(60);

fn open_shell(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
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
    cx.simulate_resize(size(px(1280.), px(900.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A built fixture in `fixtures/out`, or None, with a message, when it is not
/// built. With `RELATITOR_REQUIRE_FIXTURES=1` a missing fixture fails.
fn fixture(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(name);
    if path.exists() {
        return Some(path);
    }
    let reason = format!("fixture `{name}` has not been built; run scripts/build-fixtures.sh");
    if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
        panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
    }
    eprintln!("SKIPPED: {reason}");
    None
}

/// Copies the store at `from` (a folder or a file) to `to`.
fn copy_store(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("the file copies");
        return;
    }
    std::fs::create_dir_all(to).expect("the folder is made");
    for entry in std::fs::read_dir(from).expect("a readable folder") {
        let entry = entry.expect("a folder entry");
        copy_store(&entry.path(), &to.join(entry.file_name()));
    }
}

/// A temporary folder, removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of fixture `name` in a new temporary folder, kept until the
/// returned guard is dropped.
fn copy_of(name: &str) -> Option<(Scratch, PathBuf)> {
    let from = fixture(name)?;
    // Tests run in parallel and the clock may not tell two apart.
    static COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "relatitor-overview-{name}-{}-{}-{}",
        std::process::id(),
        COPIES.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let to = dir.join(name);
    copy_store(&from, &to);
    Some((Scratch(dir), to))
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

fn click(selector: &'static str, cx: &mut VisualTestContext) {
    let at = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"))
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

/// Runs the app, advancing the test clock so the runners poll, until `done`
/// holds. Fails after [`PATIENCE`].
fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if cx.update(|_, cx| done(shell.read(cx), cx)) {
            return;
        }
        if started.elapsed() > PATIENCE {
            panic!("{what} did not happen");
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn catalog_state(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> CatalogState {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).expect("open").catalog().clone()
    })
}

/// Opens `path`, on the tab `tab` (so the Overview does not start unless
/// asked), and waits until it is open.
fn open_on(
    shell: &Entity<Shell>,
    path: &Path,
    tab: DatabaseTab,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(tab, cx);
        id
    });
    settle(shell, cx, "the open", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().get(id).map(|d| d.state().clone())),
        Some(OpenState::Open)
    );
    id
}

/// Runs a statement that only ends when cancelled on the session of `id`,
/// so statements sent after it wait.
fn block(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> relatitor_core::session::Pending<relatitor_core::result::ResultSet> {
    shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().session().unwrap().run(
            ENDLESS,
            Params::new(),
            RunOptions {
                timeout: Some(Duration::from_secs(60)),
                ..RunOptions::default()
            },
        )
    })
}

fn loaded(id: DatabaseId) -> impl Fn(&Shell, &gpui::App) -> bool {
    move |s, cx| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.catalog().is_loaded())
            && s.overview.get(id).is_some_and(|tab| !tab.is_busy(cx))
    }
}

#[gpui::test]
fn opening_shows_counting_then_the_numbers(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        // Open on Ask, which reads no catalog (the Query sidebar does, #34),
        // and hold the session's thread so the load waits behind a
        // statement: the loading state then shows for certain.
        let id = open_on(&shell, &basic, DatabaseTab::Ask, cx);
        let blocker = block(&shell, id, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
        redraw(&shell, cx);
        assert!(drawn("overview", cx), "{choice:?}");
        assert!(drawn("overview-loading", cx), "{choice:?}: Counting… shows");
        assert!(drawn("overview-stop", cx), "{choice:?}: Stop shows");
        assert!(drawn("overview-schema-graph", cx), "the reserved slot");
        assert!(
            drawn("overview-headline", cx),
            "the cold numbers show at once"
        );
        blocker.cancel();

        settle(&shell, cx, "the catalog load", loaded(id));
        redraw(&shell, cx);
        assert!(!drawn("overview-loading", cx), "{choice:?}");
        assert!(drawn("overview-headline", cx), "{choice:?}");
        assert!(drawn("overview-labels", cx) && drawn("overview-types", cx));
        assert!(drawn("overview-indexes", cx) && drawn("overview-constraints", cx));
        assert!(drawn("overview-no-findings", cx), "basic has no findings");

        let (head, size) = shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            let tab = s.overview.get(id).unwrap();
            let catalog = db.catalog().catalog().unwrap().clone();
            (
                headline_of(db.session().unwrap().store(), &catalog, tab.size),
                tab.size,
            )
        });
        // The fixtures/README.md row for basic.
        assert_eq!(head.nodes, Count::Known(50));
        assert_eq!(head.relationships, Count::Known(120));
        assert_eq!(head.labels, Count::Known(3));
        assert_eq!(head.relationship_types, Count::Known(3));
        assert_eq!(head.indexes, Count::Known(2));
        assert_eq!(head.constraints, Count::Known(1));
        assert_eq!(head.form, StoreForm::Directory);
        assert_eq!(head.snapshot_format, Some(SnapshotFormat::Parquet));
        assert!(size.is_some_and(|n| n > 0), "the size on disk is read");

        // Showing the tab again does not load again.
        let runner = shell.read_with(cx, |s, _| s.overview.get(id).unwrap().runner.clone());
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
        cx.run_until_parked();
        let again = shell.read_with(cx, |s, _| s.overview.get(id).unwrap().runner.clone());
        assert_eq!(runner, again);

        // Reload reads it all again.
        click("overview-reload", cx);
        let reloaded = shell.read_with(cx, |s, _| s.overview.get(id).unwrap().runner.clone());
        assert_ne!(runner, reloaded);
        settle(&shell, cx, "the reload", loaded(id));

        // Closing the database drops its Overview.
        shell.update(cx, |s, cx| s.close_database(id, cx));
        assert!(shell.read_with(cx, |s, _| s.overview.get(id).is_none()));
        settle(&shell, cx, "the close", |s, _| {
            s.workspace().get(id).is_none()
        });
    }
}

#[gpui::test]
fn stop_keeps_the_cold_catalog(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    // Ask reads no catalog (the Query sidebar does, #34).
    let id = open_on(&shell, &basic, DatabaseTab::Ask, cx);
    assert!(shell.read_with(cx, |s, _| s.overview.get(id).is_none()));

    // Hold the session's thread, so the catalog load waits behind it.
    let blocker = block(&shell, id, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    settle(&shell, cx, "the cold read", |s, _| {
        matches!(
            s.workspace().get(id).unwrap().catalog(),
            CatalogState::Cold(_)
        )
    });
    redraw(&shell, cx);
    assert!(drawn("overview-loading", cx));
    // The cold read of a Parquet store has the totals at once.
    match catalog_state(&shell, id, cx) {
        CatalogState::Cold(cold) => assert_eq!(cold.nodes, Count::Known(50)),
        other => panic!("{other:?}"),
    }

    click("overview-stop", cx);
    blocker.cancel();
    settle(&shell, cx, "the stop", |s, cx| {
        s.overview.get(id).is_some_and(|tab| !tab.is_busy(cx))
    });
    match catalog_state(&shell, id, cx) {
        CatalogState::Failed { cold, error } => {
            assert_eq!(error, SessionError::Cancelled);
            let cold = cold.expect("the cold catalog is kept");
            assert_eq!(cold.source, CatalogSource::Cold);
            assert_eq!(cold.nodes, Count::Known(50));
            assert_eq!(cold.indexes.len(), 2);
        }
        other => panic!("{other:?}"),
    }
    redraw(&shell, cx);
    assert!(!drawn("overview-loading", cx));
    assert!(drawn("overview-notice", cx), "why the counts stopped");
    assert!(drawn("overview-headline", cx));
}

#[gpui::test]
fn the_findings_fixture_shows_its_findings(cx: &mut TestAppContext) {
    let Some((_dir, findings)) = copy_of("findings") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &findings, DatabaseTab::Overview, cx);
    settle(
        &shell,
        cx,
        "the load and the findings scan",
        move |s, cx| loaded(id)(s, cx) && s.overview.get(id).is_some_and(|tab| tab.checked),
    );
    let found: Vec<(FindingKind, String)> = shell.read_with(cx, |s, _| {
        s.overview
            .get(id)
            .unwrap()
            .findings()
            .iter()
            .map(|f| (f.kind, f.subject.clone()))
            .collect()
    });
    assert_eq!(
        found,
        [
            (FindingKind::IndexOnEmptyLabel, "ghost_name".to_owned()),
            (
                FindingKind::ConstraintOnEmptyLabel,
                "phantom_id_exists".to_owned()
            ),
            (
                FindingKind::VectorDimensionMismatch,
                "sensor_embedding".to_owned()
            ),
            (FindingKind::Isolated, String::new()),
        ]
    );
    redraw(&shell, cx);
    assert!(drawn("overview-findings", cx));
    assert!(drawn("overview-finding-0", cx));
    assert!(drawn("overview-open-evidence-0", cx), "its button");

    // Open in Query loads the evidence into the editor and runs nothing.
    click("overview-open-evidence-0", cx);
    let shown = query_tab(&shell, id, cx);
    assert_eq!(shown.tab, DatabaseTab::Query);
    assert_eq!(
        shown.statement,
        "MATCH (n:`Ghost`) RETURN count(n) AS nodes"
    );
    assert!(shown.params.is_empty(), "{:?}", shown.params);
    assert!(!shown.params_open, "no parameters, so the panel stays shut");
    assert!(shown.idle && shown.empty, "nothing ran");
    assert!(
        shell.read_with(cx, |s, _| s.status_bar().message(s.route()).is_none()),
        "the statement is in the editor, not on the status bar"
    );
}

/// What database `id`'s Query tab holds, as Open in Query leaves it.
struct QueryShown {
    tab: DatabaseTab,
    statement: String,
    /// Each parameter row's name, kind and text.
    params: Vec<(String, ParamKind, String)>,
    params_open: bool,
    /// The runner has not run anything.
    idle: bool,
    /// The database's result slot is empty.
    empty: bool,
}

fn query_tab(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> QueryShown {
    shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).expect("Open in Query makes the Query tab");
        QueryShown {
            tab: s.route().tab(),
            statement: tab.editor.read(cx).text().to_owned(),
            params: tab
                .params
                .to_rows(cx)
                .into_iter()
                .map(|row| (row.name, row.kind, row.text))
                .collect(),
            params_open: tab.params.is_open(),
            idle: *tab.runner.read(cx).state() == RunState::Idle,
            empty: *s.workspace().get(id).unwrap().result() == ResultSlot::Empty,
        }
    })
}

#[gpui::test]
fn open_in_query_binds_the_evidence_parameters(cx: &mut TestAppContext) {
    let Some((_dir, findings)) = copy_of("findings") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        // Keep the third card's evidence action in the visible part of the scroll area.
        cx.simulate_resize(size(px(1280.), px(1250.)));
        let id = open_on(&shell, &findings, DatabaseTab::Overview, cx);
        settle(
            &shell,
            cx,
            "the load and the findings scan",
            move |s, cx| loaded(id)(s, cx) && s.overview.get(id).is_some_and(|tab| tab.checked),
        );
        let vector = shell.read_with(cx, |s, _| s.overview.get(id).unwrap().findings()[2].clone());
        assert_eq!(vector.kind, FindingKind::VectorDimensionMismatch);
        assert!(vector.evidence.statement.contains("$dimensions"));

        redraw(&shell, cx);
        click("overview-open-evidence-2", cx);
        let shown = query_tab(&shell, id, cx);
        assert_eq!(shown.tab, DatabaseTab::Query, "{choice:?}");
        assert_eq!(shown.statement, vector.evidence.statement);
        assert_eq!(
            shown.params,
            [("dimensions".to_owned(), ParamKind::Integer, "4".to_owned())],
            "the declared dimension is bound"
        );
        assert!(shown.params_open, "the Params panel shows it");
        assert!(shown.idle && shown.empty, "nothing ran");
        redraw(&shell, cx);
        assert!(drawn("query-editor", cx) && drawn("query-params", cx));
    }
}

#[gpui::test]
fn cached_schema_requires_patterns_after_pending_or_failed_reads(cx: &mut TestAppContext) {
    use relatitor_core::catalog::load_observed_patterns;
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::session::{Location, Session};

    let Some((_dir, basic)) = copy_of("basic.rl") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
        settle(&shell, cx, "schema loaded", schema_read(id));
        let cached = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, _| {
                let db = s.workspace().get(id).unwrap();
                assert!(db.catalog().is_loaded());
                s.overview
                    .cached_schema(db)
                    .map(|(_, patterns)| patterns.len())
            })
        };
        assert!(cached(cx).is_some());
        let memory = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        // The memory session cannot reopen with a different safe-mode setting.
        let options = RunOptions {
            safe_mode: Some(!memory.safe_mode()),
            ..RunOptions::background()
        };
        let runner = shell.update(cx, |s, cx| {
            let tab = s.overview.get_mut(id).unwrap();
            tab.patterns = None;
            let runner = tab.schema.clone();
            runner.update(cx, |runner, cx| {
                runner
                    .start(cx, || load_observed_patterns(&memory, options))
                    .unwrap();
                assert!(matches!(runner.state(), RunState::Running { .. }));
            });
            let db = s.workspace().get(id).unwrap();
            assert!(s.overview.cached_schema(db).is_none());
            runner
        });
        settle(&shell, cx, "schema read failed", |_, cx| {
            matches!(
                runner.read(cx).state(),
                RunState::Failed(SessionError::Unsupported { .. })
            )
        });
        assert_eq!(cached(cx), None);

        runner.update(cx, |runner, cx| {
            runner
                .start(cx, || {
                    load_observed_patterns(&memory, RunOptions::background())
                })
                .unwrap();
        });
        settle(&shell, cx, "empty patterns loaded", schema_read(id));
        assert_eq!(cached(cx), Some(0));
    }
}

/// The Overview's runner, which a reload replaces.
fn overview_runner(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Entity<QueryRunner<Catalog>> {
    shell.read_with(cx, |s, _| s.overview.get(id).unwrap().runner.clone())
}

fn snapshot_time(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> std::time::SystemTime {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .session()
            .unwrap()
            .snapshot_time()
    })
}

/// The kinds of database `id`'s findings, in order.
fn finding_kinds(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Vec<FindingKind> {
    shell.read_with(cx, |s, _| {
        s.overview
            .get(id)
            .unwrap()
            .findings()
            .iter()
            .map(|f| f.kind)
            .collect()
    })
}

#[gpui::test]
fn a_safe_mode_reopen_reloads_the_overview(cx: &mut TestAppContext) {
    let Some((_dir, findings)) = copy_of("findings.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &findings, DatabaseTab::Overview, cx);
    let checked = move |s: &Shell, cx: &gpui::App| {
        loaded(id)(s, cx) && s.overview.get(id).is_some_and(|tab| tab.checked)
    };
    settle(&shell, cx, "the first load", checked);
    let (runner, before) = (
        overview_runner(&shell, id, cx),
        snapshot_time(&shell, id, cx),
    );
    // Forget the findings, so that seeing them again shows they were
    // computed again.
    shell.update(cx, |s, _| s.overview.get_mut(id).unwrap().findings.clear());

    // The Query tab's safe mode pill opens the store again.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    redraw(&shell, cx);
    shell.update(cx, |s, cx| s.set_query_safe_mode(id, false, cx));
    settle(&shell, cx, "the reopen", |s, cx| {
        let session = s.workspace().get(id).unwrap().session().unwrap();
        !session.safe_mode() && !s.query.get(id).unwrap().reopen.read(cx).is_busy()
    });
    assert_ne!(snapshot_time(&shell, id, cx), before, "a new load time");

    // Showing the Overview again loads it again, for the new snapshot.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    redraw(&shell, cx);
    assert_ne!(
        overview_runner(&shell, id, cx),
        runner,
        "the runner restarted"
    );
    settle(&shell, cx, "the reload", checked);
    assert!(
        shell.read_with(cx, |s, _| !s
            .workspace()
            .get(id)
            .unwrap()
            .session()
            .unwrap()
            .safe_mode()),
        "the Overview reads must preserve the session's new safe mode"
    );
    assert_eq!(
        finding_kinds(&shell, id, cx),
        [
            FindingKind::IndexOnEmptyLabel,
            FindingKind::ConstraintOnEmptyLabel,
            FindingKind::VectorDimensionMismatch,
            FindingKind::Isolated,
        ],
        "the findings are computed again"
    );

    // Showing it once more, with nothing changed, does not load again.
    let reloaded = overview_runner(&shell, id, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    redraw(&shell, cx);
    assert_eq!(overview_runner(&shell, id, cx), reloaded);
}

#[gpui::test]
fn a_switch_between_snapshot_and_live_reloads_the_overview(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
    settle(&shell, cx, "the first load", loaded(id));
    let runner = overview_runner(&shell, id, cx);
    let mode = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().mode());

    shell.update(cx, |s, cx| s.toggle_live(cx));
    settle(&shell, cx, "the switch", move |s, _| {
        s.workspace().get(id).unwrap().mode() != mode
    });
    redraw(&shell, cx);
    assert_ne!(
        overview_runner(&shell, id, cx),
        runner,
        "the new session loads again"
    );
    settle(&shell, cx, "the reload", loaded(id));
    let nodes = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .catalog()
            .catalog()
            .unwrap()
            .nodes
    });
    assert_eq!(nodes, Count::Known(50));
}

#[gpui::test]
fn ensure_catalog_loads_it_while_another_tab_shows(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    // Ask reads no catalog itself (the Query sidebar does, #34).
    let id = open_on(&shell, &basic, DatabaseTab::Ask, cx);
    assert!(shell.read_with(cx, |s, _| s.overview.get(id).is_none()));
    assert!(!catalog_state(&shell, id, cx).is_loaded());

    shell.update(cx, |s, cx| super::ensure_catalog(s, id, cx));
    settle(&shell, cx, "the catalog load", loaded(id));
    assert_eq!(
        shell.read_with(cx, |s, _| s.route().tab()),
        DatabaseTab::Ask,
        "the Ask tab still shows"
    );
    match catalog_state(&shell, id, cx) {
        CatalogState::Loaded(catalog) => assert_eq!(catalog.nodes, Count::Known(50)),
        other => panic!("{other:?}"),
    }

    // Called again, as every frame would, it does nothing.
    let runner = overview_runner(&shell, id, cx);
    for _ in 0..3 {
        shell.update(cx, |s, cx| super::ensure_catalog(s, id, cx));
    }
    cx.run_until_parked();
    assert_eq!(overview_runner(&shell, id, cx), runner);
    assert!(catalog_state(&shell, id, cx).is_loaded());
}

#[test]
fn counts_and_forms_read_as_words() {
    assert_eq!(count_text(Count::Known(12_408)), "12,408");
    assert_eq!(count_text(Count::Unknown), "unknown");
    assert_eq!(UNKNOWN_TOOLTIP, "Known once the store is opened");
    assert_eq!(
        form_text(StoreForm::Directory, Some(&SnapshotFormat::Parquet)),
        "Folder · Parquet"
    );
    assert_eq!(
        form_text(StoreForm::Bundle, Some(&SnapshotFormat::Json)),
        ".rl file · JSON"
    );
    assert_eq!(form_text(StoreForm::Memory, None), "In memory");
}

#[test]
fn the_notice_comes_from_the_typed_error() {
    assert_eq!(
        load_notice(&SessionError::Cancelled, true),
        "Counting was stopped. The numbers shown come from the store's metadata. \
         Reload to count again."
    );
    assert_eq!(
        load_notice(
            &SessionError::TimedOut {
                limit: Duration::from_secs(30)
            },
            false
        ),
        "Counting stopped after 30 s, the statement timeout. Reload to count again."
    );
    assert!(load_notice(&SessionError::Closed, false).starts_with("The database closed"));
}

fn finding(kind: FindingKind, subject: &str, label: &str, count: u64) -> Finding {
    Finding {
        kind,
        subject: subject.into(),
        label: label.into(),
        entity: relatitor_core::catalog::EntityKind::Node,
        count: Some(count),
        evidence: Evidence {
            statement: String::new(),
            params: Params::new(),
        },
    }
}

#[test]
fn findings_read_as_words() {
    let empty = finding(FindingKind::IndexOnEmptyLabel, "ghost_name", "Ghost", 0);
    assert_eq!(
        describe(&empty),
        "Index ghost_name is on :Ghost, which has no nodes"
    );
    assert_eq!(how_many(&empty).as_deref(), Some("0 nodes"));
    let mut rel = finding(FindingKind::ConstraintOnEmptyLabel, "c", "GONE", 0);
    rel.entity = relatitor_core::catalog::EntityKind::Relationship;
    assert_eq!(
        describe(&rel),
        "Constraint c is on [:GONE], which has no relationships"
    );
    let big = finding(FindingKind::UnindexedLargeLabel, "Big", "Big", 30_000);
    assert_eq!(describe(&big), ":Big has no index at all");
    assert_eq!(how_many(&big).as_deref(), Some("30,000 nodes"));
    let vectors = finding(FindingKind::VectorDimensionMismatch, "emb", "Item", 2);
    assert!(describe(&vectors).starts_with("Vector index emb on :Item"));
    assert_eq!(how_many(&vectors).as_deref(), Some("2 in the sample"));
}

#[test]
fn catalog_lines_name_what_they_cover() {
    use relatitor_core::catalog::EntityKind;
    assert_eq!(
        target(EntityKind::Node, "Person", &["id".into()]),
        ":Person(id)"
    );
    assert_eq!(
        target(EntityKind::Relationship, "KNOWS", &["a".into(), "b".into()]),
        "[:KNOWS](a, b)"
    );
    assert_eq!(kind_heading(&IndexKind::Range), "Range");
    assert_eq!(kind_heading(&IndexKind::Fulltext), "Fulltext");
    assert_eq!(kind_heading(&IndexKind::Other("HNSW".into())), "HNSW");
}

#[test]
fn a_catalog_with_nothing_known_shows_unknowns() {
    let blank = super::nothing_yet();
    let store = relatitor_core::session::Store {
        location: relatitor_core::session::Location::Memory,
        form: StoreForm::Memory,
        snapshot_format: None,
        format_version: None,
        bundle_version: None,
        engine_version: "1.6.0".into(),
    };
    let head = headline_of(&store, &blank, None);
    assert_eq!(head.nodes, Count::Unknown);
    assert_eq!(head.indexes, Count::Unknown);
    let _: &Catalog = &blank;
}

// The schema graph (issue #19).

/// The catalog is loaded and the schema's patterns are in.
fn schema_read(id: DatabaseId) -> impl Fn(&Shell, &gpui::App) -> bool {
    move |s, cx| loaded(id)(s, cx) && s.overview.get(id).is_some_and(|t| t.patterns.is_some())
}

/// The Overview's graph of database `id` in the workspace.
fn overview_graph(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> relatitor_core::graph::GraphModel {
    shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.graph(DatabaseTab::Overview))
            .expect("the Overview has a graph")
            .clone()
    })
}

fn graph_height(cx: &mut VisualTestContext) -> gpui::Pixels {
    cx.debug_bounds("overview-schema-graph")
        .unwrap()
        .size
        .height
}

fn drag_graph_edge(by: f32, cx: &mut VisualTestContext) {
    let before = graph_height(cx);
    let start = cx
        .debug_bounds("overview-schema-resize")
        .expect("resize grip")
        .center();
    let at = |dy| gpui::point(start.x, start.y + px(dy));
    let left = gpui::MouseButton::Left;
    cx.simulate_mouse_down(start, left, Modifiers::none());
    cx.simulate_mouse_move(at(by / 2.), left, Modifiers::none());
    cx.simulate_mouse_move(at(by), left, Modifiers::none());
    cx.run_until_parked();
    assert_ne!(graph_height(cx), before, "resize live before release");
    cx.simulate_mouse_up(at(by), left, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn resizing_the_schema_graph_moves_the_catalog_and_survives_reload(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
        settle(&shell, cx, "the schema read", schema_read(id));
        redraw(&shell, cx);

        let labels = cx.debug_bounds("overview-labels").unwrap().top();
        let top = cx.debug_bounds("overview-schema-graph").unwrap().top();
        let runner = overview_runner(&shell, id, cx);
        assert_eq!(graph_height(cx), px(280.));
        drag_graph_edge(120., cx);
        assert_eq!(graph_height(cx), px(400.));
        assert_eq!(cx.debug_bounds("overview-schema-graph").unwrap().top(), top);
        assert_eq!(
            cx.debug_bounds("overview-labels").unwrap().top(),
            labels + px(120.)
        );
        assert_eq!(overview_runner(&shell, id, cx), runner);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        cx.run_until_parked();
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
        cx.run_until_parked();
        assert_eq!(graph_height(cx), px(400.));
        click("overview-reload", cx);
        settle(&shell, cx, "the schema reload", schema_read(id));
        assert_ne!(overview_runner(&shell, id, cx), runner);
        assert_eq!(graph_height(cx), px(400.));
        drag_graph_edge(-80., cx);
        assert_eq!(graph_height(cx), px(320.));
    }
}

#[gpui::test]
fn a_quick_drag_uses_the_release_position_even_without_intermediate_moves(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
    settle(&shell, cx, "the schema read", schema_read(id));
    redraw(&shell, cx);
    let edge = cx.debug_bounds("overview-schema-resize").unwrap();
    let start = gpui::point(edge.center().x, edge.top() + px(2.));
    let end = gpui::point(start.x, start.y + px(73.));
    cx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(graph_height(cx), px(353.));

    // macOS can report the second click on press only.
    let position = cx.debug_bounds("overview-schema-resize").unwrap().center();
    cx.simulate_click(position, Modifiers::none());
    cx.simulate_event(gpui::MouseDownEvent {
        position,
        button: gpui::MouseButton::Left,
        modifiers: Modifiers::none(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_mouse_up(position, gpui::MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(graph_height(cx), px(280.));
}

#[gpui::test]
fn the_graph_divider_respects_the_window_and_each_open_database(cx: &mut TestAppContext) {
    let (Some((_a, first)), Some((_b, second))) = (copy_of("basic"), copy_of("basic.rl")) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &first, DatabaseTab::Overview, cx);
    settle(&shell, cx, "first schema", schema_read(id));
    redraw(&shell, cx);
    drag_graph_edge(-600., cx);
    assert_eq!(graph_height(cx), px(180.));
    click("overview-schema-resize", cx);
    cx.simulate_keystrokes("up down down");
    cx.run_until_parked();
    assert_eq!(graph_height(cx), px(212.));
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    assert_eq!(graph_height(cx), px(196.));
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    cx.run_until_parked();
    assert_eq!(graph_height(cx), px(280.));
    drag_graph_edge(1500., cx);
    let tall = graph_height(cx);
    assert!(tall > px(500.) && tall < cx.debug_bounds("overview").unwrap().size.height);
    assert!(
        cx.debug_bounds("overview-schema-resize").unwrap().bottom()
            <= cx.debug_bounds("overview").unwrap().bottom()
    );
    cx.simulate_resize(size(px(968.), px(584.)));
    cx.run_until_parked();
    assert!(graph_height(cx) < cx.debug_bounds("overview").unwrap().size.height);
    cx.simulate_resize(size(px(1280.), px(900.)));
    cx.run_until_parked();
    assert_eq!(graph_height(cx), tall);
    let other = open_on(&shell, &second, DatabaseTab::Overview, cx);
    settle(&shell, cx, "second schema", schema_read(other));
    redraw(&shell, cx);
    assert_eq!(graph_height(cx), px(280.));
    shell.update(cx, |s, cx| s.activate_database(id, cx));
    cx.run_until_parked();
    assert_eq!(graph_height(cx), tall);
}

#[gpui::test]
fn returning_to_the_schema_graph_keeps_the_height_but_drops_the_page_scroll(
    cx: &mut TestAppContext,
) {
    use relatitor_core::shell::Selected;

    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
    settle(&shell, cx, "the schema read", schema_read(id));
    redraw(&shell, cx);
    let original = cx.debug_bounds("overview-headline").unwrap().top();
    drag_graph_edge(1500., cx);
    let tall = graph_height(cx);
    assert!(cx.debug_bounds("overview-headline").unwrap().top() < original);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Schema, cx));
    cx.run_until_parked();
    shell.update(cx, |s, cx| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .select(Some(Selected::Label("Person".into())));
        s.show_selected_on_schema_graph(cx);
    });
    cx.run_until_parked();
    assert_eq!(
        cx.debug_bounds("overview-headline").unwrap().top(),
        original
    );
    assert_eq!(graph_height(cx), tall);
}

#[gpui::test]
fn the_schema_graph_draws_the_basic_schema(cx: &mut TestAppContext) {
    use relatitor_core::graph::NodePosition;
    use relatitor_core::graph::schema_view::schema_node_id;
    use relatitor_core::shell::Selected;

    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
        settle(&shell, cx, "the schema read", schema_read(id));
        redraw(&shell, cx);

        let model = overview_graph(&shell, id, cx);
        let person = schema_node_id("Person");
        let ids: Vec<&str> = model.nodes().iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["label:City", "label:Company", "label:Person"]);
        assert_eq!(model.relationships().len(), 3);
        let knows = model
            .relationships()
            .iter()
            .find(|r| r.rel_type == "KNOWS")
            .expect("KNOWS");
        assert_eq!((&knows.from, &knows.to), (&person, &person), "a loop");
        for (rel_type, to) in [("WORKS_AT", "Company"), ("LIVES_IN", "City")] {
            let rel = model
                .relationships()
                .iter()
                .find(|r| r.rel_type == rel_type)
                .unwrap();
            assert_eq!((&rel.from, &rel.to), (&person, &schema_node_id(to)));
        }
        let size = |label: &str| model.node(&schema_node_id(label)).unwrap().size;
        assert!(size("Person") > size("Company"), "30 people, 10 companies");

        // No surface in a headless window: the slot says so, with the tools.
        assert!(drawn("overview-schema-graph", cx));
        assert!(drawn("overview-schema-no-surface", cx), "{choice:?}");
        assert!(drawn("graph-tools", cx), "{choice:?}");
        assert!(!drawn("overview-schema-counting", cx));

        // What the inspector shows is mirrored on the schema graph.
        shell.update(cx, |s, cx| {
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .select(Some(Selected::Label("Person".into())));
            cx.notify();
        });
        cx.run_until_parked();
        let model = overview_graph(&shell, id, cx);
        assert_eq!(model.selection().nodes, std::slice::from_ref(&person));

        // Drawing again builds nothing new: a moved node stays where it is.
        shell.update(cx, |s, _| {
            let model = s
                .route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .graph_mut(DatabaseTab::Overview)
                .unwrap();
            model.record_moves(&[NodePosition {
                id: person.clone(),
                x: 1.,
                y: 2.,
            }]);
        });
        redraw(&shell, cx);
        assert!(
            overview_graph(&shell, id, cx)
                .node(&person)
                .unwrap()
                .pinned
                .is_some()
        );

        // Switching to Query and back keeps the Overview's graph.
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        redraw(&shell, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
        redraw(&shell, cx);
        assert_eq!(overview_graph(&shell, id, cx).nodes().len(), 3);

        // Reload reads the patterns again and builds the graph anew.
        let before = shell.read_with(cx, |s, _| s.overview.get(id).unwrap().schema.clone());
        click("overview-reload", cx);
        let after = shell.read_with(cx, |s, _| s.overview.get(id).unwrap().schema.clone());
        assert_ne!(before, after, "a new Overview reads the patterns again");
        settle(&shell, cx, "the reload", schema_read(id));
        redraw(&shell, cx);
        let model = overview_graph(&shell, id, cx);
        assert_eq!(model.nodes().len(), 3);
        assert!(model.node(&person).unwrap().pinned.is_none(), "a new graph");

        shell.update(cx, |s, cx| s.close_database(id, cx));
        settle(&shell, cx, "the close", |s, _| {
            s.workspace().get(id).is_none()
        });
    }
}

#[test]
fn the_schema_slot_says_why_there_is_no_graph() {
    use relatitor_core::catalog::LabelEntry;

    use super::schema_graph::{Empty, reason};

    let empty = CatalogState::Loaded(Box::new(super::nothing_yet()));
    let mut one = super::nothing_yet();
    one.labels.push(LabelEntry {
        name: "Person".into(),
        count: Count::Known(1),
        properties: Vec::new(),
    });
    let one = CatalogState::Loaded(Box::new(one));
    let running = RunState::Running {
        started: Instant::now(),
    };

    assert_eq!(
        reason(&empty, true, &RunState::Idle, false),
        Empty::NoLabels
    );
    assert_eq!(reason(&empty, false, &running, false), Empty::Counting);
    assert_eq!(reason(&one, true, &RunState::Idle, false), Empty::Counting);
    assert!(matches!(
        reason(&one, false, &RunState::Cancelled, false),
        Empty::Failed(_)
    ));
    assert_eq!(
        reason(&CatalogState::NotRead, false, &RunState::Idle, true),
        Empty::Counting
    );
    assert_eq!(
        reason(&CatalogState::NotRead, false, &RunState::Idle, false),
        Empty::NotRead
    );
    assert_eq!(
        reason(
            &CatalogState::Failed {
                cold: None,
                error: SessionError::Cancelled
            },
            false,
            &RunState::Idle,
            false
        ),
        Empty::NotRead
    );
}

#[test]
fn the_schema_fingerprint_follows_counts_and_patterns_and_the_colour_print_the_colours() {
    use relatitor_core::catalog::{LabelEntry, SchemaPattern};
    use relatitor_core::settings::{ColourSlot, LabelColours};

    use super::schema_graph::{colour_print, fingerprint};

    let mut catalog = super::nothing_yet();
    catalog.labels.push(LabelEntry {
        name: "Person".into(),
        count: Count::Known(30),
        properties: Vec::new(),
    });
    let patterns = vec![SchemaPattern::new("Person", "KNOWS", "Person")];
    let base = fingerprint(&catalog, &patterns);
    assert_eq!(base, fingerprint(&catalog, &patterns));

    let mut counted = catalog.clone();
    counted.labels[0].count = Count::Known(31);
    assert_ne!(base, fingerprint(&counted, &patterns));
    assert_ne!(base, fingerprint(&catalog, &[]));

    assert_eq!(colour_print(None), None, "not loaded yet");
    let colours: LabelColours = [("Person".to_owned(), ColourSlot::new(2).unwrap())]
        .into_iter()
        .collect();
    let coloured = colour_print(Some(&colours));
    assert!(coloured.is_some());
    assert_eq!(coloured, colour_print(Some(&colours.clone())));
    assert_ne!(coloured, colour_print(Some(&LabelColours::default())));
    let swapped: LabelColours = [("Person".to_owned(), ColourSlot::new(5).unwrap())]
        .into_iter()
        .collect();
    assert_ne!(coloured, colour_print(Some(&swapped)));
}

/// Criterion 2 of issue #19: a click on a schema node on the Overview's page
/// selects its label through the one selection source, and the inspector
/// shows that label's property rows with their types; a click on an arrow
/// selects its relationship type. The graph keeps the clicked node selected.
#[gpui::test]
fn a_schema_node_selected_on_the_page_fills_the_inspector_with_its_properties(
    cx: &mut TestAppContext,
) {
    use relatitor_core::graph::Selection;
    use relatitor_core::graph::schema_view::schema_node_id;
    use relatitor_core::inspect::type_details;
    use relatitor_core::shell::{Selected, SelectedElements};

    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        cx.simulate_resize(size(px(1280.), px(2400.)));
        let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
        settle(&shell, cx, "the schema read", schema_read(id));
        redraw(&shell, cx);

        let person = schema_node_id("Person");
        shell.update(cx, |s, cx| {
            s.record_page_selection(
                id,
                DatabaseTab::Overview,
                Selection::of_nodes([person.clone()]),
                cx,
            )
        });
        redraw(&shell, cx);
        let selected = shell.read_with(cx, |s, _| s.route.selected_elements().clone());
        assert_eq!(
            selected,
            SelectedElements::one(Selected::Label("Person".into())),
            "a schema node is its label, not a node with the id {person}"
        );
        assert!(drawn("inspector-type", cx), "{choice:?}");
        assert!(drawn("inspector-type-count", cx), "{choice:?}");

        let details = shell.read_with(cx, |s, _| {
            let catalog = s.workspace().get(id).unwrap().catalog().catalog().cloned();
            type_details(&catalog.expect("loaded"), &Selected::Label("Person".into()))
                .expect("Person is in the catalog")
        });
        let names: Vec<&str> = details.properties.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["active", "age", "id", "name"]);
        for property in &details.properties {
            assert!(!property.types.is_empty(), "{} has a type", property.name);
            let selector: &'static str =
                Box::leak(format!("inspector-type-property-{}", property.name).into_boxed_str());
            assert!(drawn(selector, cx), "{selector} in {choice:?}");
        }
        let id_row = details.properties.iter().find(|p| p.name == "id").unwrap();
        assert!(
            id_row.types.iter().any(|t| t.starts_with("INTEGER")),
            "{id_row:?}"
        );
        let name_row = details
            .properties
            .iter()
            .find(|p| p.name == "name")
            .unwrap();
        assert!(
            name_row.types.iter().any(|t| t.starts_with("STRING")),
            "{name_row:?}"
        );

        // The page's selection stays as clicked: the mirror agrees with it.
        let model = overview_graph(&shell, id, cx);
        assert_eq!(model.selection().nodes, std::slice::from_ref(&person));

        // An arrow is its relationship type.
        let works_at = model
            .relationships()
            .iter()
            .find(|r| r.rel_type == "WORKS_AT")
            .unwrap()
            .id
            .clone();
        shell.update(cx, |s, cx| {
            s.record_page_selection(
                id,
                DatabaseTab::Overview,
                Selection {
                    nodes: Vec::new(),
                    relationships: vec![works_at.clone()],
                },
                cx,
            )
        });
        redraw(&shell, cx);
        let selected = shell.read_with(cx, |s, _| s.route.selected_elements().clone());
        assert_eq!(
            selected,
            SelectedElements::one(Selected::RelationshipType("WORKS_AT".into()))
        );
        assert!(drawn("inspector-type", cx), "{choice:?}");

        shell.update(cx, |s, cx| s.close_database(id, cx));
        settle(&shell, cx, "the close", |s, _| {
            s.workspace().get(id).is_none()
        });
    }
}

/// A schema node takes its label's saved colour slot (issue #30, ADR-0017),
/// the one the Query graph, the table's chips and the inspector's chips take
/// (`graph::style::label_slot`); a label with no saved slot is neutral. A
/// change of slot restyles the graph in place: a moved node stays.
#[gpui::test]
fn a_schema_node_takes_its_labels_saved_slot(cx: &mut TestAppContext) {
    use relatitor_core::graph::schema_view::schema_node_id;
    use relatitor_core::graph::style::label_slot;
    use relatitor_core::graph::{LABEL_SLOTS, NodePosition};
    use relatitor_core::settings::{ColourSlot, DatabasePreferences};
    use relatitor_core::shell::PreferencesState;

    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Overview, cx);
    settle(&shell, cx, "the schema read", schema_read(id));
    redraw(&shell, cx);

    // With no settings store the defaults load, and the labels take the free
    // slots by node count: every schema node has its label's slot.
    let model = overview_graph(&shell, id, cx);
    let colours = shell.read_with(cx, |s, _| {
        s.workspace().get(id).unwrap().label_colours().cloned()
    });
    let colours = colours.expect("the preferences are loaded");
    for node in model.nodes() {
        assert_eq!(
            node.slot,
            label_slot(Some(&colours), &node.labels),
            "{}",
            node.id
        );
        assert!(node.slot < LABEL_SLOTS, "{} has a slot", node.id);
    }

    // Saved slots: Person in slot 6, City in slot 1, Company with none.
    let person = schema_node_id("Person");
    shell.update(cx, |s, _| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .graph_mut(DatabaseTab::Overview)
            .unwrap()
            .record_moves(&[NodePosition {
                id: person.clone(),
                x: 1.,
                y: 2.,
            }]);
    });
    let mut prefs = DatabasePreferences::default();
    prefs
        .label_colours
        .assign("Person", ColourSlot::new(6).unwrap());
    prefs
        .label_colours
        .assign("City", ColourSlot::new(1).unwrap());
    // Company is neutral by hand, so it does not take a free slot back.
    prefs
        .graph_style
        .labels
        .entry("Company".into())
        .or_default()
        .neutral = true;
    let saved = prefs.label_colours.clone();
    shell.update(cx, |s, cx| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .set_preferences(PreferencesState::Loaded(Box::new(prefs)));
        cx.notify();
    });
    redraw(&shell, cx);

    let model = overview_graph(&shell, id, cx);
    let slot = |label: &str| model.node(&schema_node_id(label)).unwrap().slot;
    assert_eq!(slot("Person"), ColourSlot::new(6).unwrap().graph_slot());
    assert_eq!(slot("City"), ColourSlot::new(1).unwrap().graph_slot());
    assert_eq!(slot("Company"), LABEL_SLOTS, "no saved slot: neutral");
    for node in model.nodes() {
        assert_eq!(node.slot, label_slot(Some(&saved), &node.labels));
    }
    assert!(
        model.node(&person).unwrap().pinned.is_some(),
        "restyled in place: the moved node stays"
    );
}

#[test]
fn the_schema_failure_reads_as_words() {
    use super::schema_graph::failure;

    assert_eq!(failure(&RunState::Idle), None);
    assert!(
        failure(&RunState::Cancelled)
            .unwrap()
            .starts_with("Reading the schema was stopped.")
    );
    assert!(
        failure(&RunState::TimedOut {
            limit: Duration::from_secs(30)
        })
        .unwrap()
        .contains("after 30 s")
    );
    let failed = failure(&RunState::Failed(SessionError::Engine {
        message: "boom".into(),
    }))
    .unwrap();
    assert!(failed.ends_with("Reload to read it again."), "{failed}");
}

#[test]
fn skipped_checks_summarise_reasons_without_repeating_index_names() {
    let mut skipped = vec![format!("Index {} (time limit)", "x".repeat(500)); 70];
    assert_eq!(skipped_summary(&skipped), "70 checks skipped · time limit");
    skipped.push("Index A (read failed)".into());
    skipped.push("Vector B (dimension unavailable)".into());
    assert_eq!(
        skipped_summary(&skipped),
        "72 checks skipped · dimension unavailable (1) · read failed (1) · time limit (70)"
    );
}

#[gpui::test]
fn many_findings_page_without_burying_indexes_and_keep_their_evidence(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("basic.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    cx.simulate_resize(size(px(968.), px(1800.)));
    let id = open_on(&shell, &path, DatabaseTab::Overview, cx);
    settle(&shell, cx, "the checks", loaded(id));
    shell.update(cx, |s, cx| {
        s.toggle_panel(crate::shell::Side::Right, cx);
        let tab = s.overview.get_mut(id).unwrap();
        tab.checked = true;
        tab.skipped = (0..70)
            .map(|ix| format!("Index message_property_{ix} on Message (time limit)"))
            .collect();
        tab.findings = (0..43)
            .map(|ix| {
                let mut item = finding(
                    FindingKind::MissingProperty,
                    &format!("key{ix}"),
                    "Message",
                    7,
                );
                item.evidence.statement = format!("RETURN {ix} LIMIT 1");
                item
            })
            .collect();
        cx.notify();
    });
    redraw(&shell, cx);
    let top = cx.debug_bounds("overview-findings").unwrap().top();
    let indexes = cx.debug_bounds("overview-indexes").unwrap();
    assert!(
        indexes.top() - top < px(700.),
        "indexes follow one short page"
    );
    assert!(drawn("overview-finding-0", cx));
    assert!(!drawn("overview-finding-4", cx));
    assert!(drawn("overview-skipped", cx));
    assert!(!drawn("overview-skipped-list", cx));
    click("overview-skipped-toggle", cx);
    let list = cx.debug_bounds("overview-skipped-list").unwrap();
    assert!(list.size.height > px(0.) && list.size.height <= px(144.));
    click("overview-skipped-toggle", cx);
    assert!(!drawn("overview-skipped-list", cx));
    for _ in 0..10 {
        click("overview-findings-next", cx);
    }
    assert!(drawn("overview-finding-42", cx));
    assert!(!drawn("overview-finding-0", cx));
    click("overview-findings-previous", cx);
    assert!(drawn("overview-finding-39", cx));
    click("overview-findings-next", cx);
    click("overview-dismiss-40", cx);
    assert!(!drawn("overview-finding-40", cx));
    click("overview-open-evidence-42", cx);
    let shown = query_tab(&shell, id, cx);
    assert_eq!(shown.statement, "RETURN 42 LIMIT 1");
    assert!(shown.idle && shown.empty);
}

#[gpui::test]
fn findings_can_be_dismissed_and_restored_and_skips_are_visible(cx: &mut TestAppContext) {
    let Some((_dir, path)) = copy_of("vectors.rl") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        cx.simulate_resize(size(px(1280.), px(1300.)));
        let id = open_on(&shell, &path, DatabaseTab::Overview, cx);
        settle(&shell, cx, "the value checks", loaded(id));
        redraw(&shell, cx);
        assert!(drawn("overview-dismiss-0", cx));
        click("overview-dismiss-0", cx);
        assert!(!drawn("overview-dismiss-0", cx));
        assert!(drawn("overview-dismiss-1", cx));
        click("overview-restore", cx);
        assert!(drawn("overview-dismiss-0", cx));
        shell.update(cx, |s, cx| {
            s.overview.get_mut(id).unwrap().skipped = vec!["Other label (time limit)".into()];
            cx.notify();
        });
        redraw(&shell, cx);
        assert!(drawn("overview-skipped", cx));
        assert!(!drawn("overview-skipped-toggle", cx));
        click("overview-open-evidence-0", cx);
        let shown = query_tab(&shell, id, cx);
        assert_eq!(shown.tab, DatabaseTab::Query);
        assert_eq!(shown.params[0].0, "ids");
        assert_eq!(shown.params[0].1, ParamKind::Json);
        assert!(shown.idle && shown.empty);
    }
}
