//! Run the same virtualized table in both palettes. One test injects a large
//! snapshot, the other reads real fixture copies and the settings store.

mod fleet_accessibility;
mod fleet_context_list;
mod fleet_context_setup;

use gpui::{Modifiers, TestAppContext, VisualTestContext, size};
use relatitor_core::fleet::Row;
use relatitor_core::session::StoreForm;
use relatitor_core::settings::{SettingsStore, ThemeChoice};
use relatitor_core::shell::ShellLayout;
use std::fs;

use super::*;
use crate::shell::{SurfacePolicy, key_bindings};
use crate::{theme, ui};

use crate::shell::store;

pub(super) struct Temp(pub(super) PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn window(
    choice: ThemeChoice,
    store: Option<SettingsStore>,
    cx: &mut TestAppContext,
) -> (Entity<Shell>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        let mut shell = Shell::new(
            ShellLayout::default(),
            store,
            SurfacePolicy::Never,
            window,
            cx,
        );
        shell.load_recents(cx);
        shell
    });
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.run_until_parked();
    (shell, cx)
}

pub(super) fn click(cx: &mut VisualTestContext, target: &'static str, shift: bool) {
    let at = cx
        .debug_bounds(target)
        .unwrap_or_else(|| panic!("{target} missing"))
        .center();
    cx.simulate_click(
        at,
        Modifiers {
            shift,
            ..Modifiers::none()
        },
    );
    cx.run_until_parked();
}

#[test]
fn compare_keeps_distinct_identities_for_shared_names_and_prefixes() {
    let a = compare::identity(0, "simon-willison-2.0-bolt-extracted.rl");
    let b = compare::identity(1, "simon-willison-2.0-bolt-fixed.rl");
    assert_eq!(a, "A · simon-willison-2.0-bolt-extracted.rl");
    assert_eq!(b, "B · simon-willison-2.0-bolt-fixed.rl");
    assert_ne!(
        compare::identity(0, "book.rl"),
        compare::identity(1, "book.rl")
    );
}

#[test]
fn a_recent_is_named_after_its_file_or_folder() {
    assert_eq!(recent_name(Path::new("/data/movies.rl")), "movies.rl");
    assert_eq!(recent_name(Path::new("/data/movies")), "movies");
    assert_eq!(recent_name(Path::new("/")), "/");
}

#[gpui::test]
fn a_long_recent_keeps_its_icon_insets_and_full_keyboard_label(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let path = PathBuf::from("/data/simon-willison-2.0-bolt-extracted.rl");
        shell.update(cx, |s, cx| {
            s.recents = vec![path.clone()];
            cx.notify();
        });
        cx.run_until_parked();
        let chip = cx.debug_bounds("recent-0").unwrap();
        let label = cx.debug_bounds("fleet-recent-0-label").unwrap();
        assert!(chip.size.width <= px(196.));
        assert!(label.left() >= chip.left() + px(26.));
        assert!(label.right() <= chip.right() - px(8.));
        assert!(label.size.width > px(130.));
        for _ in 0..24 {
            if cx.debug_bounds("fleet-recent-0-full-label").is_some() {
                break;
            }
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("fleet-recent-0-full-label").is_some());
        assert!(shell.read_with(cx, |s, _| s.workspace().is_empty()));
    }
}

#[gpui::test]
fn fleet_totals_wrap_as_whole_cards_with_ask_and_preview_visible(cx: &mut TestAppContext) {
    use relatitor_core::{
        catalog::ColdCatalog,
        engine::{ENGINE_VERSION, StoreMetadata},
        session::{Location, SnapshotFormat, Store},
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let path = PathBuf::from("large.rl");
        let row = Row {
            form: StoreForm::Bundle,
            status: Status::Idle,
            group: "large".into(),
            tags: vec![],
            cached_while_locked: false,
            context: Default::default(),
            metadata: Some(
                StoreMetadata {
                    store: Store {
                        location: Location::path(&path),
                        form: StoreForm::Bundle,
                        snapshot_format: Some(SnapshotFormat::Parquet),
                        format_version: None,
                        bundle_version: None,
                        engine_version: ENGINE_VERSION.into(),
                    },
                    total_bytes: 524_000_000,
                    wal_segments: 0,
                    checkpoint_lsn: Some(10),
                    commit_ts: None,
                    catalog: Some(ColdCatalog {
                        nodes: 1_011_849,
                        relationships: 3_203_476,
                        indexes: vec![],
                        constraints: vec![],
                    }),
                }
                .into(),
            ),
            path,
        };
        shell.update(cx, |s, cx| {
            s.route.toggle_ask();
            s.fleet.replace(
                Snapshot {
                    rows: vec![row],
                    issues: vec![],
                },
                cx,
            );
        });
        for width in [1172., 1814.] {
            cx.simulate_resize(size(px(width), px(762.)));
            cx.run_until_parked();
            let summary = cx.debug_bounds("fleet-summary").unwrap();
            let first = cx.debug_bounds("fleet-metric-0").unwrap();
            let last = cx.debug_bounds("fleet-metric-4").unwrap();
            assert_eq!(last.top() > first.top(), width == 1172., "{summary:?}");
            for (tile, number) in [
                ("fleet-metric-2", "fleet-total-2"),
                ("fleet-metric-3", "fleet-total-3"),
            ] {
                let card = cx.debug_bounds(tile).unwrap();
                let value = cx.debug_bounds(number).unwrap();
                assert!(card.left() >= summary.left() && card.right() <= summary.right());
                assert!(value.left() >= card.left() + px(10.));
                assert!(value.right() <= card.right() - px(10.));
                assert!(value.size.width > px(55.));
                assert!(value.size.height <= px(21.));
            }
        }
    }
}

