//! The Schema tab, headless (issue #20). No graph surface is made
//! (`SurfacePolicy::Never`), so these run on every platform in CI.
//!
//! The fixture tests open copies of fixtures from `fixtures/out` in a
//! temporary folder. A missing fixture skips with a message unless
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext, px, size};
use relatitor_core::catalog::{
    Catalog, CatalogSource, CatalogState, Count, LabelEntry, Mark, PropertyEntry,
};
use relatitor_core::session::{Params, RunOptions, SessionError};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, INSPECTOR, OpenState, RAIL_WIDTH, ShellLayout,
};

use super::state::{BUSY, ROW_HEIGHT};
use super::table::{mandatory_text, mark_icon, mark_is_warning, profile_failure};
use super::{count_line, load_failure};
use crate::query_runner::POLL_INTERVAL;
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
    cx.simulate_resize(size(px(1600.), px(900.)));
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
    // Parallel tests can read the same clock tick on macOS (#370).
    static COPIES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "relatitor-schema-{name}-{}-{}-{}",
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

#[test]
fn dropping_one_fixture_copy_leaves_the_other_intact() {
    let worker = std::thread::spawn(|| copy_of("basic.rl"));
    let other = copy_of("basic.rl");
    let Some((dir, first)) = worker.join().expect("copy thread finished") else {
        return;
    };
    let (_other_dir, second) = other.expect("the same fixture is available");
    assert_ne!(first.parent(), second.parent());
    drop(dir);
    assert!(second.is_file());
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

/// A selector made at run time, kept for the test's life.
fn sel(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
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

/// Opens `path` on tab `tab` and waits until it is open.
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

/// The Schema tab of `id` has its rows.
fn listed(id: DatabaseId) -> impl Fn(&Shell, &gpui::App) -> bool {
    move |s, _| s.schema.get(id).is_some_and(|tab| !tab.rows().is_empty())
}

/// The index of `owner`.`property` among the rows of `id`.
fn row_of(
    shell: &Entity<Shell>,
    id: DatabaseId,
    owner: &str,
    property: &str,
    cx: &mut VisualTestContext,
) -> usize {
    shell.read_with(cx, |s, _| {
        s.schema
            .get(id)
            .unwrap()
            .rows()
            .iter()
            .position(|r| r.owner.name() == owner && r.property == property)
            .unwrap_or_else(|| panic!("no row {owner}.{property}"))
    })
}

fn visible(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<usize> {
    shell.read_with(cx, |s, _| s.schema.get(id).unwrap().visible().to_vec())
}

#[gpui::test]
fn the_schema_tab_lists_properties_once_the_catalog_loads(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        // Open on Ask, which reads no catalog (the Query sidebar does, #34),
        // and hold the session's thread so the catalog waits: "Counting…"
        // then shows for certain.
        let id = open_on(&shell, &typed, DatabaseTab::Ask, cx);
        let blocker = block(&shell, id, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Schema, cx));
        redraw(&shell, cx);
        assert!(drawn("schema-counting", cx), "{choice:?}: Counting… shows");
        assert!(!drawn("schema-table", cx), "{choice:?}");
        blocker.cancel();

        settle(&shell, cx, "the rows", listed(id));
        redraw(&shell, cx);
        assert!(!drawn("schema-counting", cx), "{choice:?}");
        assert!(drawn("schema-toolbar", cx) && drawn("schema-table", cx));
        assert!(
            drawn("schema-row-0", cx),
            "{choice:?}: the first row is built"
        );

        let code = row_of(&shell, id, "Event", "code", cx);
        let location = row_of(&shell, id, "Place", "location", cx);
        let (rows, count) = shell.read_with(cx, |s, _| {
            let tab = s.schema.get(id).unwrap();
            (tab.rows().to_vec(), tab.list.count())
        });
        assert_eq!(count, rows.len());
        assert_eq!(rows[code].marks, [Mark::MixedTypes]);
        assert_eq!(rows[code].types, ["INTEGER NOT NULL", "STRING NOT NULL"]);
        assert_eq!(rows[location].marks, [Mark::Indexed]);
        let events = rows.iter().filter(|r| r.owner.name() == "Event").count();
        let places = rows.iter().filter(|r| r.owner.name() == "Place").count();
        assert_eq!((events, places), (9, 6), "{choice:?}");
        assert_eq!(rows.len(), 15);
        // The Overview's catalog loaded it; the Overview still has not shown.
        assert_eq!(
            shell.read_with(cx, |s, _| s.route().tab()),
            DatabaseTab::Schema
        );
    }
}

#[gpui::test]
fn schema_marks_fit_inside_their_column_with_the_inspector_open(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    cx.simulate_resize(size(px(1172.), px(762.)));
    let marks = [
        Mark::Indexed,
        Mark::Constrained,
        Mark::MixedTypes,
        Mark::DateAsText,
    ];
    for n in [1, 2, 4] {
        shell.update(cx, |s, cx| {
            let tab = s.schema.get_mut(id).unwrap();
            let mut rows = tab.rows().to_vec();
            rows[0].marks = marks[..n].to_vec();
            tab.rows = std::rc::Rc::new(super::state::Rows {
                rows,
                counts: tab.rows.counts.clone(),
            });
            cx.notify();
        });
        redraw(&shell, cx);
        let profile = cx.debug_bounds("schema-profile-0").unwrap();
        let first = cx.debug_bounds("schema-mark-0-0").unwrap();
        let last = cx
            .debug_bounds(sel(format!("schema-mark-0-{}", n - 1)))
            .unwrap();
        assert!(first.right() < profile.left() && last.right() < profile.left());
        assert!(last.bottom() - first.top() <= px(ROW_HEIGHT));
        if n == 2 {
            assert!(first.bottom() <= last.top(), "{first:?} then {last:?}");
            assert_eq!(first.left(), last.left());
            assert!(last.size.width > px(50.), "the mark includes its words");
        }
    }
}

#[gpui::test]
fn rows_filter_by_owner_and_search(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    redraw(&shell, cx);
    assert_eq!(visible(&shell, id, cx).len(), 15);

    // The owner filter, from its list.
    click("schema-owner-filter", cx);
    redraw(&shell, cx);
    assert!(shell.read_with(cx, |s, _| s.schema.get(id).unwrap().owner_open));
    assert!(drawn("schema-owner-list", cx), "the owner list is drawn");
    shell.update(cx, |s, cx| {
        super::state::set_owner_filter(s, id, Some("Place".into()), cx)
    });
    redraw(&shell, cx);
    let shown = visible(&shell, id, cx);
    assert_eq!(shown.len(), 6);
    let rows = shell.read_with(cx, |s, _| s.schema.get(id).unwrap().rows().to_vec());
    assert!(shown.iter().all(|&at| rows[at].owner.name() == "Place"));
    assert!(!shell.read_with(cx, |s, _| s.schema.get(id).unwrap().owner_open));

    // The search, typed into the field.
    click("schema-search", cx);
    cx.simulate_input("URL");
    redraw(&shell, cx);
    let shown = visible(&shell, id, cx);
    assert_eq!(shown.len(), 1, "Place.url");
    assert_eq!(rows[shown[0]].property, "url");

    // Every owner again, the search kept: Event.url and Place.url.
    shell.update(cx, |s, cx| super::state::set_owner_filter(s, id, None, cx));
    redraw(&shell, cx);
    assert_eq!(visible(&shell, id, cx).len(), 2);
    let count = shell.read_with(cx, |s, _| s.schema.get(id).unwrap().list.count());
    assert_eq!(count, 2, "the list follows the filter");
    assert!(drawn("schema-count", cx));

    cx.simulate_input("zzz");
    redraw(&shell, cx);
    assert!(visible(&shell, id, cx).is_empty());
    assert!(!drawn("schema-table", cx), "no table for no rows");
}

#[gpui::test]
fn a_profile_shows_the_text_date_and_can_be_stopped(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    redraw(&shell, cx);

    // Profile `reported`, filtered to the top so its button is in view.
    shell.update(cx, |s, cx| {
        super::state::set_owner_filter(s, id, Some("Event".into()), cx)
    });
    redraw(&shell, cx);
    let reported = row_of(&shell, id, "Event", "reported", cx);
    click(sel(format!("schema-profile-{reported}")), cx);
    settle(&shell, cx, "the profile", move |s, _| {
        s.schema
            .get(id)
            .is_some_and(|tab| tab.profiles.contains_key(&reported))
    });
    let profile = shell.read_with(cx, |s, _| {
        s.schema.get(id).unwrap().profiles[&reported].clone()
    });
    let profile = profile.expect("the profile finishes");
    assert!(profile.date_as_text);
    assert_eq!((profile.sampled, profile.present), (20, 20));
    redraw(&shell, cx);

    // Hold the session, so the next profile waits; Stop ends it.
    cx.simulate_resize(size(px(1280.), px(800.)));
    shell.update(cx, |s, cx| {
        s.set_panel_width(crate::shell::Side::Right, INSPECTOR.max, cx)
    });
    redraw(&shell, cx);
    let code = row_of(&shell, id, "Event", "code", cx);
    let blocker = block(&shell, id, cx);
    click(sel(format!("schema-profile-{code}")), cx);
    redraw(&shell, cx);
    let stop = cx.debug_bounds(sel(format!("schema-stop-{code}"))).unwrap();
    assert!(stop.right() <= cx.debug_bounds("right-panel").unwrap().left());
    assert!(shell.read_with(cx, |s, cx| {
        s.schema.get(id).unwrap().runner.read(cx).is_busy()
    }));

    // A second profile while one runs is refused with the busy words.
    let on = row_of(&shell, id, "Event", "on", cx);
    click(sel(format!("schema-profile-{on}")), cx);
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.schema.get(id).unwrap().notice),
        Some(BUSY)
    );
    assert!(drawn("schema-notice", cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.schema.get(id).unwrap().profiling),
        Some(code)
    );

    click(sel(format!("schema-stop-{code}")), cx);
    blocker.cancel();
    settle(&shell, cx, "the stop", move |s, cx| {
        s.schema
            .get(id)
            .is_some_and(|tab| !tab.runner.read(cx).is_busy())
    });
    let outcome = shell.read_with(cx, |s, _| s.schema.get(id).unwrap().profiles[&code].clone());
    assert!(
        matches!(outcome, Err(SessionError::Cancelled) | Ok(_)),
        "{outcome:?}"
    );
    assert_eq!(
        shell.read_with(cx, |s, _| s.schema.get(id).unwrap().profiling),
        None
    );
    redraw(&shell, cx);
    assert!(
        drawn(sel(format!("schema-profile-{code}")), cx),
        "Profile again"
    );

    // The date stored as text is a mark now.
    let marks = shell.read_with(cx, |s, _| {
        let tab = s.schema.get(id).unwrap();
        relatitor_core::catalog::marks_with(
            &tab.rows()[reported],
            tab.profiles[&reported].as_ref().ok(),
        )
    });
    assert_eq!(marks, [Mark::DateAsText]);
}

