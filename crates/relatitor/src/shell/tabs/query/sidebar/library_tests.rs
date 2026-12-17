//! The Library section, headless (issue #54). No graph surface is made, so
//! these run on every platform in CI. Settings are in a temporary folder,
//! never the real one. The check's tests use copies of the `basic` and
//! `typed` fixtures, and skip with a message when they are not built
//! (`RELATITOR_REQUIRE_FIXTURES=1` makes that a failure).

use std::path::{Path, PathBuf};

use gpui::{Entity, Focusable, Modifiers, TestAppContext, VisualTestContext};
use relatitor_core::query::library::{CheckOutcome, Transfer, export_json};
use relatitor_core::query::{QueryOutput, RunKind};
use relatitor_core::result::Value;
use relatitor_core::session::{Params, Rejection, SessionError};
use relatitor_core::settings::{SavedParameter, SavedQuery, SettingsStore, ThemeChoice};
use relatitor_core::shell::{DatabaseId, ResultSlot};

use super::SavedEdit;
use super::library::{CheckPhase, EXPORT_VALUES_NOTE, LibraryState};
use super::row_menu::RowMenu;
use super::tests::{
    TempFolder, bounds, click, editor_text, is_idle, mono_chars, open_menu, open_query, open_shell,
    open_shell_in, pick_from_menu, press, redraw, saved_queries, settle, small_store, type_name,
};
use crate::shell::Shell;
use crate::shell::registry::{MapsTo, registry};

const PEOPLE: &str = "MATCH (p:Person) RETURN p LIMIT 5";

/// A built fixture in `fixtures/out`, or `None`, with a message, when it is
/// not built. With `RELATITOR_REQUIRE_FIXTURES=1` a missing fixture fails.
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

/// Copies of the `basic` and `typed` fixtures' `.rl` files in `dir`.
fn basic_and_typed(dir: &TempFolder) -> Option<(PathBuf, PathBuf)> {
    let copy = |name: &str| -> Option<PathBuf> {
        let from = fixture(&format!("{name}.rl"))?;
        let to = dir.path().join(format!("{name}.rl"));
        std::fs::copy(&from, &to).expect("the fixture copies");
        Some(to)
    };
    Some((copy("basic")?, copy("typed")?))
}

