//! The Raw view, headless (issue #28): a statement run on a copy of the
//! `basic` fixture, shown as Raw, folded, searched and copied. No graph
//! surface is made (`SurfacePolicy::Never`), so these run on every platform
//! in CI. A missing fixture skips the test with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`.
//!
//! The helpers are small copies of those in `tabs/query/tests.rs`, kept here
//! so that this file is the only test file the issue touches.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, TestAppContext, VisualTestContext, px, size};
use relatitor_core::query::RunKind;
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseId, DatabaseRef, DatabaseTab, OpenState, ResultSlot};

use super::super::ResultView;
use crate::query_runner::POLL_INTERVAL;
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::ui;

const PATIENCE: Duration = Duration::from_secs(60);

const PEOPLE: &str = "MATCH (n:Person) RETURN n.name AS name, n.id AS id LIMIT 5";

fn open_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            relatitor_core::shell::ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

/// A temporary folder, removed when dropped.
struct TempFolder(PathBuf);

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of `basic.rl` in a temporary folder, or None, with a message, when
/// the fixtures are not built.
fn basic_copy() -> Option<(TempFolder, PathBuf)> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the app crate is two folders below the repository root")
        .join("fixtures")
        .join("out")
        .join("basic.rl");
    if !fixture.exists() {
        let reason = "fixture `basic.rl` has not been built; run scripts/build-fixtures.sh";
        if std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1") {
            panic!("{reason} (RELATITOR_REQUIRE_FIXTURES=1)");
        }
        eprintln!("SKIPPED: {reason}");
        return None;
    }
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("relatitor-raw-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temporary folder");
    let path = dir.join("basic.rl");
    std::fs::copy(&fixture, &path).expect("copy the fixture");
    Some((TempFolder(dir), path))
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

/// Opens `path`, shows its Query tab, runs `statement` and waits for the
/// result and the Raw view's index.
fn run_on(
    shell: &Entity<Shell>,
    path: &Path,
    statement: &str,
    kind: RunKind,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
        })
    });
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    cx.run_until_parked();
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).expect("the Query tab").editor.clone();
        editor.update(cx, |e, cx| e.set_text(statement, cx));
        s.run_query(id, kind, cx);
    });
    settle(cx, |cx| {
        shell.read_with(cx, |s, _| {
            !matches!(s.workspace().get(id).unwrap().result(), ResultSlot::Empty)
                && s.query.get(id).unwrap().views.raw.is_ready()
        })
    });
    id
}

fn show_raw(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.show_result_view(id, ResultView::Raw, cx));
    cx.run_until_parked();
}

fn drawn(selector: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds(selector).is_some()
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui::test]
fn copy_all_gives_json_whose_rows_are_the_tables(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = run_on(&shell, &path, PEOPLE, RunKind::Run, cx);
    show_raw(&shell, id, cx);
    for selector in [
        "raw-view",
        "raw-bar",
        "raw-search",
        "raw-match-count",
        "raw-previous",
        "raw-next",
        "raw-fold-all",
        "raw-unfold-all",
        "raw-copy-all",
        "raw-lines",
        "raw-fold-0",
    ] {
        assert!(drawn(selector, cx), "{selector} is drawn");
    }

    shell.update(cx, |s, cx| super::copy_all(s, id, cx));
    let text = clipboard(cx).expect("Copy all puts text on the clipboard");
    assert!(!text.contains('\r'), "lines end in \\n on every platform");
    let copied: serde_json::Value = serde_json::from_str(&text).expect("the JSON parses");

    let ResultSlot::Ready(result) =
        shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone())
    else {
        panic!("a result");
    };
    let rows = result.output.rows().expect("rows");
    assert!(!rows.rows.is_empty(), "the fixture has people");
    // The rows the table draws, value for value.
    assert_eq!(copied["rows"], rows.to_json()["rows"]);
    assert_eq!(copied, rows.to_json());
    assert_eq!(copied["columns"][0]["name"], "name");
    assert_eq!(copied["columns"][1]["name"], "id");

    let message = shell.read_with(cx, |s, _| s.status_bar().message(s.route()).cloned());
    let message = message.expect("a status bar message");
    assert!(
        message.text.starts_with("Copied the result's JSON"),
        "{}",
        message.text
    );
}

