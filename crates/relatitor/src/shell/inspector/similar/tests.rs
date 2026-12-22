//! Find similar in the inspector, headless (issue #52). No graph surface is
//! made (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests copy `vectors.rl` or `findings.rl` from `fixtures/out`
//! into a temporary folder first. CI builds the fixtures and sets
//! `RELATITOR_REQUIRE_FIXTURES=1`; elsewhere a missing fixture skips the test
//! with a message. The helpers are this module's own, so the inspector's test
//! file stays as it is.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::inspect::similar::{DEFAULT_NEIGHBOURS, SCORE_SCALE_NOTE};
use relatitor_core::result::Value;
use relatitor_core::session::{Namespace, Params, RunOptions};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, Selected, ShellLayout,
};

use super::*;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

const PATIENCE: Duration = Duration::from_secs(60);

#[test]
fn the_button_says_why_it_is_off() {
    assert_eq!(
        disabled_reason(None),
        Some("Looking for vector indexes in the catalog…")
    );
    assert_eq!(
        disabled_reason(Some(&[])),
        Some("No vector index covers this node's labels")
    );
    let one = VectorIndexChoice {
        index: "i".into(),
        label: "L".into(),
        property: "p".into(),
    };
    assert_eq!(disabled_reason(Some(&[one])), None);
}

#[test]
fn the_run_line_says_how_a_search_ended_with_words() {
    use relatitor_core::session::SessionError;
    assert_eq!(run_line(&RunState::Idle, 0), None);
    assert_eq!(
        run_line(
            &RunState::Finished {
                took: Duration::ZERO
            },
            3
        ),
        None
    );
    let (_, tone, text) = run_line(
        &RunState::Finished {
            took: Duration::ZERO,
        },
        0,
    )
    .unwrap();
    assert_eq!(
        (tone, text.as_str()),
        (LineTone::Muted, "No neighbours found.")
    );
    let (glyph, _, text) = run_line(&RunState::Cancelled, 0).unwrap();
    assert_eq!(glyph, Icon::Stop);
    assert!(text.starts_with("Stopped"));
    let (glyph, tone, text) = run_line(
        &RunState::TimedOut {
            limit: Duration::from_secs(30),
        },
        0,
    )
    .unwrap();
    assert_eq!((glyph, tone), (Icon::Warning, LineTone::Warn));
    assert_eq!(text, "The search stopped after 30 s, the timeout.");
    let (glyph, tone, text) = run_line(
        &RunState::Failed(SessionError::Engine {
            message: "IndexDoesNotExist: x".into(),
        }),
        0,
    )
    .unwrap();
    assert_eq!((glyph, tone), (Icon::Error, LineTone::Danger));
    assert!(text.contains("IndexDoesNotExist"));
    assert!(progress_text(false, 1.25).starts_with("Searching… 1.2 s"));
    assert_eq!(progress_text(true, 2.0), "Stopping… 2.0 s");
}

#[test]
fn compare_keeps_the_last_two_picks() {
    assert_eq!(compare_tag(&[3, 1], 3), Some("A"));
    assert_eq!(compare_tag(&[3, 1], 1), Some("B"));
    assert_eq!(compare_tag(&[3, 1], 2), None);
}

fn open_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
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
    // Tall, so the whole section is drawn in the panel.
    cx.simulate_resize(size(px(1280.), px(3200.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A temporary folder, removed when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("relatitor-similar-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of fixture `name`'s `.rl` file in a temporary folder, or None, with
/// a message, when the fixtures are not built.
fn fixture_copy(name: &str) -> Option<(TempFolder, PathBuf)> {
    let file = format!("{name}.rl");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join(&file);
    if !fixture.exists() {
        let reason = format!("fixture `{file}` has not been built; run scripts/build-fixtures.sh");
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    let dir = TempFolder::new();
    let path = dir.0.join(&file);
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((dir, path))
}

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
        assert!(started.elapsed() < PATIENCE, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens the store at `path`, shows its Query tab, and waits for its catalog,
/// which says which labels have a vector index.
fn open(shell: &Entity<Shell>, path: &Path, cx: &mut VisualTestContext) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(shell, cx, "the store opens", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() != &OpenState::Opening)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .map(|db| db.state().clone())),
        Some(OpenState::Open)
    );
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    shell.update(cx, |s, cx| crate::shell::tabs::ensure_catalog(s, id, cx));
    settle(shell, cx, "the catalog loads", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.catalog().is_loaded())
    });
    id
}

/// The element id of the node with `label` whose `key` property is `value`.
fn node_where(
    shell: &Entity<Shell>,
    id: DatabaseId,
    label_statement: &str,
    value: i64,
    cx: &mut VisualTestContext,
) -> i64 {
    let pending = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.session())
            .expect("an open session")
            .run(
                label_statement,
                Params::from([("n".to_owned(), Value::Integer(value))]),
                RunOptions::default(),
            )
    });
    match pending.wait().expect("the test statement runs").rows[0][0] {
        Value::Integer(n) => n,
        ref other => panic!("not an id: {other:?}"),
    }
}