fn library(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<SavedQuery> {
    shell.read_with(cx, |s, _| s.library().queries.clone())
}

fn library_loaded(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    settle(shell, cx, "the library loaded", |s, _| s.library().loaded);
}

fn library_ready(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    settle(shell, cx, "the Library edit completed", |s, _| {
        s.library().ready()
    });
}

fn notice(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<String> {
    shell.read_with(cx, |s, _| {
        s.library().notice.as_ref().map(|n| n.text.clone())
    })
}

/// Saves `statement` in database `id` under `name` through the sidebar's
/// Save button and name field, as a person does.
fn save_as(
    shell: &Entity<Shell>,
    id: DatabaseId,
    statement: &str,
    name: &str,
    cx: &mut VisualTestContext,
) {
    shell.update(cx, |s, cx| {
        s.open_in_query(id, statement.into(), Params::new(), cx)
    });
    redraw(shell, cx);
    click("saved-save", Modifiers::none(), cx);
    type_name(shell, id, name, cx);
    click("saved-name-submit", Modifiers::none(), cx);
    redraw(shell, cx);
}

fn check_phase(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Option<CheckPhase> {
    shell.read_with(cx, |s, _| {
        s.library().check.as_ref().map(|c| c.phase.clone())
    })
}

fn result(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> ResultSlot {
    shell.read_with(cx, |s, _| s.workspace().get(id).unwrap().result().clone())
}

fn checked(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    settle(shell, cx, "the check ended", |s, _| {
        !s.library().is_checking()
    });
}

#[gpui::test]
fn a_query_saved_in_one_database_shows_in_the_library_when_another_is_open(
    cx: &mut TestAppContext,
) {
    let (_a_dir, a) = small_store();
    let (_b_dir, b) = small_store();
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let a_id = open_query(&shell, &a, cx);
    library_loaded(&shell, cx);
    save_as(&shell, a_id, PEOPLE, "People", cx);
    assert_eq!(saved_queries(&shell, a_id, cx).len(), 1);

    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    assert_eq!(library(&shell, cx).len(), 1);
    assert_eq!(library(&shell, cx)[0].name, "People");
    assert_eq!(saved_queries(&shell, a_id, cx).len(), 1, "a copy keeps it");

    // Another database: its own list is empty, the library has the query.
    let b_id = open_query(&shell, &b, cx);
    assert_ne!(a_id, b_id);
    redraw(&shell, cx);
    assert!(saved_queries(&shell, b_id, cx).is_empty());
    assert!(cx.debug_bounds("library-section").is_some());
    assert!(cx.debug_bounds("library-row-0").is_some());
    assert_eq!(library(&shell, cx)[0].statement, PEOPLE);

    // A click loads it and runs nothing.
    click("library-row-0", Modifiers::none(), cx);
    assert_eq!(editor_text(&shell, b_id, cx), PEOPLE);
    assert!(is_idle(&shell, b_id, cx));
    assert_eq!(result(&shell, b_id, cx), ResultSlot::Empty);

    // Copy to this database puts it in B's own list.
    pick_from_menu(&shell, "library-more-0", "library-copy-to-database-0", cx);
    assert_eq!(saved_queries(&shell, b_id, cx).len(), 1);
    assert_eq!(saved_queries(&shell, b_id, cx)[0].name, "People");
}

/// Acceptance: running a library query on a database that lacks its label
/// shows the engine's notification before anything runs, and runs it only
/// with Run anyway.
fn a_missing_label_warns_before_it_runs(choice: ThemeChoice, cx: &mut TestAppContext) {
    let dir = TempFolder::new("library-fixtures");
    let Some((basic, typed)) = basic_and_typed(&dir) else {
        return;
    };
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell_in(choice, Some(&settings), cx);
    let basic_id = open_query(&shell, &basic, cx);
    library_loaded(&shell, cx);
    save_as(&shell, basic_id, PEOPLE, "people", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    assert_eq!(library(&shell, cx).len(), 1);

    // Where it was saved, the check is clean and it runs at once.
    redraw(&shell, cx);
    click("library-run-0", Modifiers::none(), cx);
    checked(&shell, cx);
    settle(&shell, cx, "it ran on basic", |s, cx| {
        !s.query.get(basic_id).unwrap().is_busy(cx)
            && matches!(
                s.workspace().get(basic_id).unwrap().result(),
                ResultSlot::Ready(_)
            )
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.library().last_check.clone()),
        Some(CheckOutcome::Clean)
    );
    let ResultSlot::Ready(ran) = result(&shell, basic_id, cx) else {
        panic!("a result");
    };
    assert_eq!(ran.request.kind, RunKind::Run);
    assert_eq!(ran.request.statement, PEOPLE);

    // On typed, which has no Person, the engine warns and nothing runs.
    let typed_id = open_query(&shell, &typed, cx);
    redraw(&shell, cx);
    click("library-run-0", Modifiers::none(), cx);
    assert_eq!(editor_text(&shell, typed_id, cx), PEOPLE, "loaded");
    checked(&shell, cx);
    let Some(CheckPhase::Warnings(warnings)) = check_phase(&shell, cx) else {
        panic!("a warning, not {:?}", check_phase(&shell, cx));
    };
    assert!(
        warnings[0].code.ends_with("UnknownLabelWarning"),
        "{warnings:?}"
    );
    redraw(&shell, cx);
    assert!(cx.debug_bounds("library-check").is_some());
    assert!(cx.debug_bounds("library-check-warnings").is_some());
    assert!(cx.debug_bounds("library-check-warning-0").is_some());
    assert!(cx.debug_bounds("library-run-anyway").is_some());
    assert!(is_idle(&shell, typed_id, cx));
    assert_eq!(
        result(&shell, typed_id, cx),
        ResultSlot::Empty,
        "it has not run"
    );
    assert!(shell.read_with(cx, |s, _| {
        s.query.get(typed_id).unwrap().last_request.is_none()
    }));

    // Run anyway runs it, through the tab's own Run.
    click("library-run-anyway", Modifiers::none(), cx);
    settle(&shell, cx, "it ran on typed", |s, cx| {
        !s.query.get(typed_id).unwrap().is_busy(cx)
            && !matches!(
                s.workspace().get(typed_id).unwrap().result(),
                ResultSlot::Empty
            )
    });
    let ResultSlot::Ready(ran) = result(&shell, typed_id, cx) else {
        panic!("a result");
    };
    assert_eq!(ran.request.kind, RunKind::Run);
    let QueryOutput::Rows(rows) = &ran.output else {
        panic!("rows");
    };
    assert!(rows.rows.is_empty(), "no Person in typed");
    redraw(&shell, cx);
    assert!(cx.debug_bounds("library-check").is_none(), "the card goes");
}

#[gpui::test]
fn a_missing_label_warns_before_it_runs_in_dark(cx: &mut TestAppContext) {
    a_missing_label_warns_before_it_runs(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_missing_label_warns_before_it_runs_in_light(cx: &mut TestAppContext) {
    a_missing_label_warns_before_it_runs(ThemeChoice::Light, cx);
}

#[gpui::test]
fn cancel_on_the_warning_card_runs_nothing(cx: &mut TestAppContext) {
    let dir = TempFolder::new("library-fixtures");
    let Some((basic, typed)) = basic_and_typed(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(None, cx);
    let basic_id = open_query(&shell, &basic, cx);
    library_loaded(&shell, cx);
    save_as(&shell, basic_id, PEOPLE, "people", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-move-to-library-0", cx);
    let typed_id = open_query(&shell, &typed, cx);
    redraw(&shell, cx);
    click("library-run-0", Modifiers::none(), cx);
    checked(&shell, cx);
    assert!(matches!(
        check_phase(&shell, cx),
        Some(CheckPhase::Warnings(_))
    ));
    redraw(&shell, cx);
    click("library-check-cancel", Modifiers::none(), cx);
    assert!(check_phase(&shell, cx).is_none());
    assert!(is_idle(&shell, typed_id, cx));
    assert_eq!(result(&shell, typed_id, cx), ResultSlot::Empty);
}

#[gpui::test]
fn safe_mode_refusing_the_check_says_it_cannot_check(cx: &mut TestAppContext) {
    let dir = TempFolder::new("library-fixtures");
    let Some((basic, typed)) = basic_and_typed(&dir) else {
        return;
    };
    let (shell, cx) = open_shell(None, cx);
    let basic_id = open_query(&shell, &basic, cx);
    library_loaded(&shell, cx);
    let unbounded = "MATCH (p:Person) RETURN p";
    save_as(&shell, basic_id, unbounded, "everyone", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);

    let typed_id = open_query(&shell, &typed, cx);
    assert!(shell.read_with(cx, |s, _| {
        s.workspace()
            .get(typed_id)
            .and_then(|db| db.session())
            .is_some_and(|session| session.safe_mode())
    }));
    redraw(&shell, cx);
    click("library-run-0", Modifiers::none(), cx);
    checked(&shell, cx);
    assert_eq!(check_phase(&shell, cx), Some(CheckPhase::CannotCheck));
    assert_eq!(
        shell.read_with(cx, |s, _| s.library().last_check.clone()),
        Some(CheckOutcome::CannotCheckSafeMode)
    );
    redraw(&shell, cx);
    assert!(cx.debug_bounds("library-check-cannot").is_some());
    assert_eq!(
        result(&shell, typed_id, cx),
        ResultSlot::Empty,
        "nothing ran"
    );

    // Run anyway sends it as it is; safe mode refuses the run itself.
    click("library-run-anyway", Modifiers::none(), cx);
    settle(&shell, cx, "the run ended", |s, cx| {
        !s.query.get(typed_id).unwrap().is_busy(cx)
            && s.workspace()
                .get(typed_id)
                .unwrap()
                .query_failure()
                .is_some()
    });
    let failure = shell.read_with(cx, |s, _| {
        s.workspace()
            .get(typed_id)
            .unwrap()
            .query_failure()
            .unwrap()
            .clone()
    });
    assert_eq!(failure.request.kind, RunKind::Run);
    assert!(matches!(
        failure.error,
        SessionError::Rejected {
            reason: Rejection::SafeMode,
            ..
        }
    ));
}

#[gpui::test]
fn copy_and_move_refuse_a_name_the_other_list_has(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, PEOPLE, "People", cx);
    save_as(&shell, id, "RETURN 1 AS one", "One", cx);

    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    assert_eq!(library(&shell, cx).len(), 1);
    library_ready(&shell, cx);
    // Again: the library has the name, so nothing changes, and it says why.
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    assert_eq!(library(&shell, cx).len(), 1);
    assert_eq!(
        notice(&shell, cx).as_deref(),
        Some("The library already has a query with this name. Rename one of them first.")
    );
    pick_from_menu(&shell, "saved-more-0", "saved-move-to-library-0", cx);
    assert_eq!(
        saved_queries(&shell, id, cx).len(),
        2,
        "a refused move keeps it"
    );

    // Moving One takes it out of the database's list.
    pick_from_menu(&shell, "saved-more-1", "saved-move-to-library-1", cx);
    library_ready(&shell, cx);
    assert_eq!(saved_queries(&shell, id, cx).len(), 1);
    assert_eq!(library(&shell, cx).len(), 2);
    assert_eq!(library(&shell, cx)[1].name, "One");
    assert_eq!(
        notice(&shell, cx).as_deref(),
        Some("Moved One to the library.")
    );

    // Copying People back is refused: the database has it.
    redraw(&shell, cx);
    pick_from_menu(&shell, "library-more-0", "library-copy-to-database-0", cx);
    assert_eq!(saved_queries(&shell, id, cx).len(), 1);
    assert!(
        notice(&shell, cx)
            .unwrap()
            .starts_with("This database already has")
    );

    // Delete asks first.
    pick_from_menu(&shell, "library-more-1", "library-delete-1", cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("library-confirm-delete").is_some());
    assert_eq!(library(&shell, cx).len(), 2);
    click("library-delete-confirm", Modifiers::none(), cx);
    assert_eq!(library(&shell, cx).len(), 1);

    library_ready(&shell, cx);
    // Rename with a description, through the name field.
    redraw(&shell, cx);
    pick_from_menu(&shell, "library-more-0", "library-rename-0", cx);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("saved-description-field").is_some());
    type_name(&shell, id, "Five people", cx);
    shell.update(cx, |s, cx| {
        let input = s.query.get(id).unwrap().sidebar.description_input.clone();
        input.update(cx, |i, cx| i.set_text("A sample of five", cx));
    });
    click("saved-name-submit", Modifiers::none(), cx);
    assert_eq!(library(&shell, cx)[0].name, "Five people");
    assert_eq!(library(&shell, cx)[0].description, "A sample of five");
}

#[gpui::test]
fn the_library_survives_a_restart(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    let statement = "MATCH (p:Person) WHERE p.age > $min RETURN p LIMIT 5";
    shell.update(cx, |s, cx| {
        s.open_in_query(
            id,
            statement.into(),
            Params::from([("min".to_owned(), Value::Integer(20))]),
            cx,
        )
    });
    redraw(&shell, cx);
    click("saved-save", Modifiers::none(), cx);
    type_name(&shell, id, "Adults", cx);
    click("saved-name-submit", Modifiers::none(), cx);
    redraw(&shell, cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    redraw(&shell, cx);
    assert!(
        cx.debug_bounds("library-export-values-note").is_some(),
        "{EXPORT_VALUES_NOTE}"
    );
    let kept = library(&shell, cx);
    assert_eq!(
        kept[0].parameters,
        [SavedParameter {
            name: "min".into(),
            value: Value::Integer(20),
        }]
    );
    settings.flush().unwrap();

    // A new store on the same folder, as the next run opens it.
    let again = SettingsStore::at(settings_dir.path());
    assert_eq!(again.load_library().unwrap(), kept);
}

#[gpui::test]
fn the_library_loads_from_the_settings_store(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let kept = vec![SavedQuery {
        name: "Kept".into(),
        description: "From an earlier run".into(),
        statement: PEOPLE.into(),
        parameters: Vec::new(),
        keeps_values: true,
        parameter_names: Vec::new(),
    }];
    settings.save_library(&kept);
    settings.flush().unwrap();
    let (shell, cx) = open_shell(Some(&SettingsStore::at(settings_dir.path())), cx);
    open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    assert_eq!(library(&shell, cx), kept);
    redraw(&shell, cx);
    assert!(cx.debug_bounds("library-row-0").is_some());
}

#[gpui::test]
fn import_adds_renames_and_reports_and_runs_nothing(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, PEOPLE, "People", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);

    let file = export_json(&[
        SavedQuery {
            name: "people".into(),
            description: String::new(),
            statement: "MATCH (p:Person) RETURN p.name LIMIT 3".into(),
            parameters: Vec::new(),
            keeps_values: true,
            parameter_names: Vec::new(),
        },
        SavedQuery {
            name: "Names".into(),
            description: "Only names".into(),
            statement: "RETURN $token AS t".into(),
            parameters: Vec::new(),
            keeps_values: false,
            parameter_names: vec!["token".into()],
        },
    ]);
    shell.update(cx, |s, cx| s.import_library_bytes(file.as_bytes(), cx));
    let names: Vec<String> = library(&shell, cx).into_iter().map(|q| q.name).collect();
    assert_eq!(names, ["People", "people (2)", "Names"]);
    let words = notice(&shell, cx).unwrap();
    assert!(words.starts_with("2 queries were added to the library; nothing was run."));
    assert!(words.contains("people is kept as people (2)"));
    assert!(is_idle(&shell, id, cx));
    assert_eq!(result(&shell, id, cx), ResultSlot::Empty);

    // A file of another kind adds nothing and says why.
    shell.update(cx, |s, cx| {
        s.import_library_bytes(b"{\"format\": \"other\"}", cx)
    });
    assert_eq!(library(&shell, cx).len(), 3);
    assert!(
        notice(&shell, cx)
            .unwrap()
            .contains("not a Relatitor query library")
    );
    redraw(&shell, cx);
    assert!(cx.debug_bounds("library-notice").is_some());
}

#[gpui::test]
fn without_a_settings_store_the_library_starts_empty(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let (shell, cx) = open_shell(None, cx);
    open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    assert!(library(&shell, cx).is_empty());
    assert!(shell.read_with(cx, |s, _| s.library().ready()));
    let _: &LibraryState = &LibraryState::default();
}

#[test]
fn the_library_actions_are_registered_with_no_shortcut() {
    let registry = registry();
    for id in [
        "library.import",
        "library.export",
        "library.export_cypher",
        "library.copy_to_database",
        "saved_query.copy_to_library",
        "saved_query.move_to_library",
    ] {
        let entry = registry.get(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(entry.maps_to, MapsTo::AppOnly, "{id}");
        assert!(entry.shortcuts.is_empty(), "{id}");
    }
    let run = registry.get("library.run").unwrap();
    assert_eq!(run.maps_to, MapsTo::Relate("EXPLAIN, then relate query"));
    assert!(run.shortcuts.is_empty());
}

/// Acceptance (issue #385): at the default sidebar width a library row shows
/// a readable part of its statement beside Run and More; the other actions
/// are in the More menu, reached by the keyboard, and each calls what its
/// button did.
fn a_library_row_shows_its_statement_at_the_default_width(
    choice: ThemeChoice,
    cx: &mut TestAppContext,
) {
    let (_dir, path) = small_store();
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell_in(choice, Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, "MATCH (n:Person) RETURN n", "People", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    assert_eq!(library(&shell, cx).len(), 1);

    let statement = bounds("library-statement-0", cx).expect("the statement line is drawn");
    let shown = mono_chars(statement.size.width);
    assert!(
        shown >= "MATCH (n:Person)".len(),
        "only {shown} characters of the statement fit ({:?})",
        statement.size.width
    );
    let run = bounds("library-run-0", cx).expect("Run is drawn");
    let more = bounds("library-more-0", cx).expect("More is drawn");
    assert!(run.origin.x >= statement.origin.x + statement.size.width);
    assert!(more.origin.x > run.origin.x);
    for gone in [
        "library-copy-to-database-0",
        "library-rename-0",
        "library-delete-0",
    ] {
        assert!(bounds(gone, cx).is_none(), "{gone} is not a row button now");
    }

    // The keyboard: More takes the focus with a click, Escape closes the
    // menu, the focus is back on More and Enter opens it again.
    library_ready(&shell, cx);
    click("library-more-0", Modifiers::none(), cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Library(0)));
    redraw(&shell, cx);
    for item in [
        "library-copy-to-database-0",
        "library-rename-0",
        "library-delete-0",
    ] {
        assert!(bounds(item, cx).is_some(), "{item} is in the menu");
    }
    cx.simulate_keystrokes("escape");
    assert_eq!(open_menu(&shell, id, cx), None);
    press("enter", cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Library(0)));

    // Down once is Copy to this database: the database has People, so it is
    // refused with the reason, as the button did.
    cx.simulate_keystrokes("down enter");
    assert_eq!(open_menu(&shell, id, cx), None);
    assert!(
        notice(&shell, cx)
            .unwrap()
            .starts_with("This database already has")
    );

    // Down twice is Rename: the name field opens in the Library section.
    redraw(&shell, cx);
    click("library-more-0", Modifiers::none(), cx);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(
        shell.read_with(cx, |s, _| s.query.get(id).unwrap().sidebar.editing),
        Some(SavedEdit::RenameLibrary(0))
    );
    shell.update(cx, |s, cx| s.cancel_saved_edit(id, cx));

    // Down three times is Delete, which asks first.
    redraw(&shell, cx);
    click("library-more-0", Modifiers::none(), cx);
    cx.simulate_keystrokes("down down down enter");
    assert_eq!(
        shell.read_with(cx, |s, _| s.library().confirm_delete),
        Some(0)
    );
    assert_eq!(library(&shell, cx).len(), 1, "nothing deleted yet");
    // Nothing ran from the menu.
    assert!(is_idle(&shell, id, cx));
    assert_eq!(result(&shell, id, cx), ResultSlot::Empty);
}

#[gpui::test]
fn a_library_row_shows_its_statement_at_the_default_width_in_dark(cx: &mut TestAppContext) {
    a_library_row_shows_its_statement_at_the_default_width(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_library_row_shows_its_statement_at_the_default_width_in_light(cx: &mut TestAppContext) {
    a_library_row_shows_its_statement_at_the_default_width(ThemeChoice::Light, cx);
}

/// Shift-F10 belongs to the focused row, even when another row is first
/// in the list. The open menu and the editor keep their own keys (#406).
fn check_shift_f10(choice: ThemeChoice, cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let settings_dir = TempFolder::new("row-menu");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell_in(choice, Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, PEOPLE, "People", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    save_as(&shell, id, "RETURN 2", "Two", cx);

    for (selector, row, item) in [
        ("saved-row-1", RowMenu::Saved(1), "saved-copy-to-library-1"),
        (
            "library-row-0",
            RowMenu::Library(0),
            "library-copy-to-database-0",
        ),
    ] {
        click(selector, Modifiers::none(), cx);
        let before = cx.update(|window, cx| window.focused(cx).unwrap());
        press("shift-f10", cx);
        assert_eq!(open_menu(&shell, id, cx), Some(row));
        assert!(bounds(item, cx).is_some());
        let focus = shell.read_with(cx, |s, cx| {
            let open = s.query.get(id).unwrap().sidebar.row_menu.as_ref().unwrap();
            open.menu.focus_handle(cx)
        });
        assert!(cx.update(|window, _| focus.is_focused(window)));
        press("shift-f10", cx);
        assert!(cx.update(|window, _| focus.is_focused(window)));
        press("escape", cx);
        assert_eq!(open_menu(&shell, id, cx), None);
        assert!(cx.update(|window, _| before.is_focused(window)));
    }

    let editor = shell.read_with(cx, |s, _| s.query.get(id).unwrap().editor.clone());
    cx.update(|window, cx| window.focus(&editor.focus_handle(cx), cx));
    press("shift-f10", cx);
    assert_eq!(open_menu(&shell, id, cx), None);
    assert!(cx.update(|window, cx| editor.focus_handle(cx).is_focused(window)));
    assert_eq!(result(&shell, id, cx), ResultSlot::Empty);
}

#[gpui::test]
fn shift_f10_opens_the_focused_rows_menu_in_dark(cx: &mut TestAppContext) {
    check_shift_f10(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn shift_f10_opens_the_focused_rows_menu_in_light(cx: &mut TestAppContext) {
    check_shift_f10(ThemeChoice::Light, cx);
}

/// A change to the library closes a library row's menu, and a pick on a row
/// whose name changed does nothing (issue #385).
#[gpui::test]
fn a_library_change_closes_a_row_menu(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let settings_dir = TempFolder::new("library-settings");
    let settings = SettingsStore::at(settings_dir.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, PEOPLE, "People", cx);
    pick_from_menu(&shell, "saved-more-0", "saved-copy-to-library-0", cx);
    library_ready(&shell, cx);
    click("library-more-0", Modifiers::none(), cx);
    assert_eq!(open_menu(&shell, id, cx), Some(RowMenu::Library(0)));
    let file = export_json(&[SavedQuery {
        name: "Imported".into(),
        description: String::new(),
        statement: "RETURN 1".into(),
        parameters: Vec::new(),
        keeps_values: false,
        parameter_names: Vec::new(),
    }]);
    shell.update(cx, |s, cx| s.import_library_bytes(file.as_bytes(), cx));
    assert_eq!(library(&shell, cx).len(), 2);
    assert_eq!(open_menu(&shell, id, cx), None);
}

fn concurrent_move(choice: ThemeChoice, cx: &mut TestAppContext) {
    use relatitor_core::query::library::{MAX_LIBRARY_QUERIES, TransferError};

    let (_dir, path) = small_store();
    let folder = TempFolder::new("race");
    let settings = SettingsStore::at(folder.path());
    let (shell, cx) = open_shell_in(choice, Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, PEOPLE, "People", cx);
    let before = saved_queries(&shell, id, cx);
    let key = shell.read_with(cx, |s, _| {
        crate::shell::preferences::identity(s.workspace().get(id).unwrap())
    });
    settings.flush().unwrap();

    // Another window fills the Library after this window loaded it.
    let other = SettingsStore::at(folder.path());
    let full: Vec<_> = (0..MAX_LIBRARY_QUERIES)
        .map(|i| SavedQuery {
            name: format!("Other {i}"),
            ..before[0].clone()
        })
        .collect();
    other.save_library(&full).wait().unwrap();
    pick_from_menu(&shell, "saved-more-0", "saved-move-to-library-0", cx);
    library_ready(&shell, cx);
    redraw(&shell, cx);
    assert_eq!(
        notice(&shell, cx),
        Some(TransferError::LibraryFull.to_string())
    );
    assert!(cx.debug_bounds("library-notice").is_some());
    assert_eq!(library(&shell, cx), full);
    assert_eq!(saved_queries(&shell, id, cx), before);
    assert_eq!(open_menu(&shell, id, cx), None);
    assert!(settings.notice().is_none());
    settings.flush().unwrap();
    assert_eq!(other.load_database(&key).unwrap().saved_queries, before);

    // Unrelated saves still work after the refusal.
    save_as(&shell, id, "RETURN 2", "Two", cx);
    settings.flush().unwrap();
    assert_eq!(
        SettingsStore::at(folder.path())
            .load_database(&key)
            .unwrap()
            .saved_queries
            .len(),
        2
    );
}

#[gpui::test]
fn rejected_move_restores_source_dark(cx: &mut TestAppContext) {
    concurrent_move(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn rejected_move_restores_source_light(cx: &mut TestAppContext) {
    concurrent_move(ThemeChoice::Light, cx);
}

#[gpui::test]
fn a_reopened_source_sees_the_committed_move(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let folder = TempFolder::new("move-reopen");
    let settings = SettingsStore::at(folder.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let old = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, old, PEOPLE, "People", cx);
    save_as(&shell, old, "RETURN 2", "Two", cx);
    settings.flush().unwrap();

    // Close in the same UI update so the receipt cannot have arrived.
    shell.update(cx, |s, cx| {
        s.copy_saved_to_library(old, "People", Transfer::Move, cx);
        assert!(s.library().moving_from(s.workspace().get(old).unwrap()));
        let db = s.workspace().get(old).unwrap();
        assert_eq!(
            super::saved_list(db).unwrap().len(),
            2,
            "source stays until delivery"
        );
        s.close_database(old, cx);
    });
    settle(&shell, cx, "close the source", |s, _| {
        s.workspace().get(old).is_none()
    });
    let new = open_query(&shell, &path, cx);
    assert_ne!(old, new);
    library_ready(&shell, cx);
    let saved = saved_queries(&shell, new, cx);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "Two");
    assert_eq!(library(&shell, cx)[0].name, "People");
}

#[gpui::test]
fn a_move_receipt_preserves_a_new_query_draft(cx: &mut TestAppContext) {
    let (_dir, path) = small_store();
    let folder = TempFolder::new("move-draft");
    let settings = SettingsStore::at(folder.path());
    let (shell, cx) = open_shell(Some(&settings), cx);
    let id = open_query(&shell, &path, cx);
    library_loaded(&shell, cx);
    save_as(&shell, id, PEOPLE, "People", cx);

    // Open and edit the draft in the same update as the move so the
    // writer cannot have delivered its receipt to the sidebar yet.
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.copy_saved_to_library(id, "People", Transfer::Move, cx);
            s.start_saving(id, window, cx);
            let name = s.query.get(id).unwrap().sidebar.name_input.clone();
            name.update(cx, |input, cx| input.set_text("My new draft", cx));
        });
    });
    library_ready(&shell, cx);
    assert!(saved_queries(&shell, id, cx).is_empty());
    shell.read_with(cx, |s, cx| {
        let sidebar = &s.query.get(id).unwrap().sidebar;
        assert_eq!(sidebar.editing, Some(SavedEdit::New));
        assert_eq!(sidebar.name_input.read(cx).text(), "My new draft");
    });
}