#[gpui::test]
fn a_long_group_keeps_the_count_and_disclosure_in_its_cell(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let rows = (0..123)
            .map(|i| Row {
                path: PathBuf::from(format!("lennys-memory-full-corpus-{i}.rl")),
                form: StoreForm::Bundle,
                group: "lennys-memory-full-corpus-with-a-very-long-name".into(),
                status: Status::Idle,
                tags: vec![],
                metadata: None,
                cached_while_locked: false,
                context: Default::default(),
            })
            .collect();
        shell.update(cx, |s, cx| {
            s.fleet.replace(
                Snapshot {
                    rows,
                    issues: vec![],
                },
                cx,
            )
        });
        cx.run_until_parked();
        for count in [124, 1] {
            assert_eq!(shell.read_with(cx, |s, _| s.fleet.list.count()), count);
            let cell = cx.debug_bounds("fleet-cell-0-1").unwrap();
            let label = cx.debug_bounds("fleet-group-name-0").unwrap();
            let badge = cx.debug_bounds("fleet-group-count-0").unwrap();
            assert!(label.left() >= cell.left() + px(20.));
            assert!(label.right() <= badge.left() - px(6.));
            assert!(badge.right() <= cell.right());
            assert!(badge.size.width >= px(25.));
            click(cx, "fleet-group-count-0", false);
        }
        assert_eq!(shell.read_with(cx, |s, _| s.fleet.list.count()), 124);
    }
}

