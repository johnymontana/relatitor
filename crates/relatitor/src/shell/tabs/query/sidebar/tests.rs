//! The Query sidebar's labels, types and saved statements, headless (issue
//! #34). No graph surface is made (`SurfacePolicy::Never`), so these run on
//! every platform in CI.
//!
//! The database is a small store the embedded engine writes in a temporary
//! folder, so no fixture is needed. Settings, where a test keeps any, are in
//! another temporary folder (`SettingsStore::at`), never the real one.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Entity, Focusable, Modifiers, Pixels, TestAppContext, VisualTestContext, px, size,
};
use relatitor_core::catalog::{CatalogState, Count};
use relatitor_core::query::history::store_identity;
use relatitor_core::query::sample::{SAMPLE_LIMIT, label_sample, relationship_type_sample};
use relatitor_core::query::{ParamKind, ParamRow, QueryOutput};
use relatitor_core::result::Value;
use relatitor_core::session::{Params, RunOptions, SessionError};
use relatitor_core::settings::{SavedParameter, SavedQuery, SettingsStore, ThemeChoice};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, OpenState, PreferencesState, ResultSlot, ShellLayout,
};

use super::catalog::{EntryRow, entry_rows};
use super::row_menu::RowMenu;
use super::saved::{KEEP_VALUES_LABEL, NAMES_ONLY_NOTE, VALUES_NOTE, confirm_words};
use super::{SaveStatement, SavedEdit};
use crate::query_runner::POLL_INTERVAL;
use crate::shell::registry::{ActionScope, MapsTo, registry};
use crate::shell::{Shell, SurfacePolicy, key_bindings};
use crate::theme;
use crate::typography::MONO;
use crate::ui;

const PATIENCE: Duration = Duration::from_secs(60);

/// How many `:Person` nodes the store has: more than a sample asks for.
const PEOPLE: usize = 30;

/// A temporary folder, removed when dropped.
pub(super) struct TempFolder(PathBuf);

impl TempFolder {
    pub(super) fn new(what: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "relatitor-sidebar-test-{what}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        Self(path)
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A directory store: `:Person` nodes with `name` and `age`, two `:My Label`
/// nodes, `:KNOWS` between people and one `:Tick`s` relationship.
pub(super) fn small_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new("db");
    let path = dir.path().join("people");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    for statement in [
        format!(
            "UNWIND range(1, {PEOPLE}) AS i \
             CREATE (:Person {{name: 'p' + toString(i), age: i}})"
        ),
        "CREATE (:`My Label` {title: 'one'}), (:`My Label` {title: 'two'})".to_owned(),
        "MATCH (a:Person), (b:Person) WHERE b.age = a.age + 1 CREATE (a)-[:KNOWS]->(b)".to_owned(),
        "MATCH (a:`My Label` {title: 'one'}), (b:Person {age: 1}) \
         CREATE (a)-[:`Tick``s` {since: 2020}]->(b)"
            .to_owned(),
    ] {
        conn.query(&statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

pub(super) fn open_shell<'a>(
    settings: Option<&SettingsStore>,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    open_shell_in(ThemeChoice::Dark, settings, cx)
}

pub(super) fn open_shell_in<'a>(
    choice: ThemeChoice,
    settings: Option<&SettingsStore>,
    cx: &'a mut TestAppContext,
) -> (Entity<Shell>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let store = settings.cloned();
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            store,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    // Tall, so every section of the sidebar is drawn.
    cx.simulate_resize(size(px(1280.), px(2000.)));
    cx.run_until_parked();
    (shell, cx)
}

/// Advances the test clock and real time until `until` holds.
pub(super) fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    until: impl Fn(&Shell, &gpui::App) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        // A frame runs `prepare`, which starts the catalog loading.
        shell.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        if cx.update(|_, cx| until(shell.read(cx), cx)) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not happen");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens `path` on the Query tab and waits for its catalog and its saved
/// statements to be read.
pub(super) fn open_query(
    shell: &Entity<Shell>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = shell.update(cx, |s, cx| {
        s.open_database(DatabaseRef::from_path(path), cx)
    });
    settle(shell, cx, "the store opened", |s, _| {
        s.workspace().get(id).map(|db| db.state().clone()) != Some(OpenState::Opening)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .workspace()
            .get(id)
            .map(|db| db.state().clone())),
        Some(OpenState::Open)
    );
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    settle(shell, cx, "the catalog and preferences loaded", |s, _| {
        let db = s.workspace().get(id).unwrap();
        s.query.get(id).is_some()
            && db.catalog().is_loaded()
            && matches!(db.preferences(), PreferencesState::Loaded(_))
    });
    id
}

fn rows(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (Vec<EntryRow>, Vec<EntryRow>) {
    shell.read_with(cx, |s, _| {
        entry_rows(s.workspace().get(id).unwrap().catalog())
    })
}

fn label_index(
    shell: &Entity<Shell>,
    id: DatabaseId,
    name: &str,
    cx: &mut VisualTestContext,
) -> usize {
    rows(shell, id, cx)
        .0
        .iter()
        .position(|row| row.name == name)
        .unwrap_or_else(|| panic!("label {name} is listed"))
}

fn type_index(
    shell: &Entity<Shell>,
    id: DatabaseId,
    name: &str,
    cx: &mut VisualTestContext,
) -> usize {
    rows(shell, id, cx)
        .1
        .iter()
        .position(|row| row.name == name)
        .unwrap_or_else(|| panic!("type {name} is listed"))
}

pub(super) fn redraw(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
}

/// Where the element with debug selector `selector` was drawn, if it was.
pub(super) fn bounds(selector: &str, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    // The test context takes a selector that lives for the whole test run.
    let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(selector)
}

pub(super) fn click(selector: &str, modifiers: Modifiers, cx: &mut VisualTestContext) {
    let at = bounds(selector, cx).unwrap_or_else(|| panic!("{selector} is drawn"));
    cx.simulate_click(at.center(), modifiers);
    cx.run_until_parked();
}

/// Opens a row's More menu with a click on its button `more`, then clicks
/// the menu's item `item` (issue #385).
pub(super) fn pick_from_menu(
    shell: &Entity<Shell>,
    more: &str,
    item: &str,
    cx: &mut VisualTestContext,
) {
    redraw(shell, cx);
    click(more, Modifiers::none(), cx);
    redraw(shell, cx);
    click(item, Modifiers::none(), cx);
    redraw(shell, cx);
}

/// Presses and releases `key`. A focused button clicks on the release, as
/// on a real keyboard; `simulate_keystrokes` sends only the press.
pub(super) fn press(key: &'static str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(key);
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse(key).unwrap_or_else(|_| panic!("{key} is a key")),
    });
    cx.run_until_parked();
}

/// The row whose More menu is open in database `id`'s sidebar.
pub(super) fn open_menu(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<RowMenu> {
    shell.read_with(cx, |s, _| s.open_row_menu_of(id))
}

/// How many characters of Fira Code at the mono size fit in `width`: its
/// advance is 0.6 of the size.
pub(super) fn mono_chars(width: Pixels) -> usize {
    (f32::from(width) / (MONO.size * 0.6)).floor() as usize
}

pub(super) fn editor_text(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> String {
    shell.read_with(cx, |s, cx| {
        s.query.get(id).unwrap().editor.read(cx).text().to_owned()
    })
}

pub(super) fn set_editor(
    shell: &Entity<Shell>,
    id: DatabaseId,
    text: &str,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        let editor = s.query.get(id).unwrap().editor.clone();
        editor.update(cx, |e, cx| e.set_text(text, cx));
    });
    cx.run_until_parked();
}

/// A count straight from the store, to check the catalog's against.
fn count_of(
    shell: &Entity<Shell>,
    id: DatabaseId,
    statement: &str,
    cx: &mut VisualTestContext,
) -> u64 {
    let pending = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .and_then(|db| db.session())
            .expect("an open session")
            .run(statement, Params::new(), RunOptions::default())
    });
    match pending.wait().expect("the count runs").rows[0][0] {
        Value::Integer(n) => u64::try_from(n).unwrap(),
        ref other => panic!("a count, not {other:?}"),
    }
}