#[gpui::test]
fn a_zoned_profile_reads_on_the_devices_clock(cx: &mut TestAppContext) {
    // Issue #294, through the start word's helpers: `Event.startsAt` is a
    // ZONED DATETIME in eight zones; its earliest and latest read on the
    // device's clock, here Tokyo's, with the offset.
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    cx.update(|_, cx| {
        cx.set_global(crate::device_zone::DeviceZone(Some(
            relatitor_core::result::Tz::Asia__Tokyo,
        )))
    });
    let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    assert!(shell.read_with(cx, |s, _| s.schema_rows_listed(id)));
    assert_eq!(
        shell.update(cx, |s, cx| s
            .start_schema_profile(id, "Event", "nothing", cx)),
        Err("the label has no such property in the Schema tab")
    );
    let at = shell
        .update(cx, |s, cx| {
            s.start_schema_profile(id, "Event", "startsAt", cx)
        })
        .expect("the profile starts");
    assert_eq!(at, row_of(&shell, id, "Event", "startsAt", cx));
    assert!(
        visible(&shell, id, cx).contains(&at),
        "filtered to the label, so the row is in view"
    );
    settle(&shell, cx, "the profile", move |s, _| {
        s.schema_profile_ended(id)
    });
    let profile = shell
        .read_with(cx, |s, _| s.schema.get(id).unwrap().profiles[&at].clone())
        .expect("the profile finishes");
    assert!(matches!(
        profile.min,
        Some(relatitor_core::result::Value::DateTime(_))
    ));
    assert!(matches!(
        profile.max,
        Some(relatitor_core::result::Value::DateTime(_))
    ));
    // The words the row draws: share, distinct, then the range.
    let details = cx
        .update(|_, cx| shell.read(cx).schema_found_words(id, at, cx))
        .expect("the row's words");
    assert!(details.starts_with("100% of 20 nodes · "), "{details}");
    let (lo, hi) = details
        .split(" · ")
        .nth(2)
        .and_then(|range| range.split_once(" to "))
        .unwrap_or_else(|| panic!("a range in {details:?}"));
    assert!(lo.ends_with(" +09:00"), "{details}");
    assert!(hi.ends_with(" +09:00"), "{details}");
    redraw(&shell, cx);

    // Issues #311 and #230: at a 1280-wide window with the inspector open,
    // the table fits the room, and the button and the found words lie inside
    // it, so nothing is reached by scrolling sideways. Bounds only: the test
    // text system differs per platform.
    cx.simulate_resize(size(px(1280.), px(800.)));
    redraw(&shell, cx);
    assert!(drawn("right-panel", cx), "the inspector is open");
    let room = 1280. - RAIL_WIDTH - INSPECTOR.default;
    let table = cx.debug_bounds("schema-table").expect("the table is drawn");
    assert!(
        (f32::from(table.size.width) - room).abs() <= 1.,
        "the table is {:?} wide in {room} px of room",
        table.size.width
    );
    for what in [format!("schema-profile-{at}"), format!("schema-found-{at}")] {
        let bounds = cx
            .debug_bounds(sel(what.clone()))
            .unwrap_or_else(|| panic!("{what} is drawn"));
        assert!(
            bounds.left() >= table.left() && bounds.right() <= table.right(),
            "{what} {bounds:?} lies inside the table {table:?}"
        );
        assert!(
            bounds.top() >= table.top() && bounds.bottom() <= table.bottom(),
            "{what} {bounds:?}"
        );
    }
    let button = cx
        .debug_bounds(sel(format!("schema-profile-{at}")))
        .unwrap();
    let found = cx.debug_bounds(sel(format!("schema-found-{at}"))).unwrap();
    assert!(button.right() <= found.left(), "the button, then the words");
    // Every row's button before a profile is in view too (#230).
    for row in visible(&shell, id, cx) {
        let Some(bounds) = cx.debug_bounds(sel(format!("schema-profile-{row}"))) else {
            continue;
        };
        assert!(bounds.right() <= table.right(), "row {row}: {bounds:?}");
    }
}