#[gpui::test]
fn virtualizes_500_rows_and_explains_a_writer(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let rows = (0..500)
            .map(|i| {
                let group = format!("store-{i:03}");
                Row {
                    path: PathBuf::from(format!("{group}.rl")),
                    form: StoreForm::Bundle,
                    group,
                    status: if i == 0 {
                        Status::WriterActive
                    } else {
                        Status::Idle
                    },
                    tags: Vec::new(),
                    metadata: None,
                    cached_while_locked: false,
                    context: Default::default(),
                }
            })
            .collect();
        shell.update(cx, |shell, cx| {
            shell.fleet.replace(
                Snapshot {
                    rows,
                    issues: Vec::new(),
                },
                cx,
            )
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("fleet-preview").is_some());
        assert!(cx.debug_bounds("fleet-connect-served").is_some());
        assert!(cx.debug_bounds("fleet-check-499").is_none());
        click(cx, "fleet-open", false);
        assert!(cx.debug_bounds("fleet-notice").is_some());
        shell.read_with(cx, |s, _| {
            assert!(s.workspace().is_empty());
            assert!(s.fleet.notice.as_deref().unwrap().contains("locked"));
        });
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-cell-4-1", true);
        assert_eq!(
            shell.read_with(cx, |s, _| s.fleet.table.selected().len()),
            5
        );
        shell.update(cx, |s, cx| {
            s.fleet.list.scroll_to(499);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("fleet-check-499").is_some());
        assert!(cx.debug_bounds("fleet-check-0").is_none());
        click(cx, "fleet-compare", false);
        click(cx, "fleet-review-start", false);
        assert!(cx.debug_bounds("fleet-targets").is_some());
        assert_eq!(
            shell.read_with(cx, |s, _| {
                let Some(Tool::Compare(tab)) = &s.fleet.tool else {
                    panic!("expected comparison")
                };
                tab.comparison.columns().len()
            }),
            5
        );
    }
}

#[gpui::test]
fn watch_group_preview_and_tag_fixture_copies(cx: &mut TestAppContext) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/basic.rl");
    if !fixture.is_file() {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "build fixtures first"
        );
        eprintln!("SKIPPED: basic.rl fixture missing");
        return;
    }
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = std::env::temp_dir().join(format!(
            "relatitor-fleet-ui-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let watched = root.join("stores");
        fs::create_dir_all(&watched).unwrap();
        for name in ["basic.rl", "basic-backup.rl", "other.rl"] {
            fs::copy(&fixture, watched.join(name)).unwrap();
        }
        let store = SettingsStore::at(root.join("settings"));
        store.update_app(|a| {
            a.watch_folder(&watched);
        });
        let mut app = cx.clone();
        let (shell, cx) = window(choice, Some(store.clone()), &mut app);
        for _ in 0..300 {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
            if shell.read_with(cx, |s, _| s.fleet.list.count() == 4) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        shell.read_with(cx, |s, _| {
            assert!(s.workspace().is_empty());
            assert_eq!(s.fleet.list.count(), 4, "{:?}", s.fleet.table.snapshot());
            let catalog = s.fleet.table.preview().unwrap().catalog().unwrap();
            assert_eq!((catalog.nodes, catalog.relationships), (50, 120));
            assert_eq!((catalog.indexes.len(), catalog.constraints.len()), (2, 1));
        });
        click(cx, "fleet-cell-0-1", false);
        assert_eq!(shell.read_with(cx, |s, _| s.fleet.list.count()), 2);
        click(cx, "fleet-check-0", false);
        shell.update(cx, |s, cx| {
            assert_eq!(s.fleet.table.selected().len(), 2);
            s.fleet.tag.update(cx, |t, cx| t.set_text("test tag", cx));
            s.change_tag(false, cx);
        });
        cx.run_until_parked();
        assert_eq!(store.fleet_tags().unwrap().len(), 2);
        click(cx, "fleet-compare", false);
        click(cx, "fleet-review-start", false);
        for _ in 0..250 {
            cx.executor().advance_clock(Duration::from_millis(100));
            cx.run_until_parked();
            if shell.read_with(
                cx,
                |s, _| matches!(&s.fleet.tool,Some(Tool::Compare(tab)) if !tab.comparison.busy()),
            ) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        click(cx, "compare-catalog", false);
        shell.read_with(cx, |s, _| {
            let Some(Tool::Compare(tab)) = &s.fleet.tool else {
                panic!("expected comparison");
            };
            let rows = tab.comparison.rows();
            assert!(!tab.comparison.busy());
            assert_eq!(
                rows.iter().filter(|row| tab.filter.includes(row)).count(),
                3
            );
            assert!(s.workspace().is_empty());
        });
        click(cx, "compare-differences", false);
        shell.read_with(cx, |s, _| {
            let Some(Tool::Compare(tab)) = &s.fleet.tool else {
                panic!("expected comparison");
            };
            assert!(
                tab.comparison
                    .rows()
                    .iter()
                    .all(|row| !tab.filter.includes(row))
            );
        });
        click(cx, "compare-back", false);
        click(cx, "fleet-filter-tag-0", false);
        assert_eq!(shell.read_with(cx, |s, _| s.fleet.list.count()), 1);
        click(cx, "fleet-filter-tag-0", false);
        shell.update(cx, |s, cx| {
            s.fleet.tag.update(cx, |t, cx| t.set_text("test tag", cx));
            s.change_tag(true, cx);
            s.change_folders(vec![watched], true, cx);
        });
        assert!(store.fleet_tags().unwrap().is_empty());
        assert!(store.load_app().watched_folders.is_empty());
        drop(store);
        drop(shell);
        fs::remove_dir_all(root).unwrap();
    }
}

#[gpui::test]
fn schema_counts_and_words_in_both_themes(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out");
    let recents = vec![root.join("basic.rl"), root.join("typed.rl")];
    if recents.iter().any(|p| !p.is_file()) {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "build fixtures first"
        );
        eprintln!("SKIPPED: compare fixtures missing");
        return;
    }
    let discovered = relatitor_core::fleet::Registry::default().scan(&Sources {
        recents,
        ..Sources::default()
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(discovered.clone(), cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-1", false);
        click(cx, "fleet-compare", false);
        click(cx, "fleet-review-start", false);
        for _ in 0..300 {
            cx.executor().advance_clock(Duration::from_millis(80));
            cx.run_until_parked();
            if cx.debug_bounds("compare-mark-0-2").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            cx.debug_bounds("compare-mark-0-2").is_some(),
            "different count"
        );
        for width in [1172., 1814.] {
            cx.simulate_resize(size(px(width), px(762.)));
            cx.run_until_parked();
            let table = cx.debug_bounds("fleet-targets").unwrap();
            let left = cx.debug_bounds("table-header-1").unwrap();
            let right = cx.debug_bounds("table-header-2").unwrap();
            assert!(left.size.width > px(300.));
            assert!((left.size.width - right.size.width).abs() <= px(1.));
            assert!((table.right() - right.right()).abs() <= px(3.));
            let cell = cx.debug_bounds("comparison-cell-0-2").unwrap();
            assert!((cell.left() - right.left() - px(8.)).abs() <= px(1.));
        }
        click(cx, "compare-labels", false);
        click(cx, "compare-differences", false);
        shell.read_with(cx, |s, _| {
            let Some(Tool::Compare(tab)) = &s.fleet.tool else {
                panic!("expected comparison");
            };
            assert!(tab.filter.differences);
            assert_eq!(
                tab.filter.section,
                relatitor_core::fleet::compare::Section::Labels
            );
            assert!(
                tab.comparison
                    .rows()
                    .iter()
                    .any(|row| tab.filter.includes(row))
            );
        });
        click(cx, "compare-back", false);
        assert!(cx.debug_bounds("fleet-check-0").is_some());
    }
}

fn wait_for_across(
    cx: &mut VisualTestContext,
    selector: &'static str,
) -> gpui::Bounds<gpui::Pixels> {
    for _ in 0..300 {
        cx.executor().advance_clock(Duration::from_millis(100));
        cx.run_until_parked();
        if let Some(bounds) = cx.debug_bounds(selector) {
            return bounds;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("Query across did not show {selector}");
}

#[gpui::test]
fn across_counts_data_separately_from_locked_and_failed_stores(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::fleet::Registry;

    let dir = std::env::temp_dir().join(format!(
        "relatitor-across-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let stores = store::agent_context(&dir).unwrap();
    let _dir = Temp(dir);
    let _writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
    let snapshot = Registry::default().scan(&Sources {
        recents: vec![stores.docs, stores.coding, stores.compatibility],
        ..Default::default()
    });
    assert_eq!(snapshot.rows[1].status, Status::WriterActive);
    let run = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(snapshot.clone(), cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);

        for (statement, expected, grouped) in [
            (
                None,
                "Last run · 3 of 3 databases finished · 2 rows · 2 succeeded · 1 locked",
                true,
            ),
            (
                Some("MATCH ("),
                "Last run · 3 of 3 databases finished · 0 rows · 0 succeeded · 2 errors · 1 locked",
                false,
            ),
            (
                Some("UNWIND [] AS v RETURN v"),
                "Last run · 3 of 3 databases finished · 0 rows · 2 succeeded · 1 locked",
                true,
            ),
            (
                Some("UNWIND range(1, 1001) AS v RETURN null AS value"),
                "Last run · 3 of 3 databases finished · 2,000 of 2,002 rows shown · 2 succeeded · 1 locked",
                false,
            ),
        ] {
            shell.update_in(cx, |s, window, cx| {
                let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                    panic!("expected query tool");
                };
                if let Some(text) = statement {
                    tab.editor
                        .update(cx, |editor, cx| editor.set_text(text, cx));
                }
                window.focus(&tab.editor.focus_handle(cx), cx);
            });
            press(run, cx);
            let summary = wait_for_across(cx, expected);
            assert!(summary.left() >= px(0.) && summary.right() <= px(1280.));
            assert!(summary.top() >= px(0.) && summary.bottom() <= px(800.));
            let first = cx
                .debug_bounds("across-cell-0-0")
                .or_else(|| cx.debug_bounds("across-heading-0"))
                .unwrap();
            assert!(summary.bottom() <= first.top());
            // Leave the editor and pass the three target checkboxes.
            press("escape shift-tab shift-tab shift-tab", cx);
            // Back through the list and Run to Group.
            press("shift-tab shift-tab shift-tab space", cx);
            shell.read_with(cx, |s, _| {
                let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                    panic!("not in query")
                };
                assert_eq!(tab.grouped, grouped, "grouping {choice:?} {statement:?}");
            });
            assert!(cx.debug_bounds(expected).is_some(), "{expected}");
        }
    }
}

#[gpui::test]
fn across_groups_disclose_each_problem_once_and_fold_only_the_data(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::fleet::Registry;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = Temp(std::env::temp_dir().join(format!(
            "relatitor-across-groups-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&dir.0).unwrap();
        let mut snapshot = Registry::default().scan(&Sources {
            recents: vec![stores.docs, stores.coding.clone(), stores.compatibility],
            ..Default::default()
        });
        for row in &mut snapshot.rows {
            row.context.correction = Some("Agent".into());
        }
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        click(cx, "across-group", false);

        let edit = |text: &str, cx: &mut VisualTestContext| {
            shell.update_in(cx, |s, window, cx| {
                let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                    panic!()
                };
                tab.editor.update(cx, |e, cx| e.set_text(text, cx));
                window.focus(&tab.editor.focus_handle(cx), cx);
            });
            press(
                if cfg!(target_os = "macos") {
                    "cmd-enter"
                } else {
                    "ctrl-enter"
                },
                cx,
            );
        };
        edit("MATCH (n) RETURN n", cx);
        wait_for_across(
            cx,
            "Last run · 3 of 3 databases finished · 0 rows · 0 succeeded · 3 errors",
        );
        press("escape tab tab tab tab enter", cx);
        assert!(cx.debug_bounds("across-error-message-0").is_some());
        press("escape", cx);
        assert!(cx.debug_bounds("across-error-message-0").is_none());
        for grouped in [true, false] {
            if !grouped {
                click(cx, "across-group", false);
            }
            let mut bottom = px(0.);
            for selector in ["across-heading-0", "across-heading-1", "across-heading-2"] {
                let rect = cx.debug_bounds(selector).unwrap();
                assert!(rect.top() >= bottom && rect.bottom() <= px(800.));
                assert!(rect.left() >= px(0.) && rect.right() <= px(1280.));
                assert!(rect.size.width > px(800.));
                bottom = rect.bottom();
            }
            assert!(cx.debug_bounds("across-heading-3").is_none());
            let tree = fleet_accessibility::tree(cx);
            let nodes = tree["nodes"].as_object().unwrap();
            for label in ["A · Agent", "B · Agent", "C · Agent"] {
                let status = format!("{label} · Safe mode · add LIMIT");
                assert_eq!(
                    nodes
                        .values()
                        .filter(|n| n["aria"]["label"] == status)
                        .count(),
                    1
                );
            }
        }

        let _writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
        click(cx, "across-group", false);
        edit("UNWIND [7, 8] AS v RETURN v", cx);
        const MIXED: &str =
            "Last run · 3 of 3 databases finished · 4 rows · 2 succeeded · 1 locked";
        wait_for_across(cx, MIXED);
        for status in [
            "across-outcome-0-2 rows",
            "across-outcome-1-Locked",
            "across-outcome-2-2 rows",
        ] {
            assert!(cx.debug_bounds(status).is_some());
        }
        for cell in ["across-cell-0-1", "across-cell-3-1", "across-cell-4-1"] {
            assert!(cx.debug_bounds(cell).is_none(), "heading used {cell}");
        }
        assert!(cx.debug_bounds("across-cell-6-1").is_some());
        press("escape tab tab tab", cx);
        for (key, expanded) in [("enter", false), ("space", true)] {
            press(key, cx);
            let tree = fleet_accessibility::tree(cx);
            let focus = tree["gpui_focus"].as_str().unwrap();
            let aria = &tree["nodes"][focus]["aria"];
            assert_eq!(aria["label"], "A · Agent · 2 rows");
            assert_eq!(aria["expanded"], expanded);
            assert_eq!(cx.debug_bounds("across-cell-1-1").is_some(), expanded);
            assert_eq!(cx.debug_bounds("across-heading-1").is_some(), !expanded);
            assert!(cx.debug_bounds(MIXED).is_some());
        }
        click(cx, "across-group", false);
        assert!(cx.debug_bounds("across-heading-2").is_some());
        assert!(cx.debug_bounds("across-cell-2-1").is_none());
        assert!(cx.debug_bounds("across-cell-3-1").is_some());
        assert!(cx.debug_bounds("across-cell-4-1").is_some());
        assert!(cx.debug_bounds("across-cell-5-1").is_none());
    }
}

#[gpui::test]
fn across_export_reviews_the_frozen_run_and_saves_from_the_keyboard(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::fleet::Registry;

    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = Temp(std::env::temp_dir().join(format!(
            "relatitor-across-export-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&dir.0).unwrap();
        let writer = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
        let mut snapshot = Registry::default().scan(&Sources {
            recents: vec![stores.docs, stores.coding, stores.compatibility],
            ..Default::default()
        });
        for row in &mut snapshot.rows {
            row.context.correction = Some("Agent".into());
        }
        let locked = snapshot.rows[1].path.clone();
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| {
            s.fleet.replace(snapshot, cx);
            s.fleet.limits.row_limit = 1;
        });
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        let editor = shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!()
            };
            tab.editor.clone()
        });
        editor.update(cx, |editor, cx| {
            editor.set_text(
                "UNWIND [1, 2] AS n RETURN n AS database, null AS status",
                cx,
            )
        });
        click(cx, "across-run", false);
        wait_for_across(
            cx,
            "Last run · 3 of 3 databases finished · 2 of 4 rows shown · 2 succeeded · 1 locked",
        );

        // Change the source availability, next targets and statement. Neither
        // the review nor the two files should pick up any of those changes.
        drop(writer);
        click(cx, "fleet-query-target-0", false);
        editor.update_in(cx, |editor, window, cx| {
            editor.set_text("RETURN 99 AS replacement", cx);
            window.focus(&editor.focus_handle(cx), cx);
        });
        press("escape tab tab tab space", cx);
        assert!(cx.debug_bounds("across-source-0-full-label").is_some());
        // Back through the results and Params, leave the editor and
        // continue past the targets and Run to Group by database.
        press("shift-tab shift-tab shift-tab", cx);
        press("escape shift-tab shift-tab shift-tab", cx);
        press("shift-tab shift-tab shift-tab space", cx);
        assert!(
            cx.debug_bounds("across-source-4-C · Agent").is_some(),
            "groups"
        );
        press("shift-tab enter", cx);
        for selector in [
            "across-export-preview",
            "across-coverage-A · Agent · First 1 of 2 rows",
            "across-coverage-B · Agent · Locked",
            "across-coverage-C · Agent · First 1 of 2 rows",
            "Copy selection (1)",
            "across-export-CSV",
            "across-export-JSON",
        ] {
            let rect = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector}"));
            assert!(
                rect.left() >= px(0.) && rect.right() <= px(1280.),
                "{rect:?}"
            );
            assert!(
                rect.top() >= px(0.) && rect.bottom() <= px(800.),
                "{rect:?}"
            );
        }
        press("tab tab enter", cx);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert!(copied.contains("B · Agent\tPartial · Locked"));
        assert!(copied.ends_with("A · Agent\tData\t1\t\n"), "{copied}");
        assert!(!copied.contains('/') && !copied.contains("replacement"));

        press("tab enter", cx);
        assert!(cx.did_prompt_for_new_path());
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert!(!cx.did_prompt_for_new_path());
        shell.read_with(cx, |s, _| {
            let notice = s.status_bar().message(s.route()).unwrap();
            assert_eq!(notice.text.as_ref(), "Copied 1 row and source coverage");
        });
        assert!(cx.debug_bounds("Copy selection (1)").is_some());
        let csv = dir.0.join("results.csv");
        press("enter", cx);
        cx.simulate_new_path_selection(|_| Some(csv.clone()));
        cx.run_until_parked();
        let text = fs::read_to_string(csv).unwrap();
        assert_eq!(text.matches(",Data,").count(), 2);
        assert!(text.contains("B · Agent,Partial · Locked"));
        assert!(!text.contains('/') && !text.contains("replacement"));
        press("shift-tab shift-tab space", cx);
        press("tab tab tab enter", cx);
        let json = dir.0.join("results.json");
        // The dialog owns the reviewed result even if a new run starts.
        cx.dispatch_action(across::RunAcross);
        wait_for_across(
            cx,
            "Last run · 2 of 2 databases finished · 1 row · 1 succeeded · 1 locked",
        );
        cx.simulate_new_path_selection(|_| Some(json.clone()));
        cx.run_until_parked();
        let report: serde_json::Value = serde_json::from_slice(&fs::read(json).unwrap()).unwrap();
        assert_eq!(report["partial"], true);
        assert_eq!(report["coverage"][1]["path"], locked.to_str().unwrap());
        assert_eq!(report["coverage"][1]["status"], "Locked");
        assert_eq!(report["rows"].as_array().unwrap().len(), 2);
        assert_eq!(report["rows"][1]["database"], "C · Agent");
        assert_eq!(report["rows"][1]["values"]["status (2)"]["type"], "NULL");
        assert!(cx.debug_bounds("across-export-preview").is_none());
        click(cx, "across-export", false);
        assert!(
            cx.debug_bounds("across-coverage-A · Agent · Locked")
                .is_some()
        );
        assert!(cx.debug_bounds("Copy all").is_some());
        press("escape", cx);
        assert!(cx.debug_bounds("across-export-preview").is_none());
    }
}

#[gpui::test]
fn safe_mode_detail_copies_per_store_and_waits_for_run(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::fleet::Registry;
    use relatitor_core::result::Value;

    let dir = Temp(std::env::temp_dir().join(format!(
        "relatitor-safe-mode-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    let stores = store::agent_context(&dir.0).unwrap();
    let mut snapshot = Registry::default().scan(&Sources {
        recents: vec![stores.docs, stores.compatibility],
        ..Default::default()
    });
    snapshot.rows[0].context.correction = Some("Docs agent".into());
    snapshot.rows[1].context.correction = Some("Test run".into());
    let run = if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    };
    const QUERY: &str = "MATCH (n) RETURN n.id AS ref, $v AS version";
    const PARAMS: &str = r#"{"v":"2.4"}"#;
    const REFUSED: &str = "Last run · 2 of 2 databases finished · 0 rows · 0 succeeded · 2 errors";
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(snapshot.clone(), cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-1", true);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        let (editor, params, limits) = shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!()
            };
            (tab.editor.clone(), tab.params.clone(), s.fleet.limits)
        });
        assert!(limits.safe_mode);
        params.update(cx, |p, cx| p.set_text(PARAMS, cx));
        let edit = |text: &str, cx: &mut VisualTestContext| {
            editor.update_in(cx, |e, window, cx| {
                e.set_text(text, cx);
                window.focus(&e.focus_handle(cx), cx);
            });
            cx.run_until_parked();
        };
        edit(QUERY, cx);
        press(run, cx);
        wait_for_across(cx, REFUSED);

        // From the editor, Tab through Params, the results list and the source to Details.
        for (keys, selector, name) in [
            (
                "escape tab tab tab tab enter",
                "across-error-message-0",
                "A · Docs agent",
            ),
            ("tab tab space", "across-error-message-1", "B · Test run"),
        ] {
            press(keys, cx);
            let detail = cx.debug_bounds(selector).expect("open error details");
            assert!(detail.left() >= px(0.) && detail.right() <= px(1280.));
            assert!(detail.top() >= px(0.) && detail.bottom() <= px(800.));
            assert!(detail.size.height > px(80.), "wrapped {detail:?}");
            press("tab enter", cx);
            let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
            assert!(
                copied.starts_with(name) && copied.contains("Safe mode"),
                "{copied}"
            );
            assert!(copied.contains("LIMIT 5") && !copied.contains("syntax error"));
            press("escape", cx);
            assert!(cx.debug_bounds(selector).is_none());
            assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), QUERY);
            assert_eq!(params.read_with(cx, |p, _| p.text().to_owned()), PARAMS);
        }

        edit(&format!("{QUERY} LIMIT 5"), cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert!(cx.debug_bounds(REFUSED).is_some(), "no implicit rerun");
        press(run, cx);
        wait_for_across(
            cx,
            "Last run · 2 of 2 databases finished · 5 rows · 2 succeeded",
        );
        shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!()
            };
            let stack = tab.run.as_ref().unwrap().stack();
            let mut ids = Vec::new();
            for i in 0..stack.len(false) {
                let entry = stack.entry(i, false).unwrap();
                let Some(Value::String(id)) = stack.cell(entry, 1) else {
                    panic!()
                };
                ids.push(id.as_str());
                assert_eq!(stack.cell(entry, 2), Some(&Value::String("2.4".into())));
            }
            ids.sort_unstable();
            assert_eq!(ids, ["D-17", "M-8", "M-9", "R-81", "S-1"]);
        });
        edit("MATCH (", cx);
        press(run, cx);
        wait_for_across(cx, REFUSED);
        press("escape tab tab tab tab enter", cx);
        press("tab enter", cx);
        let copied = cx.update(|_, cx| ui::text_clipboard::read(cx)).unwrap();
        assert!(
            copied.contains("syntax error") && !copied.contains("LIMIT 5"),
            "{copied}"
        );
        assert_eq!(shell.read_with(cx, |s, _| s.fleet.limits), limits);
    }
}