pub(super) fn saved_queries(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Vec<SavedQuery> {
    shell.read_with(cx, |s, _| {
        match s.workspace().get(id).unwrap().preferences() {
            PreferencesState::Loaded(prefs) => prefs.saved_queries.clone(),
            other => panic!("preferences loaded, not {other:?}"),
        }
    })
}

fn param_rows(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<ParamRow> {
    shell.read_with(cx, |s, cx| s.query.get(id).unwrap().params.to_rows(cx))
}

pub(super) fn is_idle(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, cx| !s.query.get(id).unwrap().is_busy(cx))
}

pub(super) fn type_name(
    shell: &Entity<Shell>,
    id: DatabaseId,
    name: &str,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        let input = s.query.get(id).unwrap().sidebar.name_input.clone();
        input.update(cx, |i, cx| i.set_text(name, cx));
    });
    cx.run_until_parked();
}

#[gpui::test]
fn labels_and_types_are_listed_with_the_overviews_counts(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("sidebar-labels").is_some());
    assert!(cx.debug_bounds("sidebar-types").is_some());
    assert!(cx.debug_bounds("sidebar-counting").is_none(), "loaded");

    let (labels, types) = rows(&shell, id, cx);
    let names: Vec<&str> = labels.iter().map(|r| r.name.as_str()).collect();
    assert!(
        names.contains(&"Person") && names.contains(&"My Label"),
        "{names:?}"
    );
    let type_names: Vec<&str> = types.iter().map(|r| r.name.as_str()).collect();
    assert!(
        type_names.contains(&"KNOWS") && type_names.contains(&"Tick`s"),
        "{type_names:?}"
    );
    for ix in 0..labels.len() {
        assert!(bounds(&format!("sidebar-label-{ix}"), cx).is_some());
    }
    for ix in 0..types.len() {
        assert!(bounds(&format!("sidebar-type-{ix}"), cx).is_some());
    }

    // The sidebar's counts are the catalog's known counts, the numbers the
    // Overview's rows are given, and they are right.
    let catalog = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .catalog()
            .catalog()
            .cloned()
            .unwrap()
    });
    for (row, entry) in labels.iter().zip(&catalog.labels) {
        assert_eq!(row.name, entry.name);
        assert_eq!(row.count, entry.count.known());
    }
    for (row, entry) in types.iter().zip(&catalog.relationship_types) {
        assert_eq!(row.name, entry.name);
        assert_eq!(row.count, entry.count.known());
    }
    let person = &labels[label_index(&shell, id, "Person", cx)];
    assert_eq!(person.count, Some(PEOPLE as u64));
    assert_eq!(
        person.count,
        Some(count_of(&shell, id, "MATCH (n:Person) RETURN count(n)", cx))
    );
    let knows = &types[type_index(&shell, id, "KNOWS", cx)];
    assert_eq!(
        knows.count,
        Some(count_of(
            &shell,
            id,
            "MATCH ()-[r:KNOWS]->() RETURN count(r)",
            cx
        ))
    );
    assert_eq!(knows.count, Some(PEOPLE as u64 - 1));

    // The Overview draws the same catalog: switching to it reads nothing new.
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Overview, cx));
    redraw(&shell, cx);
    assert!(cx.debug_bounds("overview-labels").is_some());
    let after = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(id)
            .unwrap()
            .catalog()
            .catalog()
            .cloned()
            .unwrap()
    });
    assert_eq!(after.labels, catalog.labels);
    assert_eq!(
        after.labels.iter().map(|l| l.count).collect::<Vec<_>>(),
        catalog
            .labels
            .iter()
            .map(|l| l.count)
            .collect::<Vec<Count>>()
    );
}

#[gpui::test]
fn a_click_on_a_label_or_type_runs_its_sample(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    redraw(&shell, cx);

    let person = label_index(&shell, id, "Person", cx);
    click(&format!("sidebar-label-{person}"), Modifiers::none(), cx);
    assert_eq!(editor_text(&shell, id, cx), label_sample("Person"));
    settle(&shell, cx, "the sample ran", |s, cx| {
        !s.query.get(id).unwrap().is_busy(cx)
            && matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Ready(_)
            )
    });
    let result = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone());
    let ResultSlot::Ready(result) = result else {
        panic!("a result");
    };
    assert_eq!(result.request.statement, label_sample("Person"));
    let QueryOutput::Rows(set) = &result.output else {
        panic!("rows");
    };
    assert_eq!(set.rows.len(), SAMPLE_LIMIT);
    for row in &set.rows {
        match &row[0] {
            Value::Node(node) => assert_eq!(node.labels, ["Person"]),
            other => panic!("a node, not {other:?}"),
        }
    }

    // A type with a backtick in its name: quoted by the core, its ends come
    // with it.
    let ticks = type_index(&shell, id, "Tick`s", cx);
    redraw(&shell, cx);
    click(&format!("sidebar-type-{ticks}"), Modifiers::none(), cx);
    assert_eq!(
        editor_text(&shell, id, cx),
        relationship_type_sample("Tick`s")
    );
    settle(&shell, cx, "the type sample ran", |s, cx| {
        !s.query.get(id).unwrap().is_busy(cx)
            && matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Ready(r) if r.request.statement == relationship_type_sample("Tick`s")
            )
    });
    let result = shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone());
    let ResultSlot::Ready(result) = result else {
        panic!("a result");
    };
    let QueryOutput::Rows(set) = &result.output else {
        panic!("rows");
    };
    assert_eq!(set.rows.len(), 1);
    assert!(matches!(&set.rows[0][1], Value::Relationship(r) if r.rel_type == "Tick`s"));
}