#[gpui::test]
fn schema_width_fits_ontology_and_wraps_long_cells(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use crate::typography::{MONO, SMALL};

    let Some((_dir, path)) = copy_of("ontology.rl") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_accessibility_activation();
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_on(&shell, &path, DatabaseTab::Schema, cx);
        settle(&shell, cx, "the rows", listed(id));
        redraw(&shell, cx);

        let table = cx.debug_bounds("schema-table").unwrap();
        let inspector = cx.debug_bounds("right-panel").unwrap();
        assert!(table.right() <= inspector.left());
        let rows = shell.read_with(cx, |s, _| s.schema.get(id).unwrap().rows().to_vec());
        assert_eq!(rows.len(), 11);
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        for (i, row) in rows.iter().enumerate() {
            let types = cx.debug_bounds(sel(format!("schema-types-{i}"))).unwrap();
            let button = cx.debug_bounds(sel(format!("schema-profile-{i}"))).unwrap();
            assert!(button.right() <= inspector.left() && button.bottom() <= table.bottom());
            assert!(row.types[0].ends_with(" NOT NULL"));
            assert!(tree.contains(&format!(
                "{}.{}, {}, mandatory yes",
                row.owner.display(),
                row.property,
                row.types[0]
            )));
            assert!(
                types.size.height < px(2. * SMALL.line_height_px()),
                "{row:?} {types:?}"
            );
        }

        let property = cx.debug_bounds("schema-property-0").unwrap();
        let types = cx.debug_bounds("schema-types-0").unwrap();
        shell.update(cx, |s, cx| {
            s.set_panel_width(crate::shell::Side::Right, INSPECTOR.max, cx)
        });
        redraw(&shell, cx);
        assert!(cx.debug_bounds("schema-property-0").unwrap().size.width < property.size.width);
        assert!(cx.debug_bounds("schema-types-0").unwrap().size.width < types.size.width);
        let panel = cx.debug_bounds("right-panel").unwrap();
        assert!(cx.debug_bounds("schema-profile-0").unwrap().right() <= panel.left());

        // The search field precedes the list, then the first row's Profile.
        click("schema-search", cx);
        press("tab tab enter", cx);
        settle(&shell, cx, "the profile", |s, _| s.schema_profile_ended(id));
        redraw(&shell, cx);
        assert!(drawn("schema-disclosure-0", cx));
        assert!(cx.debug_bounds("schema-disclosure-0").unwrap().right() <= panel.left());
        click("schema-disclosure-0", cx);

        // A single long identifier and a type union wrap in the row.
        let mut catalog = wide_catalog(2);
        let first = &mut catalog.labels[0].properties[0];
        first.name = "veryLongPropertyNameWithoutSpaces".repeat(2);
        first.types = vec![
            "BOOLEAN NOT NULL".into(),
            "INTEGER NOT NULL".into(),
            "LIST<STRING NOT NULL> NOT NULL".into(),
            "STRING NOT NULL".into(),
        ];
        first.mandatory = Some(false);
        let full = format!(
            ":Wide.{}, {}, mandatory no",
            first.name,
            first.types.join(", ")
        );
        shell.update(cx, |s, cx| {
            s.route
                .workspace_mut()
                .get_mut(id)
                .unwrap()
                .set_catalog(CatalogState::Loaded(Box::new(catalog)));
            cx.notify();
        });
        redraw(&shell, cx);
        let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
        assert!(tree.contains(&full));
        let name = cx.debug_bounds("schema-property-0").unwrap();
        let union = cx.debug_bounds("schema-types-0").unwrap();
        let next = cx.debug_bounds("schema-property-1").unwrap();
        assert!(
            name.size.height >= px(4. * MONO.line_height_px()),
            "{name:?}"
        );
        assert!(
            union.size.height >= px(4. * SMALL.line_height_px()),
            "{union:?}"
        );
        assert!(name.bottom() < next.top() && union.bottom() < next.top());
        assert!(cx.debug_bounds("schema-profile-0").unwrap().right() <= panel.left());
    }
}