#[gpui::test]
fn raw_actions_fit_between_both_panels_at_compact_widths(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = run_on(&shell, &path, PEOPLE, RunKind::Run, cx);
    show_raw(&shell, id, cx);
    for (width, height) in [(1172., 762.), (968., 584.)] {
        cx.simulate_resize(size(px(width), px(height)));
        for params in [false, true] {
            shell.update(cx, |s, cx| {
                s.query.get_mut(id).unwrap().params.set_open(params);
                cx.notify();
            });
            cx.run_until_parked();
            let bar = cx.debug_bounds("raw-bar").unwrap();
            let search = cx.debug_bounds("raw-search").unwrap();
            let next = cx.debug_bounds("raw-next").unwrap();
            let fold = cx.debug_bounds("raw-fold-all").unwrap();
            let unfold = cx.debug_bounds("raw-unfold-all").unwrap();
            let copy = cx.debug_bounds("raw-copy-all").unwrap();
            assert!(bar.left() >= cx.debug_bounds("sidebar").unwrap().right());
            assert!(bar.right() <= cx.debug_bounds("right-panel").unwrap().left());
            assert!(search.size.width >= px(100.), "{search:?}");
            assert!(next.right() <= fold.left() || next.bottom() <= fold.top());
            assert!(fold.right() <= unfold.left() && unfold.right() <= copy.left());
            assert!(copy.right() <= bar.right() - px(11.), "{copy:?} in {bar:?}");
            assert!(copy.bottom() <= bar.bottom());
            cx.simulate_click(copy.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            assert!(clipboard(cx).is_some_and(|text| text.contains("\"rows\"")));
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(String::new()));
        }
    }
}

#[gpui::test]
fn folding_and_search_change_the_lines_shown(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = run_on(&shell, &path, PEOPLE, RunKind::Run, cx);
    show_raw(&shell, id, cx);
    let lines = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.raw.line_count())
    };
    let all = lines(cx);
    assert!(all > 10, "{all} lines");

    // The outermost value folds to one line, and opens again.
    shell.update(cx, |s, cx| super::toggle_fold(s, id, 0, cx));
    assert_eq!(lines(cx), 1);
    shell.update(cx, |s, cx| super::toggle_fold(s, id, 0, cx));
    assert_eq!(lines(cx), all);

    // Fold all leaves the envelope's own members, each on one line.
    shell.update(cx, |s, cx| super::refold(s, id, cx, |d| d.fold_all()));
    let folded = lines(cx);
    assert!(folded < all && folded > 2, "{folded} lines");

    // A search reveals its first match and counts them.
    shell.update(cx, |s, cx| super::search(s, id, "  ID ", cx));
    let (matches, current) = shell.read_with(cx, |s, _| {
        let (m, c) = s.query.get(id).unwrap().views.raw.matches();
        (m.to_vec(), c)
    });
    assert!(!matches.is_empty(), "the column named id is found");
    assert_eq!(current, 0);
    assert!(lines(cx) > folded, "the first match was unfolded");

    // Next and previous wrap round.
    shell.update(cx, |s, cx| super::step(s, id, -1, cx));
    let current = shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.raw.matches().1);
    assert_eq!(current, matches.len() - 1);
    shell.update(cx, |s, cx| super::step(s, id, 1, cx));
    let current = shell.read_with(cx, |s, _| s.query.get(id).unwrap().views.raw.matches().1);
    assert_eq!(current, 0);

    shell.update(cx, |s, cx| {
        super::search(s, id, "no such text anywhere", cx)
    });
    let (none, _) = shell.read_with(cx, |s, _| {
        let (m, c) = s.query.get(id).unwrap().views.raw.matches();
        (m.len(), c)
    });
    assert_eq!(none, 0);
    cx.run_until_parked();
    assert!(drawn("raw-match-count", cx));
}

#[gpui::test]
fn an_explain_shows_its_plan_as_json(cx: &mut TestAppContext) {
    let Some((_dir, path)) = basic_copy() else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = run_on(&shell, &path, PEOPLE, RunKind::Explain, cx);
    show_raw(&shell, id, cx);
    assert!(drawn("raw-lines", cx));
    shell.update(cx, |s, cx| super::copy_all(s, id, cx));
    let copied: serde_json::Value =
        serde_json::from_str(&clipboard(cx).expect("text")).expect("the JSON parses");
    assert!(copied["plan"]["root"]["name"].is_string(), "{copied}");
    assert!(copied["notifications"].is_array());
    assert!(copied.get("rows").is_none());
}

#[test]
fn sizes_and_counts_read_as_words() {
    assert_eq!(super::size_text(1), "1 byte");
    assert_eq!(super::size_text(812), "812 bytes");
    assert_eq!(super::size_text(14_200), "14 KB");
    assert_eq!(super::size_text(5_240_000), "5.2 MB");
    assert_eq!(super::match_text(false, 3, 0), "");
    assert_eq!(super::match_text(true, 0, 0), "No matches");
    assert_eq!(super::match_text(true, 17, 2), "3 of 17");
    assert_eq!(super::match_text(true, 12_000, 0), "1 of 12,000");
}