#[gpui::test]
fn option_click_inserts_at_the_cursor_and_runs_nothing(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    set_editor(&shell, id, "", cx);
    redraw(&shell, cx);

    let spaced = label_index(&shell, id, "My Label", cx);
    click(&format!("sidebar-label-{spaced}"), Modifiers::alt(), cx);
    assert_eq!(editor_text(&shell, id, cx), ":`My Label`");
    let knows = type_index(&shell, id, "KNOWS", cx);
    click(&format!("sidebar-type-{knows}"), Modifiers::alt(), cx);
    assert_eq!(editor_text(&shell, id, cx), ":`My Label`:KNOWS");

    // Nothing ran, and the editor has the focus to go on typing.
    assert!(is_idle(&shell, id, cx));
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().last_request.is_none()));
    assert_eq!(
        shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone()),
        ResultSlot::Empty
    );
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    assert!(cx.update(|window, cx| editor.focus_handle(cx).is_focused(window)));
}

#[gpui::test]
fn a_label_opens_to_its_properties_which_insert(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    set_editor(&shell, id, "", cx);
    redraw(&shell, cx);

    let person = label_index(&shell, id, "Person", cx);
    let props = rows(&shell, id, cx).0[person].properties.clone();
    let names: Vec<&str> = props.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["age", "name"]);
    assert!(bounds(&format!("sidebar-label-{person}-prop-0"), cx).is_none());
    click(
        &format!("sidebar-label-chevron-{person}"),
        Modifiers::none(),
        cx,
    );
    redraw(&shell, cx);
    assert!(shell.read_with(cx, |s, _| {
        s.query
            .get(id)
            .unwrap()
            .sidebar
            .open_labels
            .contains("Person")
    }));
    click(
        &format!("sidebar-label-{person}-prop-1"),
        Modifiers::none(),
        cx,
    );
    assert_eq!(editor_text(&shell, id, cx), "name");
    assert!(is_idle(&shell, id, cx));
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().last_request.is_none()));

    // A type's properties too.
    let ticks = type_index(&shell, id, "Tick`s", cx);
    click(
        &format!("sidebar-type-chevron-{ticks}"),
        Modifiers::none(),
        cx,
    );
    redraw(&shell, cx);
    click(
        &format!("sidebar-type-{ticks}-prop-0"),
        Modifiers::none(),
        cx,
    );
    assert_eq!(editor_text(&shell, id, cx), "namesince");

    // The chevron closes it again.
    click(
        &format!("sidebar-label-chevron-{person}"),
        Modifiers::none(),
        cx,
    );
    redraw(&shell, cx);
    assert!(bounds(&format!("sidebar-label-{person}-prop-0"), cx).is_none());
}