#[gpui::test]
fn query_targets_results_groups_and_stop(cx: &mut TestAppContext) {
    use relatitor_core::fleet::across::Progress;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out");
    let recents = vec![root.join("basic.rl"), root.join("typed.rl")];
    if recents.iter().any(|p| !p.is_file()) {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "build fixtures first"
        );
        eprintln!("SKIPPED: query fixtures missing");
        return;
    }
    let discovered = relatitor_core::fleet::Registry::default().scan(&Sources {
        recents,
        ..Sources::default()
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let mut locked = discovered.clone();
        locked.rows[1].status = Status::WriterActive;
        shell.update(cx, |s, cx| s.fleet.replace(locked, cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-query", false);
        click(cx, "fleet-review-start", false);
        click(cx, "fleet-query-target-1", false);
        shell.update(cx, |s, cx| s.fleet.replace(discovered.clone(), cx));
        shell.update(cx, |s, cx| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!("expected query tool");
            };
            assert!(tab.run.is_none());
            tab.editor
                .update(cx, |editor, cx| editor.set_text("RETURN $n AS value", cx));
            tab.params.update(cx, |p, cx| p.set_text(r#"{"n":42}"#, cx));
        });
        click(cx, "across-run", false);
        wait_for_across(cx, "across-cell-1-1");
        click(cx, "across-group", false);
        assert!(cx.debug_bounds("across-cell-3-1").is_some());
        shell.update(cx, |s, cx| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!("expected query tool");
            };
            let stack = tab.run.as_ref().unwrap().stack();
            assert_eq!(stack.targets().len(), 2);
            assert!(tab.grouped);
            assert_eq!(
                stack.cell(stack.entry(0, false).unwrap(), 1),
                Some(&relatitor_core::result::Value::Integer(42))
            );
            tab.editor.update(cx, |editor, cx| {
                editor.set_text(
                    "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
                    cx,
                )
            });
        });
        click(cx, "across-run", false);
        click(cx, "across-stop", false);
        assert!(
            cx.debug_bounds(
                "Last run · 2 of 2 databases finished · 0 rows · 0 succeeded · 2 stopped"
            )
            .is_some()
        );
        shell.read_with(cx, |s, _| {
            let Some(Tool::QueryAcross(tab)) = &s.fleet.tool else {
                panic!("expected query tool");
            };
            let run = tab.run.as_ref().unwrap();
            assert_eq!(run.pending(), 0);
            assert!(
                run.stack()
                    .targets()
                    .iter()
                    .all(|target| target.progress == Progress::Stopped)
            );
            assert!(s.workspace().is_empty());
        });
    }
}