const ITEM: &str = "MATCH (i:Item) WHERE i.id = $n RETURN id(i) LIMIT 1";

/// Selects node `node` and waits for the inspector to read it.
fn select_node(shell: &Entity<Shell>, id: DatabaseId, node: i64, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| {
        if let Some(db) = s.route.workspace_mut().get_mut(id) {
            db.select(Some(Selected::Node(node.to_string().into())));
        }
        cx.notify();
    });
    settle(shell, cx, "the inspector reads the node", |s, cx| {
        s.inspector
            .get(id)
            .is_some_and(|state| !state.is_busy(cx) && matches!(state.details(), Details::Node(_)))
    });
}

fn drawn(selector: &str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .is_some()
}

fn click(selector: &str, cx: &mut VisualTestContext) {
    let bounds = cx
        .debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
        .unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Waits until the search of database `id` has ended.
fn searched(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    settle(shell, cx, "the search ends", |s, cx| {
        s.similar.get(id).is_some_and(|state| {
            !state.is_busy(cx) && !matches!(state.runner.read(cx).state(), RunState::Idle)
        })
    });
}

fn hit_ids(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<i64> {
    shell.read_with(cx, |s, _| {
        s.similar
            .get(id)
            .map(|state| {
                state
                    .hits
                    .iter()
                    .map(|hit| match hit.node.properties.get("id") {
                        Some(Value::Integer(n)) => *n,
                        other => panic!("an item without an id: {other:?}"),
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

#[gpui::test]
fn the_button_is_on_for_an_indexed_label_and_off_for_others(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("findings") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let sensor = node_where(
        &shell,
        id,
        "MATCH (s:Sensor) RETURN id(s) ORDER BY id(s) LIMIT 1",
        0,
        cx,
    );
    let reading = node_where(
        &shell,
        id,
        "MATCH (r:Reading) RETURN id(r) ORDER BY id(r) LIMIT 1",
        0,
        cx,
    );

    // A reading has no vector index: the button is drawn, off, and a click
    // does nothing.
    select_node(&shell, id, reading, cx);
    assert!(drawn("inspector-find-similar", cx));
    click("inspector-find-similar", cx);
    assert!(shell.read_with(cx, |s, _| s.similar.get(id).is_none()));
    assert!(!drawn("similar", cx));

    // A sensor has `sensor_embedding`: the click opens the section and runs.
    select_node(&shell, id, sensor, cx);
    click("inspector-find-similar", cx);
    assert!(shell.read_with(cx, |s, _| s.similar.get(id).is_some()));
    searched(&shell, id, cx);
    assert!(drawn("similar", cx));
    assert!(drawn("similar-choice", cx));

    // Another element closes it.
    select_node(&shell, id, reading, cx);
    assert!(shell.read_with(cx, |s, _| s.similar.get(id).is_none()));
}

#[gpui::test]
fn a_search_lists_the_neighbours_in_order_with_the_scale_and_the_statement(
    cx: &mut TestAppContext,
) {
    let Some((_dir, path)) = fixture_copy("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let item0 = node_where(&shell, id, ITEM, 0, cx);
    select_node(&shell, id, item0, cx);
    click("inspector-find-similar", cx);
    searched(&shell, id, cx);

    // The order the core test checks against a brute-force cosine.
    let ids = hit_ids(&shell, id, cx);
    assert_eq!(ids.len(), DEFAULT_NEIGHBOURS);
    assert_eq!(&ids[..3], &[18, 17, 10]);
    let scores: Vec<f64> = shell.read_with(cx, |s, _| {
        s.similar
            .get(id)
            .unwrap()
            .hits
            .iter()
            .map(|h| h.score)
            .collect()
    });
    assert!(scores.windows(2).all(|w| w[0] >= w[1]), "{scores:?}");
    for at in 0..DEFAULT_NEIGHBOURS {
        assert!(drawn(&format!("similar-hit-{at}"), cx), "hit {at} is drawn");
        assert!(drawn(&format!("similar-score-{at}"), cx));
    }
    assert!(drawn("similar-scale", cx));
    assert!(SCORE_SCALE_NOTE.contains("rebounded cosine"));
    assert!(!drawn("similar-warning", cx), "item 0 is dense");
    assert!(!drawn("similar-outcome", cx));

    // The statement that ran is drawn, and Copy gives the core's text.
    assert!(drawn("similar-statement", cx));
    click("similar-copy-statement", cx);
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default();
    assert_eq!(copied, relatitor_core::inspect::similar::FIND_SIMILAR);

    // Fewer, then Run again: five.
    click("similar-fewer", cx);
    click("similar-run", cx);
    searched(&shell, id, cx);
    assert_eq!(hit_ids(&shell, id, cx).len(), 5);

    // Compare: two picks draw the overlaid profile.
    assert!(!drawn("similar-compare", cx));
    click("similar-hit-0", cx);
    click("similar-hit-1", cx);
    assert!(drawn("similar-compare", cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.similar.get(id).unwrap().compare.clone()),
        vec![0, 1]
    );
}

#[gpui::test]
fn stop_ends_a_search_cancelled_with_no_hits(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let item0 = node_where(&shell, id, ITEM, 0, cx);
    select_node(&shell, id, item0, cx);
    // A statement that runs until it is stopped, queued first, so the search
    // waits behind it and is still running when Stop is pressed.
    let blocker = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.session())
            .expect("an open session")
            .run(
                "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
                Params::new(),
                RunOptions {
                    timeout: Some(Duration::from_secs(120)),
                    row_limit: None,
                    safe_mode: Some(true),
                    namespace: Namespace::Data,
                },
            )
    });
    click("inspector-find-similar", cx);
    assert!(shell.read_with(cx, |s, cx| s.similar.get(id).unwrap().is_busy(cx)));
    assert!(drawn("similar-progress", cx));
    click("similar-stop", cx);
    blocker.cancel_token().cancel();
    searched(&shell, id, cx);
    let (state, hits) = shell.read_with(cx, |s, cx| {
        let similar = s.similar.get(id).unwrap();
        (similar.runner.read(cx).state().clone(), similar.hits.len())
    });
    assert_eq!(state, RunState::Cancelled);
    assert_eq!(hits, 0);
    assert!(drawn("similar-outcome", cx));
    assert!(!drawn("similar-hits", cx));
    let _ = blocker.wait();
}

#[gpui::test]
fn the_all_zero_item_shows_the_warning(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let zero = node_where(&shell, id, ITEM, 19, cx);
    select_node(&shell, id, zero, cx);
    click("inspector-find-similar", cx);
    searched(&shell, id, cx);
    assert!(drawn("similar-warning", cx));
    assert!(drawn("similar-outcome", cx), "no neighbours, said in words");
    assert!(hit_ids(&shell, id, cx).is_empty());

    let sparse = node_where(&shell, id, ITEM, 18, cx);
    select_node(&shell, id, sparse, cx);
    click("inspector-find-similar", cx);
    searched(&shell, id, cx);
    assert!(drawn("similar-warning", cx), "the sparse item warns too");
    assert_eq!(hit_ids(&shell, id, cx).len(), DEFAULT_NEIGHBOURS);
}

#[gpui::test]
fn show_as_graph_and_select_all_use_the_hits(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let item0 = node_where(&shell, id, ITEM, 0, cx);
    select_node(&shell, id, item0, cx);
    click("inspector-find-similar", cx);
    searched(&shell, id, cx);
    let graph_nodes = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            s.workspace()
                .get(id)
                .and_then(|db| db.graph(DatabaseTab::Query))
                .map_or(0, |m| m.nodes().len())
        })
    };
    assert_eq!(graph_nodes(&shell, cx), 0);
    click("similar-show-graph", cx);
    // The node and its ten neighbours.
    assert_eq!(graph_nodes(&shell, cx), 1 + DEFAULT_NEIGHBOURS);

    click("similar-select-all", cx);
    let selected = shell.read_with(cx, |s, _| s.route.selected_elements().clone());
    assert_eq!(selected.len(), DEFAULT_NEIGHBOURS);
    assert!(drawn("inspector-many-count", cx));
    // The section belonged to the one node.
    assert!(shell.read_with(cx, |s, _| s.similar.get(id).is_none()));
}

#[gpui::test]
fn the_action_runs_find_similar_for_the_selected_node(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let item0 = node_where(&shell, id, ITEM, 0, cx);
    select_node(&shell, id, item0, cx);
    shell.update(cx, |s, cx| s.find_similar_selected(cx));
    searched(&shell, id, cx);
    assert_eq!(hit_ids(&shell, id, cx).len(), DEFAULT_NEIGHBOURS);
    let entry = crate::shell::registry::registry()
        .get("inspector.find_similar")
        .expect("registered");
    assert_eq!(
        entry.maps_to,
        crate::shell::registry::MapsTo::Relate("db.index.vector.queryNodes")
    );
}