#[gpui::test]
fn save_rename_and_delete_a_statement(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    let statement = "MATCH (p:Person) WHERE p.age > $min\nRETURN p";
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            statement.into(),
            Params::from([("min".to_owned(), Value::Integer(20))]),
            cx,
        )
    });
    redraw(&shell, cx);

    // Save opens the name field with the first line, and the note.
    click("saved-save", Modifiers::none(), cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("saved-name-field").is_some());
    assert!(cx.debug_bounds("saved-values-note").is_some());
    assert_eq!(
        VALUES_NOTE,
        "Parameter values are saved with it. Values can hold secrets."
    );
    let offered = shell.read_with(cx, |s, cx| {
        s.query
            .get(id)
            .unwrap()
            .sidebar
            .name_input
            .read(cx)
            .text()
            .to_owned()
    });
    assert_eq!(offered, "MATCH (p:Person) WHERE p.age > $min");
    type_name(&shell, id, "Adults", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    assert_eq!(
        saved_queries(&shell, id, cx),
        [SavedQuery {
            name: "Adults".into(),
            description: String::new(),
            statement: statement.into(),
            parameters: vec![SavedParameter {
                name: "min".into(),
                value: Value::Integer(20),
            }],
            keeps_values: true,
            parameter_names: Vec::new(),
        }]
    );
    redraw(&shell, cx);
    assert!(cx.debug_bounds("saved-name-field").is_none());
    assert!(cx.debug_bounds("saved-row-0").is_some());

    // The action opens the field too; a taken name is refused with the words.
    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    cx.dispatch_action(SaveStatement);
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().sidebar.editing),
        Some(SavedEdit::New)
    );
    type_name(&shell, id, " adults ", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("saved-name-error").is_some());
    assert_eq!(
        shell.read_with(cx, |s, _| s
            .query
            .get(id)
            .unwrap()
            .sidebar
            .name_error
            .clone()),
        Some("A saved statement already has this name.".into())
    );
    assert_eq!(saved_queries(&shell, id, cx).len(), 1);
    type_name(&shell, id, "Everyone", cx);
    set_editor(&shell, id, "MATCH (p:Person) RETURN p", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    assert_eq!(saved_queries(&shell, id, cx).len(), 2);

    // Rename: a name the other has is refused, a new one is kept.
    redraw(&shell, cx);
    pick_from_menu(&shell, "saved-more-1", "saved-rename-1", cx);
    redraw(&shell, cx);
    assert!(
        cx.debug_bounds("saved-values-note").is_none(),
        "no note to rename"
    );
    type_name(&shell, id, "ADULTS", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    assert_eq!(saved_queries(&shell, id, cx)[1].name, "Everyone");
    type_name(&shell, id, "Everybody", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    assert_eq!(saved_queries(&shell, id, cx)[1].name, "Everybody");

    // Delete asks first.
    redraw(&shell, cx);
    pick_from_menu(&shell, "saved-more-0", "saved-delete-0", cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("saved-confirm-delete").is_some());
    assert_eq!(confirm_words("Adults"), "Delete Adults?");
    assert_eq!(
        saved_queries(&shell, id, cx).len(),
        2,
        "nothing deleted yet"
    );
    click("saved-delete-confirm", Modifiers::none(), cx);
    let left = saved_queries(&shell, id, cx);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name, "Everybody");

    // The settings store has the same list.
    settings.flush().unwrap();
    let read = SettingsStore::at(settings_dir.path())
        .load_database(&store_identity(&DatabaseRef::from_path(&path)))
        .unwrap();
    assert_eq!(read.saved_queries, left);
}

#[gpui::test]
fn a_saved_statement_reloads_with_its_parameters_after_a_restart(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    let statement = "MATCH (p:Person) WHERE p.age >= $min AND p.age < $max AND p.name <> $name \
                     AND $flag AND size($tags) = 2 RETURN p";
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            statement.into(),
            Params::from([
                ("min".to_owned(), Value::Integer(3)),
                ("max".to_owned(), Value::Float(10.5)),
                ("name".to_owned(), Value::String("p4".into())),
                ("flag".to_owned(), Value::Boolean(true)),
                (
                    "tags".to_owned(),
                    Value::List(vec![Value::Integer(1), Value::String("two".into())]),
                ),
            ]),
            cx,
        )
    });
    redraw(&shell, cx);
    click("saved-save", Modifiers::none(), cx);
    type_name(&shell, id, "Typed", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    let saved = saved_queries(&shell, id, cx);
    assert_eq!(saved.len(), 1);
    // The first shell's own saves (its layout) are done before the restart.
    cx.executor().advance_clock(crate::shell::SAVE_DELAY);
    cx.run_until_parked();
    settings.flush().unwrap();

    // The next launch: a new store over the same folder.
    let reopened = SettingsStore::at(settings_dir.path());
    let read = reopened
        .load_database(&store_identity(&DatabaseRef::from_path(&path)))
        .unwrap();
    assert_eq!(read.saved_queries, saved, "saved with every value and type");
    // The window draws the new shell in place of the first.
    let restarted = cx.update(|window, cx| {
        let store = reopened.clone();
        window.replace_root(cx, |window, cx| {
            Shell::new(
                ShellLayout::default(),
                Some(store),
                SurfacePolicy::Never,
                window,
                cx,
            )
        })
    });
    drop(shell);
    let again = open_query(&restarted, &path, cx);
    assert_eq!(saved_queries(&restarted, again, cx), saved);

    // Loading it by name, as the palette will, fills the editor and the
    // Params rows with each value and its kind; nothing runs.
    set_editor(&restarted, again, "RETURN 1", cx);
    restarted.update(cx, |s, cx| s.open_saved_query(again, "TYPED", cx));
    cx.run_until_parked();
    assert_eq!(editor_text(&restarted, again, cx), statement);
    let mut params: Vec<(String, ParamKind, String)> = param_rows(&restarted, again, cx)
        .into_iter()
        .map(|row| (row.clean_name().to_owned(), row.kind, row.text))
        .collect();
    params.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        params,
        [
            ("flag".to_owned(), ParamKind::Boolean, "true".to_owned()),
            ("max".to_owned(), ParamKind::Float, "10.5".to_owned()),
            ("min".to_owned(), ParamKind::Integer, "3".to_owned()),
            ("name".to_owned(), ParamKind::String, "p4".to_owned()),
            ("tags".to_owned(), ParamKind::Json, "[1,\"two\"]".to_owned()),
        ]
    );
    assert!(is_idle(&restarted, again, cx));
    assert!(restarted.read_with(cx, |s, _| {
        s.query.get(again).unwrap().last_request.is_none()
    }));
}

fn keep_values(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    shell.read_with(cx, |s, _| s.query.get(id).unwrap().sidebar.keep_values)
}

#[gpui::test]
fn keep_parameter_values_off_saves_names_that_load_empty(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    let statement = "MATCH (p:Person) WHERE p.name = $name AND p.token = $token RETURN p";
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            statement.into(),
            Params::from([
                ("name".to_owned(), Value::String("p4".into())),
                (
                    "token".to_owned(),
                    Value::String("s3cret-token-value".into()),
                ),
            ]),
            cx,
        )
    });
    redraw(&shell, cx);

    // The field opens with the switch on, and the warning under it.
    click("saved-save", Modifiers::none(), cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("saved-keep-values").is_some());
    assert!(keep_values(&shell, id, cx), "on by default");
    assert!(cx.debug_bounds("saved-values-note").is_some());
    assert!(cx.debug_bounds("saved-names-only-note").is_none());
    assert_eq!(KEEP_VALUES_LABEL, "Keep parameter values");

    // A click on the switch turns it off: the warning goes, the names-only
    // line shows. The switch is at the start of its row.
    let at = bounds("saved-keep-values", cx).unwrap();
    let track = gpui::point(at.origin.x + px(14.), at.center().y);
    cx.simulate_click(track, Modifiers::none());
    cx.run_until_parked();
    redraw(&shell, cx);
    assert!(!keep_values(&shell, id, cx), "turned off");
    assert!(cx.debug_bounds("saved-values-note").is_none());
    assert!(cx.debug_bounds("saved-names-only-note").is_some());
    assert_eq!(NAMES_ONLY_NOTE, "Only the parameter names are saved.");

    type_name(&shell, id, "By token", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    assert_eq!(
        saved_queries(&shell, id, cx),
        [SavedQuery {
            name: "By token".into(),
            description: String::new(),
            statement: statement.into(),
            parameters: Vec::new(),
            keeps_values: false,
            parameter_names: vec!["name".into(), "token".into()],
        }]
    );

    // Loading it lists the names, empty; nothing runs.
    set_editor(&shell, id, "RETURN 1", cx);
    redraw(&shell, cx);
    click("saved-row-0", Modifiers::none(), cx);
    assert_eq!(editor_text(&shell, id, cx), statement);
    let rows: Vec<(String, String)> = param_rows(&shell, id, cx)
        .into_iter()
        .map(|row| (row.clean_name().to_owned(), row.text))
        .collect();
    assert_eq!(
        rows,
        [
            ("name".to_owned(), String::new()),
            ("token".to_owned(), String::new()),
        ]
    );
    assert!(is_idle(&shell, id, cx));

    // The switch is remembered: the next save field opens with it off, as it
    // was saved (issue #322).
    redraw(&shell, cx);
    click("saved-save", Modifiers::none(), cx);
    redraw(&shell, cx);
    assert!(!keep_values(&shell, id, cx), "opens as last saved");
    assert!(cx.debug_bounds("saved-values-note").is_none());
    assert!(cx.debug_bounds("saved-names-only-note").is_some());

    // The settings store has the names and no value, and the choice.
    settings.flush().unwrap();
    assert!(
        !SettingsStore::at(settings_dir.path())
            .load_app()
            .saved_query_keeps_values
    );
    let read = SettingsStore::at(settings_dir.path())
        .load_database(&store_identity(&DatabaseRef::from_path(&path)))
        .unwrap();
    assert_eq!(read.saved_queries, saved_queries(&shell, id, cx));
    assert!(read.saved_queries[0].parameters.is_empty());
}