/// A catalog with one label of `n` properties.
fn wide_catalog(n: usize) -> Catalog {
    Catalog {
        source: CatalogSource::Open,
        nodes: Count::Known(1),
        relationships: Count::Known(0),
        labels: vec![LabelEntry {
            name: "Wide".into(),
            count: Count::Known(1),
            properties: (0..n)
                .map(|i| PropertyEntry {
                    name: format!("p{i:04}"),
                    types: vec!["INTEGER NOT NULL".into()],
                    mandatory: Some(true),
                })
                .collect(),
        }],
        relationship_types: Vec::new(),
        indexes: Vec::new(),
        constraints: Vec::new(),
    }
}

#[gpui::test]
fn two_thousand_rows_stay_virtualized(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    settle(&shell, cx, "the Overview's load", move |s, cx| {
        s.overview.get(id).is_some_and(|tab| !tab.is_busy(cx))
    });

    // The loaded catalog is replaced by a synthetic one of 2,000 properties.
    shell.update(cx, |s, cx| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .set_catalog(CatalogState::Loaded(Box::new(wide_catalog(2_000))));
        cx.notify();
    });
    redraw(&shell, cx);
    let (rows, count) = shell.read_with(cx, |s, _| {
        let tab = s.schema.get(id).unwrap();
        (tab.rows().len(), tab.list.count())
    });
    assert_eq!((rows, count), (2_000, 2_000));
    assert!(drawn("schema-row-0", cx));
    let built = (0..2_000)
        .filter(|at| drawn(sel(format!("schema-row-{at}")), cx))
        .count();
    let fits = (900. / ROW_HEIGHT).ceil() as usize;
    assert!(
        built > 5 && built <= fits,
        "{built} rows are built; at most {fits} fit"
    );
    assert!(!drawn("schema-row-1999", cx));

    // Scrolling builds the end, not everything.
    shell.update(cx, |s, cx| {
        s.schema.get(id).unwrap().list.scroll_to(1_999);
        cx.notify();
    });
    redraw(&shell, cx);
    assert!(drawn("schema-row-1999", cx));
    assert!(!drawn("schema-row-0", cx));

    // A frame stays quick with 2,000 rows.
    let started = Instant::now();
    for _ in 0..10 {
        redraw(&shell, cx);
    }
    let per_frame = started.elapsed() / 10;
    assert!(
        per_frame < Duration::from_millis(250),
        "a frame took {per_frame:?}"
    );
}