#[gpui::test]
fn vault_preview_names_the_bootstrap_state(cx: &mut TestAppContext) {
    use relatitor_core::fleet::Registry;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/adr");
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let snapshot = Registry::default().scan(&Sources {
            recents: vec![path.clone()],
            ..Default::default()
        });
        assert_eq!(snapshot.rows.len(), 1);
        assert_eq!(snapshot.rows[0].status_name(), "Vault");
        shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("fleet-vault-state").is_some());
        assert!(cx.debug_bounds("fleet-open").is_some());
    }
}

#[gpui::test]
fn checkpoint_preview_waits_for_confirmation_in_both_themes(cx: &mut TestAppContext) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out/basic.rl");
    if !fixture.exists() {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "Missing basic fixture"
        );
        return;
    }
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let root = std::env::temp_dir().join(format!(
            "relatitor-maintain-{choice:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let watched = root.join("stores");
        fs::create_dir_all(&watched).unwrap();
        let path = watched.join("basic.rl");
        fs::copy(&fixture, &path).unwrap();
        let before = fs::read(&path).unwrap();
        let settings = SettingsStore::at(root.join("settings"));
        settings.update_app(|app| {
            app.watch_folder(&watched);
        });
        let mut app = cx.clone();
        let (_shell, cx) = window(choice, Some(settings), &mut app);
        let wait = |name: &'static str, cx: &mut VisualTestContext| {
            for _ in 0..500 {
                cx.executor().advance_clock(Duration::from_millis(100));
                cx.run_until_parked();
                if cx.debug_bounds(name).is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("Waiting for {name}");
        };
        wait("fleet-check-0", cx);
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-actions", false);
        click(cx, "fleet-checkpoint", false);
        wait("fleet-confirm", cx);
        assert_eq!(fs::read(&path).unwrap(), before);
        click(cx, "fleet-confirm", false);
        wait("fleet-completed-0", cx);
        assert!(cx.debug_bounds("fleet-confirm").is_none());
        drop(relate::Database::open(path.to_str().unwrap()).expect("writer lease released"));
        fs::remove_dir_all(root).ok();
    }
}