/// Clicks the Keep parameter values switch of the open Save name field.
fn click_keep_values(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    redraw(shell, cx);
    let at = bounds("saved-keep-values", cx).unwrap();
    let track = gpui::point(at.origin.x + px(14.), at.center().y);
    cx.simulate_click(track, Modifiers::none());
    cx.run_until_parked();
    redraw(shell, cx);
}

/// Opens the Save name field, sets the switch to `keep` by clicking it if it
/// is not, and saves under `name`. Returns how the switch opened.
fn save_with(
    shell: &Entity<Shell>,
    id: DatabaseId,
    name: &str,
    keep: bool,
    cx: &mut VisualTestContext,
) -> bool {
    redraw(shell, cx);
    click("saved-save", Modifiers::none(), cx);
    redraw(shell, cx);
    let opened = keep_values(shell, id, cx);
    if opened != keep {
        click_keep_values(shell, cx);
    }
    assert_eq!(keep_values(shell, id, cx), keep);
    type_name(shell, id, name, cx);
    click("saved-name-submit", Modifiers::none(), cx);
    opened
}

/// How the Save name field's switch opens; the field is cancelled again.
fn opens_with(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> bool {
    redraw(shell, cx);
    click("saved-save", Modifiers::none(), cx);
    redraw(shell, cx);
    let opened = keep_values(shell, id, cx);
    cancel(shell, id, cx);
    opened
}

/// The name field's Cancel button: closes the field, saves nothing.
fn cancel(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.cancel_saved_edit(id, cx));
    redraw(shell, cx);
}

#[gpui::test]
fn the_keep_values_switch_is_kept_only_by_a_completed_save(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            "MATCH (p:Person) WHERE p.name = $name RETURN p".into(),
            Params::from([("name".to_owned(), Value::String("p4".into()))]),
            cx,
        )
    });
    let stored = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        settings.flush().unwrap();
        SettingsStore::at(settings_dir.path())
            .load_app()
            .saved_query_keeps_values
    };

    // Turned off and cancelled: nothing is recorded, it opens on again.
    redraw(&shell, cx);
    click("saved-save", Modifiers::none(), cx);
    assert!(keep_values(&shell, id, cx), "on until first saved off");
    click_keep_values(&shell, cx);
    assert!(!keep_values(&shell, id, cx));
    cancel(&shell, id, cx);
    assert!(opens_with(&shell, id, cx), "a cancel keeps nothing");
    assert!(stored(cx));

    // A name refused leaves the choice as it was.
    redraw(&shell, cx);
    click("saved-save", Modifiers::none(), cx);
    click_keep_values(&shell, cx);
    type_name(&shell, id, "   ", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    let error = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().sidebar.name_error.clone()
    });
    assert!(error.is_some(), "an empty name is refused");
    cancel(&shell, id, cx);
    assert!(opens_with(&shell, id, cx), "a refused save keeps nothing");
    assert!(stored(cx));

    // Saved with it off: it opens off, and the store says so.
    assert!(save_with(&shell, id, "Off", false, cx), "opened on");
    assert!(!opens_with(&shell, id, cx));
    assert!(!stored(cx));

    // Turned on and saved: it opens on again.
    assert!(!save_with(&shell, id, "On", true, cx), "opened off");
    assert!(opens_with(&shell, id, cx));
    assert!(stored(cx));

    // Off once more, then a new shell on the same settings folder, as at the
    // next launch, opens it off.
    assert!(save_with(&shell, id, "Off again", false, cx));
    cx.executor().advance_clock(crate::shell::SAVE_DELAY);
    cx.run_until_parked();
    settings.flush().unwrap();
    let reopened = SettingsStore::at(settings_dir.path());
    let restarted = cx.update(|window, cx| {
        let store = reopened.clone();
        window.replace_root(cx, |window, cx| {
            Shell::new(
                ShellLayout::default(),
                Some(store),
                SurfacePolicy::Never,
                window,
                cx,
            )
        })
    });
    drop(shell);
    let again = open_query(&restarted, &path, cx);
    set_editor(&restarted, again, "RETURN $n", cx);
    assert!(!opens_with(&restarted, again, cx), "kept across a restart");
}

#[gpui::test]
fn without_a_settings_store_the_keep_values_switch_opens_on(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    set_editor(&shell, id, "RETURN $n", cx);
    assert!(save_with(&shell, id, "Off", false, cx));
    assert!(opens_with(&shell, id, cx), "nothing to keep the choice in");
}

#[gpui::test]
fn a_click_on_a_saved_row_loads_it_and_runs_nothing(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    // With no settings store, saved statements work for the run.
    shell.update(cx, |s, cx| {
        s.change_preferences(
            id,
            |prefs| {
                prefs.saved_queries.push(SavedQuery {
                    name: "Older".into(),
                    description: String::new(),
                    statement: "MATCH (p:Person) WHERE p.age = $age RETURN p".into(),
                    parameters: vec![SavedParameter {
                        name: "age".into(),
                        value: Value::Integer(7),
                    }],
                    keeps_values: true,
                    parameter_names: Vec::new(),
                })
            },
            cx,
        )
    });
    set_editor(&shell, id, "RETURN 1", cx);
    redraw(&shell, cx);
    click("saved-row-0", Modifiers::none(), cx);
    assert_eq!(
        editor_text(&shell, id, cx),
        "MATCH (p:Person) WHERE p.age = $age RETURN p"
    );
    let rows = param_rows(&shell, id, cx);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].kind, rows[0].text.as_str()),
        (ParamKind::Integer, "7")
    );
    assert!(is_idle(&shell, id, cx));
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().last_request.is_none()));
}