#[gpui::test]
fn closing_the_database_drops_its_schema_tab(cx: &mut TestAppContext) {
    let Some((_dir, basic)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &basic, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.schema.get(id).is_none()));
}

#[test]
fn words() {
    assert_eq!(count_line(16, 16), "16 properties");
    assert_eq!(count_line(1, 1), "1 property");
    assert_eq!(count_line(2, 16), "2 of 16 properties");
    assert_eq!(profile_failure(&SessionError::Cancelled), "Stopped.");
    assert_eq!(
        profile_failure(&SessionError::TimedOut {
            limit: Duration::from_secs(30)
        }),
        "Stopped after 30 s, the statement timeout."
    );
    assert!(load_failure(&SessionError::Cancelled).starts_with("Counting was stopped."));
    assert_eq!(mandatory_text(Some(true)), "yes");
    assert_eq!(mandatory_text(Some(false)), "no");
    assert_eq!(mandatory_text(None), "not known");
    let marks = [
        Mark::Indexed,
        Mark::Constrained,
        Mark::MixedTypes,
        Mark::DateAsText,
    ];
    let icons: std::collections::BTreeSet<&str> =
        marks.iter().map(|m| mark_icon(*m).name()).collect();
    assert_eq!(icons.len(), marks.len(), "each mark has its own icon");
    assert!(mark_is_warning(Mark::MixedTypes) && mark_is_warning(Mark::DateAsText));
    assert!(!mark_is_warning(Mark::Indexed) && !mark_is_warning(Mark::Constrained));
}

/// Every header title fits its column. The headers are set in CAPTION, upper
/// case and tracked; at 84 px "MANDATORY" was clipped (issue #39). Fira Code
/// advances 0.6 em, and the tracking adds 0.1 em a letter. The estimate fell
/// short of the drawn text, so 12 px more is kept as a margin: with it, the
/// old 84 px column fails this test.
#[test]
fn every_header_title_fits_its_column() {
    use crate::typography::CAPTION;
    use crate::ui::virtual_table::CELL_PADDING;
    const SLACK: f32 = 12.;
    let widths = super::table::schema_widths(0.);
    // Four post-profile icon actions fit in Profile, with their gaps.
    assert!(widths[5] - 2. * CELL_PADDING >= 4. * 26. + 3. * 10.);
    for ((_, title, _, _), width) in super::table::COLUMNS.into_iter().zip(widths) {
        let text = title.chars().count() as f32 * CAPTION.size * (0.6 + CAPTION.tracking);
        assert!(
            text + 2. * CELL_PADDING + SLACK <= width,
            "{title}: {text} px of text in a {width} px column"
        );
    }
}

#[test]
fn schema_widths_share_spare_space_and_keep_action_minimums() {
    use super::table::{COLUMNS, schema_widths};
    use relatitor_core::shell::{DEFAULT_WINDOW, MIN_CENTRE_WIDTH};

    let minimum = COLUMNS.map(|(_, _, width, _)| width);
    assert_eq!(schema_widths(MIN_CENTRE_WIDTH), minimum);
    for inspector in [INSPECTOR.max, INSPECTOR.default, INSPECTOR.min, 0.] {
        let available = DEFAULT_WINDOW.0 - RAIL_WIDTH - inspector;
        let widths = schema_widths(available);
        assert!((widths.iter().sum::<f32>() - available).abs() < 1e-3);
        let share = (available - minimum.iter().sum::<f32>()) / 3.;
        for ((width, minimum), (_, _, _, stretch)) in widths.into_iter().zip(minimum).zip(COLUMNS) {
            let expected = if stretch { minimum + share } else { minimum };
            assert!((width - expected).abs() < 1e-3);
        }
    }
}