pub(super) fn open_contents(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    click(cx, "fleet-check-0", false);
    click(cx, "fleet-check-1", false);
    click(cx, "fleet-check-2", false);
    click(cx, "fleet-compare", false);
    click(cx, "fleet-review-start", false);
    wait_for_schemas(shell, cx);
    click(cx, "compare-content", false);
}

pub(super) fn wait_for_schemas(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for _ in 0..300 {
        cx.executor().advance_clock(Duration::from_millis(80));
        cx.run_until_parked();
        if shell.read_with(
            cx,
            |s, _| matches!(&s.fleet.tool, Some(Tool::Compare(tab)) if !tab.comparison.busy()),
        ) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("schema comparison did not finish");
}

#[gpui::test]
fn compare_contents_pair_lists_and_traces_in_both_themes(cx: &mut TestAppContext) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out");
    let recents = vec![
        root.join("basic.rl"),
        root.join("typed.rl"),
        root.join("vectors.rl"),
    ];
    if recents.iter().any(|p| !p.is_file()) {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "build fixtures first"
        );
        eprintln!("SKIPPED: content comparison fixtures missing");
        return;
    }
    let discovered = relatitor_core::fleet::Registry::default().scan(&Sources {
        recents,
        ..Sources::default()
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        shell.update(cx, |s, cx| s.fleet.replace(discovered.clone(), cx));
        cx.run_until_parked();
        open_contents(&shell, cx);
        click(cx, "content-run", false);
        assert!(cx.debug_bounds("content-row-0-0").is_some());
        assert!(cx.debug_bounds("content-pair-2-1").is_some());
        let column = cx.debug_bounds("content-column-1").unwrap();
        let row = cx.debug_bounds("content-row-2").unwrap();
        let pair = cx.debug_bounds("content-pair-2-1").unwrap();
        assert!(column.size.width > px(190.));
        assert!((column.size.width - row.size.width).abs() <= px(1.));
        assert!(pair.left() >= column.left() && pair.right() <= column.right());
        assert!(row.top() >= pair.top() && row.bottom() <= pair.bottom());
        click(cx, "content-pair-0-0", false);
        click(cx, "content-group-1", false);
        assert!(cx.debug_bounds("content-row-0-0").is_some());
        click(cx, "content-group-2", false);
        assert!(cx.debug_bounds("content-row-0-0").is_none());
        click(cx, "content-queries", false);
        assert!(cx.debug_bounds("content-trace-0").is_some());
        assert!(cx.debug_bounds("content-trace-2").is_some());
        click(cx, "content-queries", false);
        click(cx, "content-fields", false);
        click(cx, "content-mode-1", false);
        click(cx, "content-run", false);
        click(cx, "content-queries", false);
        assert!(cx.debug_bounds("content-trace-0").is_some());
        click(cx, "content-back", false);
        click(cx, "compare-back", false);
        assert!(shell.read_with(cx, |s, _| s.workspace().is_empty()));
    }
}