/// Issue #193: a saved statement that kept a date loads with a Date row,
/// not a string; a Date row that does not read is refused with a message
/// before anything runs; and Run sends a date, which comes back as one. In
/// both themes, with the Params panel drawn.
fn a_saved_date_loads_as_a_date_row_and_runs_as_a_date(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) {
    use relatitor_core::query::RunKind;
    use relatitor_core::result::Date;

    use crate::query_runner::RunState;
    use crate::shell::tabs::query::tests::{notice_text, run, runner_state, settle_runner, slot};

    let may_day = Value::Date(Date {
        year: 2024,
        month: 5,
        day: 1,
    });
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell_in(choice, None, cx);
    let id = open_query(&shell, &path, cx);
    let saved = SavedQuery {
        name: "When".into(),
        description: String::new(),
        statement: "RETURN $d AS d".into(),
        parameters: vec![SavedParameter {
            name: "d".into(),
            value: may_day.clone(),
        }],
        keeps_values: true,
        parameter_names: Vec::new(),
    };
    shell.update(cx, |s, cx| {
        s.change_preferences(id, move |prefs| prefs.saved_queries.push(saved), cx)
    });
    redraw(&shell, cx);
    click("saved-row-0", Modifiers::none(), cx);
    assert_eq!(editor_text(&shell, id, cx), "RETURN $d AS d");
    let rows = param_rows(&shell, id, cx);
    assert_eq!(
        rows,
        [ParamRow {
            name: "d".into(),
            kind: ParamKind::Date,
            text: "2024-05-01".into(),
        }]
    );
    // The value field shows an example of a date while it is empty.
    let placeholder = shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).unwrap();
        tab.params.rows()[0]
            .value
            .read(cx)
            .placeholder_text()
            .to_string()
    });
    assert_eq!(placeholder, "2024-05-01");

    // An entry that is not a date is refused with a message; nothing runs.
    shell.update(cx, |s, cx| {
        let tab = s.query.get_mut(id).unwrap();
        tab.params.set_open(true);
        tab.params.set_rows(
            &[ParamRow {
                name: "d".into(),
                kind: ParamKind::Date,
                text: "tomorrow".into(),
            }],
            cx,
        );
    });
    run(&shell, id, RunKind::Run, cx);
    assert_eq!(runner_state(&shell, id, cx), RunState::Idle);
    assert_eq!(
        notice_text(&shell, id, cx),
        "Parameter $d is not a date, such as 2024-05-01."
    );
    assert_eq!(slot(&shell, id, cx), ResultSlot::Empty);
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().last_request.is_none()));
    redraw(&shell, cx);
    assert!(bounds("query-notice", cx).is_some());
    assert!(bounds("query-params-panel", cx).is_some());

    // The saved value again: Run sends a date and gets a date back.
    click("saved-row-0", Modifiers::none(), cx);
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a result");
    };
    assert_eq!(result.request.params["d"], may_day);
    assert_eq!(
        result.output.rows().unwrap().rows,
        [[may_day.clone()]],
        "the engine got a date, not text"
    );
}

#[gpui::test]
fn a_saved_date_loads_as_a_date_row_and_runs_as_a_date_in_dark(cx: &mut TestAppContext) {
    a_saved_date_loads_as_a_date_row_and_runs_as_a_date(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_saved_date_loads_as_a_date_row_and_runs_as_a_date_in_light(cx: &mut TestAppContext) {
    a_saved_date_loads_as_a_date_row_and_runs_as_a_date(ThemeChoice::Light, cx);
}

/// Choosing a kind changes the value field's placeholder to an example of
/// it (issue #193).
#[gpui::test]
fn choosing_a_temporal_kind_shows_an_example(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    set_editor(&shell, id, "RETURN $when AS when", cx);
    let placeholder = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, cx| {
            s.query.get(id).unwrap().params.rows()[0]
                .value
                .read(cx)
                .placeholder_text()
                .to_string()
        })
    };
    assert_eq!(placeholder(&shell, cx), "value");
    for (kind, example) in [
        (ParamKind::Date, "2024-05-01"),
        (ParamKind::Datetime, "2024-05-01T09:30:00+02:00"),
        (ParamKind::Time, "09:30:00+02:00"),
        (ParamKind::Duration, "P1DT2H30M"),
        (ParamKind::Integer, "value"),
    ] {
        shell.update(cx, |s, cx| {
            s.query.get_mut(id).unwrap().params.set_kind(0, kind, cx)
        });
        assert_eq!(placeholder(&shell, cx), example, "{kind:?}");
    }
}

#[test]
fn saving_is_registered_as_an_app_only_sidebar_action_with_no_shortcut() {
    let entry = registry()
        .get("saved_query.save")
        .expect("saved_query.save is registered");
    assert_eq!(entry.scope, ActionScope::Sidebar);
    assert_eq!(entry.maps_to, MapsTo::AppOnly);
    assert!(entry.shortcuts.is_empty());
    assert!(!entry.title.to_lowercase().contains("query"));
    let map = include_str!("../../../../../../../docs/design/cli-map.md");
    assert!(map.contains("| `saved_query.save` |"));
}

/// A load that failed offers Retry in place of the rows; Retry reads the
/// catalog again and the labels and types come back with their counts
/// (issue #257).
fn retry_after_a_failed_load(choice: ThemeChoice, cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell_in(choice, None, cx);
    let id = open_query(&shell, &path, cx);

    // The load fails, with nothing kept from the cold read.
    shell.update(cx, |s, cx| {
        s.route
            .workspace_mut()
            .get_mut(id)
            .unwrap()
            .set_catalog(CatalogState::Failed {
                cold: None,
                error: SessionError::Cancelled,
            });
        cx.notify();
    });
    redraw(&shell, cx);
    assert!(bounds("sidebar-catalog-failed", cx).is_some());
    assert!(bounds("sidebar-catalog-retry", cx).is_some());
    assert!(bounds("sidebar-show-overview", cx).is_none());
    assert!(bounds("sidebar-label-0", cx).is_none(), "no rows to show");
    // Drawing again starts no load by itself: only Retry does.
    for _ in 0..3 {
        cx.executor().advance_clock(POLL_INTERVAL);
        redraw(&shell, cx);
    }
    assert!(shell.read_with(cx, |s, _| matches!(
        s.workspace().get(id).unwrap().catalog(),
        CatalogState::Failed { .. }
    )));

    click("sidebar-catalog-retry", Modifiers::none(), cx);
    assert!(
        shell.read_with(cx, |s, _| !matches!(
            s.workspace().get(id).unwrap().catalog(),
            CatalogState::Failed { .. }
        )),
        "Retry started a new load"
    );
    settle(&shell, cx, "the catalog loaded again", |s, _| {
        s.workspace().get(id).unwrap().catalog().is_loaded()
    });
    redraw(&shell, cx);
    assert!(bounds("sidebar-catalog-failed", cx).is_none());
    assert!(bounds("sidebar-catalog-retry", cx).is_none());
    assert!(bounds("sidebar-counting", cx).is_none());

    let (labels, types) = rows(&shell, id, cx);
    assert!(!labels.is_empty() && !types.is_empty());
    for ix in 0..labels.len() {
        assert!(bounds(&format!("sidebar-label-{ix}"), cx).is_some());
    }
    for ix in 0..types.len() {
        assert!(bounds(&format!("sidebar-type-{ix}"), cx).is_some());
    }
    let person = &labels[label_index(&shell, id, "Person", cx)];
    assert_eq!(person.count, Some(PEOPLE as u64));
    let knows = &types[type_index(&shell, id, "KNOWS", cx)];
    assert_eq!(knows.count, Some(PEOPLE as u64 - 1));
}