/// Profiles row `owner`.`property` of `id`, filtered to its owner so the row
/// is in view, waits until the profile ends and redraws. Returns the row.
fn profiled(
    shell: &Entity<Shell>,
    id: DatabaseId,
    owner: &str,
    property: &str,
    cx: &mut VisualTestContext,
) -> usize {
    let at = shell
        .update(cx, |s, cx| s.start_schema_profile(id, owner, property, cx))
        .expect("the profile starts");
    settle(shell, cx, "the profile", move |s, _| {
        s.schema_profile_ended(id)
    });
    redraw(shell, cx);
    at
}

#[gpui::test]
fn profile_details_show_the_capped_count_clear_of_the_inspector(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    cx.simulate_resize(size(px(1172.), px(762.)));
    let at = profiled(&shell, id, "Event", "code", cx);
    assert!(
        drawn("schema-details", cx),
        "a completed profile opens its details"
    );
    shell.update(cx, |s, cx| {
        let tab = s.schema.get_mut(id).unwrap();
        tab.profiles.insert(
            at,
            Ok(relatitor_core::catalog::Profile {
                sampled: 1_919,
                present: 1_919,
                distinct: 1_000,
                distinct_capped: true,
                length: Some((13, 33)),
                ..Default::default()
            }),
        );
        cx.notify();
    });
    redraw(&shell, cx);
    let words = shell.read_with(cx, |s, cx| s.schema_found_words(id, at, cx).unwrap());
    assert_eq!(
        words,
        "100% of 1,919 nodes · over 1,000 distinct · length 13 to 33"
    );
    let panel = cx.debug_bounds("right-panel").unwrap();
    let text = cx.debug_bounds("schema-details-text").unwrap();
    let disclosure = sel(format!("schema-disclosure-{at}"));
    assert!(text.size.width > px(700.) && text.right() < panel.left());
    assert!(cx.debug_bounds(disclosure).unwrap().right() <= panel.left());
    click(disclosure, cx);
    assert!(!drawn("schema-details", cx));
    click(disclosure, cx);
    assert!(drawn("schema-details", cx));
    shell.update(cx, |s, cx| {
        super::state::set_owner_filter(s, id, Some("Place".into()), cx)
    });
    redraw(&shell, cx);
    assert!(
        !drawn("schema-details", cx),
        "changing owners hides unrelated details"
    );
}

#[gpui::test]
fn open_in_query_loads_the_first_profile_statement_without_running(cx: &mut TestAppContext) {
    use crate::query_runner::RunState;
    use relatitor_core::catalog::profile_statements;
    use relatitor_core::query::{ParamKind, param_row};
    use relatitor_core::shell::ResultSlot;
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
        settle(&shell, cx, "the rows", listed(id));
        let at = profiled(&shell, id, "Event", "reported", cx);
        assert!(
            shell.read_with(cx, |s, _| s.schema.get(id).unwrap().profiles[&at].is_ok()),
            "{choice:?}: the profile finishes"
        );
        let (statement, params) = shell.read_with(cx, |s, _| {
            let row = &s.schema.get(id).unwrap().rows()[at];
            profile_statements(row)
                .into_iter()
                .next()
                .expect("a profile runs at least one statement")
        });
        let expected: Vec<(String, ParamKind, String)> = params
            .iter()
            .map(|(name, value)| {
                let row = param_row(name, value);
                (row.name, row.kind, row.text)
            })
            .collect();
        assert_eq!(
            expected
                .iter()
                .map(|(name, kind, _)| (name.as_str(), *kind))
                .collect::<Vec<_>>(),
            [
                ("property", ParamKind::String),
                ("sample", ParamKind::Integer)
            ],
            "{choice:?}: the first statement takes the property and the sample"
        );

        click(sel(format!("schema-open-query-{at}")), cx);
        let shown = shell.read_with(cx, |s, cx| {
            let tab = s.query.get(id).expect("Open in Query makes the Query tab");
            (
                s.route().tab(),
                tab.editor.read(cx).text().to_owned(),
                tab.params
                    .to_rows(cx)
                    .into_iter()
                    .map(|row| (row.name, row.kind, row.text))
                    .collect::<Vec<_>>(),
                tab.params.is_open(),
                *tab.runner.read(cx).state() == RunState::Idle,
                *s.workspace().get(id).unwrap().result() == ResultSlot::Empty,
            )
        });
        let (tab, text, rows, params_open, idle, empty) = shown;
        assert_eq!(tab, DatabaseTab::Query, "{choice:?}");
        assert_eq!(text, statement, "{choice:?}: the first statement");
        assert_eq!(rows, expected, "{choice:?}: its parameters are bound");
        assert!(params_open, "{choice:?}: the Params panel shows them");
        assert!(idle && empty, "{choice:?}: nothing ran");
        redraw(&shell, cx);
        assert!(drawn("query-editor", cx) && drawn("query-params", cx));
        let editor = shell.read_with(cx, |s, cx| s.query.get(id).unwrap().editor.focus_handle(cx));
        assert!(cx.update(|window, _| editor.is_focused(window)));
    }
}