#[gpui::test]
fn demo_workspace_keyboard_search_cite_stage_discard_reset(cx: &mut TestAppContext) {
    use super::demo_workspace::{Panel, Step};
    use crate::shell::tests::press;

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let temp = Temp(std::env::temp_dir().join(format!(
            "fleet-demo-{theme:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        fs::create_dir(&temp.0).unwrap();
        let personal = store::agent_context(&temp.0.join("personal")).unwrap();
        let original = [&personal.docs, &personal.coding, &personal.compatibility]
            .map(|p| fs::read(p).unwrap());
        let settings = SettingsStore::at(temp.0.join("settings"));
        let (shell, cx) = window(theme, Some(settings.clone()), &mut app);
        let before = settings.load_app();
        let focus = shell.read_with(cx, |s, _| s.fleet.demo_focus.clone());

        let visible = |cx: &mut VisualTestContext, selector: &'static str| {
            let bounds = cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("missing {selector}"));
            assert!(
                bounds.left() >= px(0.) && bounds.right() <= px(1280.),
                "{selector} {bounds:?}"
            );
            assert!(
                bounds.top() >= px(0.) && bounds.bottom() <= px(776.),
                "{selector} {bounds:?}"
            );
        };
        for _ in 0..2 {
            visible(cx, "demo-try");
            for _ in 0..32 {
                if cx.update(|w, _| focus.is_focused(w)) {
                    break;
                }
                press("tab", cx);
            }
            assert!(cx.update(|w, _| focus.is_focused(w)), "Try is a tab stop");
            press("enter", cx);
            visible(cx, "demo-cite");
            for id in ["demo-hit-0", "demo-hit-1", "demo-hit-2", "demo-reset"] {
                visible(cx, id);
            }
            let paths = shell.read_with(cx, |s, _| {
                let Some(Tool::Demo(Panel::Ready(Step::Search, demo))) = &s.fleet.tool else {
                    panic!()
                };
                demo.hits()
                    .iter()
                    .map(|hit| hit.origin.path().to_owned())
                    .collect::<Vec<_>>()
            });
            assert_eq!(paths.len(), 3);
            assert!(paths.iter().all(|p| p.exists() && !p.starts_with(&temp.0)));
            press("shift-tab tab enter", cx);
            visible(cx, "demo-stage");
            press("enter", cx);
            for id in ["demo-change-0", "demo-change-1", "demo-discard"] {
                visible(cx, id);
            }
            shell.read_with(cx, |s, _| {
                let Some(Tool::Demo(Panel::Ready(Step::Review(stage), _))) = &s.fleet.tool else {
                    panic!()
                };
                assert_eq!(stage.len(), 2);
                assert!(stage.script().contains("Docs · Decision D-17"));
                assert!(s.workspace().is_empty());
                assert!(s.recents().is_empty());
                assert!(s.fleet.sources.watched_folders.is_empty());
            });
            press("enter", cx);
            visible(cx, "demo-finish");
            assert!(cx.debug_bounds("demo-change-0").is_none());
            press("enter", cx);
            visible(cx, "demo-try");
            assert!(paths.iter().all(|p| !p.exists()));
            assert_eq!(settings.load_app(), before);
            assert!(settings.fleet_preferences().unwrap().is_empty());
            assert_eq!(
                original,
                [&personal.docs, &personal.coding, &personal.compatibility]
                    .map(|p| fs::read(p).unwrap())
            );
        }

        // A folder deliberately watched while the walkthrough is open is
        // personal, even though all three files have the example names.
        click(cx, "demo-try", false);
        let watched = temp.0.join("personal");
        shell.update(cx, |s, cx| {
            s.change_folders(vec![watched.clone()], false, cx)
        });
        click(cx, "demo-reset", false);
        assert!(cx.debug_bounds("demo-try").is_none());
        assert_eq!(settings.load_app().watched_folders, [watched]);
        assert_eq!(
            original,
            [&personal.docs, &personal.coding, &personal.compatibility]
                .map(|p| fs::read(p).unwrap())
        );
    }
}