#[gpui::test]
fn a_failed_catalog_load_offers_retry_and_retry_loads_it(cx: &mut TestAppContext) {
    retry_after_a_failed_load(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_failed_catalog_load_offers_retry_and_retry_loads_it_in_light(cx: &mut TestAppContext) {
    retry_after_a_failed_load(ThemeChoice::Light, cx);
}

/// Saves `statement` under `name` with the sidebar's Save button.
fn save_named(
    shell: &Entity<Shell>,
    id: DatabaseId,
    name: &str,
    statement: &str,
    cx: &mut VisualTestContext,
) {
    set_editor(shell, id, statement, cx);
    redraw(shell, cx);
    click("saved-save", Modifiers::none(), cx);
    type_name(shell, id, name, cx);
    click("saved-name-submit", Modifiers::none(), cx);
    redraw(shell, cx);
}

/// Acceptance (issue #385): at the default sidebar width a saved row shows a
/// readable part of its statement beside its More button, and its actions
/// are in the menu, not drawn as buttons.
fn a_saved_row_shows_its_statement_at_the_default_width(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell_in(choice, Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    assert_eq!(ShellLayout::default().sidebar.width, 204.);
    save_named(&shell, id, "People", "MATCH (n:Person) RETURN n", cx);

    let statement = bounds("saved-statement-0", cx).expect("the statement line is drawn");
    let shown = mono_chars(statement.size.width);
    assert!(
        shown >= "MATCH (n:Person)".len(),
        "only {shown} characters of the statement fit ({:?})",
        statement.size.width
    );
    let more = bounds("saved-more-0", cx).expect("the More button is drawn");
    assert!(more.origin.x >= statement.origin.x + statement.size.width);
    for gone in [
        "saved-copy-to-library-0",
        "saved-move-to-library-0",
        "saved-rename-0",
        "saved-delete-0",
    ] {
        assert!(bounds(gone, cx).is_none(), "{gone} is not a row button now");
    }

    // More opens the menu with every action.
    click("saved-more-0", Modifiers::none(), cx);
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Saved(0)));
    for item in [
        "saved-copy-to-library-0",
        "saved-move-to-library-0",
        "saved-rename-0",
        "saved-delete-0",
    ] {
        assert!(bounds(item, cx).is_some(), "{item} is in the menu");
    }
    // Opening it ran and changed nothing.
    assert_eq!(saved_queries(&shell, id, cx).len(), 1);
    assert!(is_idle(&shell, id, cx));
}

#[gpui::test]
fn a_saved_row_shows_its_statement_at_the_default_width_in_dark(cx: &mut TestAppContext) {
    a_saved_row_shows_its_statement_at_the_default_width(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_saved_row_shows_its_statement_at_the_default_width_in_light(cx: &mut TestAppContext) {
    a_saved_row_shows_its_statement_at_the_default_width(ThemeChoice::Light, cx);
}

/// Every saved row action is reached by the keyboard: Tab from the row
/// reaches its More button, Enter opens the menu, Down moves, Enter picks,
/// Escape closes, and the focus goes back to the More button (issue #385).
#[gpui::test]
fn every_saved_row_action_is_reached_by_the_keyboard(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    save_named(&shell, id, "One", "MATCH (n) RETURN n", cx);
    save_named(&shell, id, "Two", "RETURN 2", cx);
    assert_eq!(saved_queries(&shell, id, cx).len(), 2);

    // Tab from the row reaches its More button; Enter opens the menu.
    click("saved-row-1", Modifiers::none(), cx);
    cx.simulate_keystrokes("tab");
    press("enter", cx);
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Saved(1)));

    // Escape closes it and the focus is back on More: Enter opens it again.
    cx.simulate_keystrokes("escape");
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), None);
    press("enter", cx);
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Saved(1)));

    // Down three times is Rename: the name field opens with the focus.
    cx.simulate_keystrokes("down down down enter");
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), None, "a pick closes the menu");
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().sidebar.editing),
        Some(SavedEdit::Rename(1))
    );
    let name_input = shell.read_with(cx, |s, _| {
        s.query.get(id).unwrap().sidebar.name_input.clone()
    });
    assert!(cx.update(|window, cx| name_input.focus_handle(cx).is_focused(window)));
    shell.update(cx, |s, cx| s.cancel_saved_edit(id, cx));

    // Down four times is Delete, which asks first.
    redraw(&shell, cx);
    click("saved-more-0", Modifiers::none(), cx);
    cx.simulate_keystrokes("down down down down enter");
    redraw(&shell, cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().sidebar.confirm_delete),
        Some(0)
    );
    assert_eq!(
        saved_queries(&shell, id, cx).len(),
        2,
        "nothing deleted yet"
    );

    // Down once is Copy to library, twice Move to library.
    shell.update(cx, |s, cx| s.cancel_delete_saved(id, cx));
    settle(&shell, cx, "the library loaded", |s, _| s.library().loaded);
    redraw(&shell, cx);
    click("saved-more-0", Modifiers::none(), cx);
    cx.simulate_keystrokes("down enter");
    assert_eq!(shell.read_with(cx, |s, _| s.library().queries.len()), 1);
    assert_eq!(saved_queries(&shell, id, cx).len(), 2, "a copy keeps it");
    redraw(&shell, cx);
    click("saved-more-1", Modifiers::none(), cx);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(shell.read_with(cx, |s, _| s.library().queries.len()), 2);
    assert_eq!(saved_queries(&shell, id, cx).len(), 1, "a move removes it");
}