#[gpui::test]
fn a_stale_profile_handoff_keeps_schema_focus_and_the_existing_query(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (shell, cx) = open_shell(choice, cx);
        let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
        settle(&shell, cx, "the rows", listed(id));
        let at = profiled(&shell, id, "Event", "reported", cx);
        shell.update(cx, |s, cx| {
            s.open_in_query(id, "RETURN 42".into(), Params::new(), cx);
            s.select_tab(DatabaseTab::Schema, cx);
        });
        redraw(&shell, cx);
        cx.update(|window, cx| {
            shell.update(cx, |s, cx| {
                let tab = s.schema.get_mut(id).unwrap();
                let focus = tab.search.focus_handle(cx);
                window.focus(&focus, cx);
                let previous = tab.rows.clone();
                // A later catalog can reuse the old numeric position.
                tab.rows = std::rc::Rc::new(super::state::Rows {
                    rows: previous.rows.clone(),
                    counts: previous.counts.clone(),
                });
                assert!(tab.profiles.contains_key(&at));
                super::state::open_profile_in_query(s, id, at, &previous, window, cx);
                assert!(focus.is_focused(window));
                assert_eq!(s.route().tab(), DatabaseTab::Schema);
                assert_eq!(s.query.get(id).unwrap().editor.read(cx).text(), "RETURN 42");
            })
        });
    }
}

#[gpui::test]
fn query_wrap_reviews_the_whole_person_profile_before_run(cx: &mut TestAppContext) {
    use crate::shell::{keys, tests::press};
    use gpui::Focusable;
    use relatitor_core::{catalog::profile_statements, shell::ResultSlot};
    let Some((_dir, path)) = copy_of("ontology.rl") else {
        return;
    };
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        let id = open_on(&shell, &path, DatabaseTab::Schema, cx);
        settle(&shell, cx, "the rows", listed(id));
        let at = profiled(&shell, id, "Person", "age", cx);
        let (statement, params) = shell.read_with(cx, |s, _| {
            profile_statements(&s.schema.get(id).unwrap().rows()[at]).remove(0)
        });
        click(sel(format!("schema-open-query-{at}")), cx);
        assert!(drawn("sidebar", cx) && drawn("right-panel", cx));
        assert!(drawn("query-params-panel", cx) && drawn("query-wrap", cx));
        let editor = shell.read_with(cx, |s, cx| {
            let tab = s.query.get(id).unwrap();
            assert_eq!(tab.params.rows().len(), 2);
            assert_eq!(s.workspace().get(id).unwrap().result(), &ResultSlot::Empty);
            assert!(!tab.is_busy(cx));
            assert_eq!(tab.editor.read(cx).cursor(), 0);
            assert_eq!(tab.editor.read(cx).text(), statement);
            tab.editor.clone()
        });
        let bounds = |cx: &mut VisualTestContext| cx.debug_bounds("query-editor").unwrap();
        let compact = bounds(cx);
        let expand = keys("cmd-shift-e", "ctrl-shift-e");
        let wrap = keys("cmd-shift-l", "ctrl-shift-l");
        press(expand, cx);
        assert!(bounds(cx).size.height > compact.size.height);
        press(expand, cx);
        assert_eq!(bounds(cx).size.height, compact.size.height);
        assert!(cx.update(|window, cx| editor.focus_handle(cx).is_focused(window)));
        press("end", cx);
        let caret = editor.read_with(cx, |e, _| {
            assert_eq!(e.cursor(), statement.len());
            assert_eq!(e.scroll_x(), px(0.));
            e.cursor_bounds().unwrap()
        });
        assert!(
            compact.contains(&caret.bottom_right()),
            "{compact:?} {caret:?}"
        );
        press(wrap, cx);
        assert!(bounds(cx).size.height < compact.size.height);
        assert!(editor.read_with(cx, |e, _| e.scroll_x()) > px(0.));
        press(wrap, cx);
        press(keys("cmd-a cmd-c", "ctrl-a ctrl-c"), cx);
        let copied = cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap());
        assert_eq!(copied, statement);
        press(expand, cx);
        press(keys("cmd-enter", "ctrl-enter"), cx);
        settle(&shell, cx, "the profile result", |s, cx| {
            !s.query.get(id).unwrap().is_busy(cx)
        });
        shell.read_with(cx, |s, _| {
            let ResultSlot::Ready(result) = s.workspace().get(id).unwrap().result() else {
                panic!("no profile result")
            };
            assert_eq!(result.request.statement, statement);
            assert_eq!(result.request.params, params);
            assert_eq!(result.output.rows().unwrap().rows.len(), 1);
        });
        redraw(&shell, cx);
        let result = cx.debug_bounds("cell-0-0").expect("profile result");
        let query = cx.debug_bounds("query-tab").unwrap();
        assert!(result.bottom() < query.bottom(), "{result:?} {query:?}");
        shell.update(cx, |s, cx| {
            s.set_panel_width(crate::shell::Side::Right, 220., cx);
            s.route.toggle_ask();
            cx.notify();
        });
        redraw(&shell, cx);
        let ask = cx.debug_bounds("ask-body").expect("narrow Ask rail");
        assert!(ask.size.width <= px(220.) && bounds(cx).right() <= ask.left());
        assert!(drawn("cell-0-0", cx));
    }
}