/// One menu at a time: opening another row's closes the first; a click
/// outside closes it and runs nothing (issue #385).
#[gpui::test]
fn one_row_menu_is_open_at_a_time(cx: &mut TestAppContext) {
    let (_db_dir, path) = small_store();
    let settings_dir = TempFolder::new("settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    save_named(&shell, id, "One", "MATCH (n) RETURN n", cx);
    save_named(&shell, id, "Two", "RETURN 2", cx);
    click("saved-more-0", Modifiers::none(), cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Saved(0)));
    shell.update_in(cx, |s, window, cx| {
        s.open_row_menu(id, RowMenu::Saved(1), window, cx)
    });
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Saved(1)));
    assert!(bounds("saved-rename-1", cx).is_some());
    assert!(
        bounds("saved-rename-0", cx).is_none(),
        "the first menu closed"
    );

    // A click outside closes it; nothing changed.
    let before = saved_queries(&shell, id, cx);
    let editor = editor_text(&shell, id, cx);
    cx.simulate_click(gpui::point(px(900.), px(1900.)), Modifiers::none());
    cx.run_until_parked();
    redraw(&shell, cx);
    assert_eq!(open_menu(&shell, id, cx), None);
    assert_eq!(saved_queries(&shell, id, cx), before);
    assert_eq!(editor_text(&shell, id, cx), editor);
}

/// A saved time of day loads as a Time row with an example placeholder, text
/// that is not a time is refused with a message before anything runs, and
/// the saved value runs as a time (issue #351).
fn a_saved_time_loads_as_a_time_row_and_runs_as_a_time(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) {
    use relatitor_core::query::RunKind;
    use relatitor_core::result::{LocalTime, Time};

    use crate::query_runner::RunState;
    use crate::shell::tabs::query::tests::{notice_text, run, runner_state, settle_runner, slot};

    let half_past_nine = Value::Time(Time {
        time: LocalTime {
            hour: 9,
            minute: 30,
            second: 0,
            nanosecond: 0,
        },
        offset_seconds: 7200,
    });
    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell_in(choice, None, cx);
    let id = open_query(&shell, &path, cx);
    let saved = SavedQuery {
        name: "At".into(),
        description: String::new(),
        statement: "RETURN $t AS t".into(),
        parameters: vec![SavedParameter {
            name: "t".into(),
            value: half_past_nine.clone(),
        }],
        keeps_values: true,
        parameter_names: Vec::new(),
    };
    shell.update(cx, |s, cx| {
        s.change_preferences(id, move |prefs| prefs.saved_queries.push(saved), cx)
    });
    redraw(&shell, cx);
    click("saved-row-0", Modifiers::none(), cx);
    assert_eq!(editor_text(&shell, id, cx), "RETURN $t AS t");
    assert_eq!(
        param_rows(&shell, id, cx),
        [ParamRow {
            name: "t".into(),
            kind: ParamKind::Time,
            text: "09:30:00+02:00".into(),
        }]
    );
    let placeholder = shell.read_with(cx, |s, cx| {
        let tab = s.query.get(id).unwrap();
        tab.params.rows()[0]
            .value
            .read(cx)
            .placeholder_text()
            .to_string()
    });
    assert_eq!(placeholder, "09:30:00+02:00");

    // An entry that is not a time is refused with a message; nothing runs.
    shell.update(cx, |s, cx| {
        let tab = s.query.get_mut(id).unwrap();
        tab.params.set_open(true);
        tab.params.set_rows(
            &[ParamRow {
                name: "t".into(),
                kind: ParamKind::Time,
                text: "25:00".into(),
            }],
            cx,
        );
    });
    run(&shell, id, RunKind::Run, cx);
    assert_eq!(runner_state(&shell, id, cx), RunState::Idle);
    assert_eq!(
        notice_text(&shell, id, cx),
        "Parameter $t is not a time, such as 09:30:00+02:00."
    );
    assert_eq!(slot(&shell, id, cx), ResultSlot::Empty);
    assert!(shell.read_with(cx, |s, _| s.query.get(id).unwrap().last_request.is_none()));
    redraw(&shell, cx);
    assert!(bounds("query-notice", cx).is_some());
    assert!(bounds("query-params-panel", cx).is_some());

    // The saved value again: Run sends a zoned time and gets it back.
    click("saved-row-0", Modifiers::none(), cx);
    run(&shell, id, RunKind::Run, cx);
    assert!(matches!(
        settle_runner(&shell, id, cx),
        RunState::Finished { .. }
    ));
    let ResultSlot::Ready(result) = slot(&shell, id, cx) else {
        panic!("a result");
    };
    assert_eq!(result.request.params["t"], half_past_nine);
    assert_eq!(
        result.output.rows().unwrap().rows,
        [[half_past_nine.clone()]],
        "the engine got a time, not text"
    );
}

#[gpui::test]
fn a_saved_time_loads_as_a_time_row_and_runs_as_a_time_in_dark(cx: &mut TestAppContext) {
    a_saved_time_loads_as_a_time_row_and_runs_as_a_time(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_saved_time_loads_as_a_time_row_and_runs_as_a_time_in_light(cx: &mut TestAppContext) {
    a_saved_time_loads_as_a_time_row_and_runs_as_a_time(ThemeChoice::Light, cx);
}

/// The ten choices wrap at the narrowest width and stay on one line when
/// there is room. Every choice is reachable without scrolling (#452).
#[gpui::test]
fn the_kinds_stay_inside_the_params_panel_at_every_width(cx: &mut TestAppContext) {
    use relatitor_core::shell::{MIN_CENTRE_WIDTH, MIN_WINDOW};

    let (_db_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    set_editor(&shell, id, "RETURN $t AS t", cx);
    shell.update(cx, |s, _| {
        s.query.get_mut(id).unwrap().params.set_open(true)
    });
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        for (width, height) in [MIN_WINDOW, (1600., 800.)] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.run_until_parked();
            redraw(&shell, cx);
            let panel = bounds("query-params-panel", cx).expect("the Params panel");
            let narrow = width == MIN_WINDOW.0;
            if narrow {
                assert_eq!(panel.size.width, px(MIN_CENTRE_WIDTH));
            }
            let first = bounds("param-kind-0-0", cx).expect("String");
            let mut wraps = false;
            for (index, kind) in ParamKind::ALL.into_iter().enumerate() {
                let segment = bounds(&format!("param-kind-0-{index}"), cx)
                    .unwrap_or_else(|| panic!("missing {kind:?} segment"));
                assert!(
                    panel.contains(&segment.origin) && panel.contains(&segment.bottom_right()),
                    "{kind:?} at {segment:?} outside {panel:?}"
                );
                wraps |= segment.top() > first.top();
                cx.simulate_click(segment.center(), Modifiers::none());
                cx.run_until_parked();
                assert_eq!(
                    shell.read_with(cx, |s, _| s.query.get(id).unwrap().params.rows()[0].kind),
                    kind
                );
            }
            assert_eq!(wraps, narrow, "at window width {width}");
        }
    }
}