#[gpui::test]
fn the_open_in_query_button_shows_only_after_a_profile(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    shell.update(cx, |s, cx| {
        super::state::set_owner_filter(s, id, Some("Event".into()), cx)
    });
    redraw(&shell, cx);
    let code = row_of(&shell, id, "Event", "code", cx);
    assert!(drawn(sel(format!("schema-profile-{code}")), cx));
    for row in visible(&shell, id, cx) {
        assert!(
            !drawn(sel(format!("schema-open-query-{row}")), cx),
            "row {row}: no Open in Query before a profile"
        );
    }

    let at = profiled(&shell, id, "Event", "code", cx);
    assert_eq!(at, code);
    let open = sel(format!("schema-open-query-{at}"));
    assert!(drawn(open, cx), "Open in Query shows once the profile ends");
    // Profile again, then Open in Query, then the words.
    let again = cx
        .debug_bounds(sel(format!("schema-profile-{at}")))
        .unwrap();
    let button = cx.debug_bounds(open).unwrap();
    assert!(again.right() <= button.left(), "{again:?} then {button:?}");
    if let Some(found) = cx.debug_bounds(sel(format!("schema-found-{at}"))) {
        assert!(button.right() <= found.left(), "{button:?} then {found:?}");
    }
    let others = visible(&shell, id, cx)
        .into_iter()
        .filter(|&row| row != at)
        .filter(|&row| drawn(sel(format!("schema-open-query-{row}")), cx))
        .count();
    assert_eq!(others, 0, "only the profiled row has it");
}

/// Issue #252: `open_schema_at` shows the Schema tab filtered to one owner,
/// the owner list closed and the search cleared, so every property of it
/// shows; the filter survives the catalog being read again.
#[gpui::test]
fn open_schema_at_filters_to_one_owner_and_clears_the_search(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_on(&shell, &typed, DatabaseTab::Schema, cx);
    settle(&shell, cx, "the rows", listed(id));
    redraw(&shell, cx);
    click("schema-search", cx);
    cx.simulate_input("URL");
    click("schema-owner-filter", cx);
    redraw(&shell, cx);
    assert!(shell.read_with(cx, |s, _| s.schema.get(id).unwrap().owner_open));

    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    shell.update(cx, |s, cx| s.open_schema_at(id, "Place", cx));
    redraw(&shell, cx);
    let (tab, filter, open, search) = shell.read_with(cx, |s, cx| {
        let tab = s.schema.get(id).unwrap();
        (
            s.route().tab(),
            tab.owner_filter.clone(),
            tab.owner_open,
            tab.search.read(cx).text().to_owned(),
        )
    });
    assert_eq!(tab, DatabaseTab::Schema);
    assert_eq!(filter.as_deref(), Some("Place"));
    assert!(!open, "the owner list is closed");
    assert_eq!(search, "", "the search is cleared");
    let rows = shell.read_with(cx, |s, _| s.schema.get(id).unwrap().rows().to_vec());
    let shown = visible(&shell, id, cx);
    assert_eq!(shown.len(), 6, "every property of Place");
    assert!(shown.iter().all(|&at| rows[at].owner.name() == "Place"));

    // Read again from the Overview: the rows go while it reads, the filter
    // stays, and applies once they are back.
    shell.update(cx, |s, cx| crate::shell::tabs::reload_overview(s, id, cx));
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.schema.get(id).unwrap().owner_filter.clone()),
        Some("Place".to_owned())
    );
    settle(&shell, cx, "the rows again", listed(id));
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.schema.get(id).unwrap().owner_filter.clone()),
        Some("Place".to_owned())
    );
    assert_eq!(visible(&shell, id, cx).len(), 6);
}

/// A filter set before the Schema tab or the catalog exists is kept through
/// the catalog's first load; a name the loaded catalog does not hold is
/// dropped then.
#[gpui::test]
fn a_filter_set_before_the_catalog_loads_survives_it(cx: &mut TestAppContext) {
    let Some((_dir, typed)) = copy_of("typed.rl") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, cx);
    let id = open_on(&shell, &typed, DatabaseTab::Query, cx);
    assert!(shell.read_with(cx, |s, _| s.schema.get(id).is_none()));
    shell.update(cx, |s, cx| s.open_schema_at(id, "Event", cx));
    settle(&shell, cx, "the rows", listed(id));
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.schema.get(id).unwrap().owner_filter.clone()),
        Some("Event".to_owned())
    );
    let rows = shell.read_with(cx, |s, _| s.schema.get(id).unwrap().rows().to_vec());
    let shown = visible(&shell, id, cx);
    assert!(!shown.is_empty() && shown.len() < rows.len());
    assert!(shown.iter().all(|&at| rows[at].owner.name() == "Event"));

    // A name with no rows, then a reload: dropped once the catalog is in.
    shell.update(cx, |s, cx| s.open_schema_at(id, "Nowhere", cx));
    shell.update(cx, |s, cx| crate::shell::tabs::reload_overview(s, id, cx));
    settle(&shell, cx, "the unknown filter is dropped", |s, _| {
        s.schema
            .get(id)
            .is_some_and(|tab| !tab.rows().is_empty() && tab.owner_filter.is_none())
    });
}
