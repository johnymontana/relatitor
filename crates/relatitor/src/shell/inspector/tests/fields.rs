//! Stage through the real inspector of a disposable store, in both themes.
use super::*;
use crate::ui::date_picker::DatePicker;
use relatitor_core::edit::{Change, Target};
use relatitor_core::result::Date;

fn replace_input(text: &str, cx: &mut VisualTestContext) {
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    cx.simulate_input(text);
    cx.run_until_parked();
}

fn enter(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    settle(shell, cx, "edit session opens", |s, _| {
        s.edits.stage(id).is_some()
    });
}

fn edit_typed(theme: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("typed") else {
        return;
    };
    let (shell, cx) = open_shell_in(theme, cx);
    let id = open(&shell, &path, cx);
    let event = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels.iter().any(|l| l == "Event"))
        .unwrap();
    let selection = Some(Selected::Node(event.id.to_string().into()));
    select(&shell, id, selection.clone(), cx);
    read(&shell, id, cx);
    assert!(!drawn("inspector-fields".into(), cx));
    enter(&shell, id, cx);
    select(&shell, id, selection, cx);
    read(&shell, id, cx);
    assert!(drawn("inspector-fields".into(), cx));

    click("inspector-edit-title".into(), cx);
    replace_input("Cancel this title", cx);
    click("inspector-cancel".into(), cx);
    assert!(!drawn("inspector-stage".into(), cx));
    shell.read_with(cx, |s, _| {
        assert_eq!(
            s.workspace().get(id).unwrap().selection(),
            Some(&Selected::Node(event.id.to_string().into()))
        );
        assert_eq!(s.edits.stage(id).unwrap().len(), 0);
    });

    click("inspector-edit-title".into(), cx);
    replace_input("Meetup", cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(drawn("inspector-revert-property-title".into(), cx));

    click("inspector-edit-year".into(), cx);
    replace_input("bad", cx);
    assert!(drawn("inspector-field-message".into(), cx));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
        1
    );
    replace_input("2027", cx);
    click("inspector-stage".into(), cx);

    click("inspector-edit-on".into(), cx);
    let Value::Date(date) = event.properties["on"] else {
        panic!("event day")
    };
    let day = Date { day: 28, ..date };
    click("inspector-calendar".into(), cx);
    assert!(!drawn("inspector-field-date-mode".into(), cx));
    click(DatePicker::day_selector("inspector-field-date", day), cx);
    click("inspector-stage".into(), cx);
    let changes = shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().compile());
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0].params["value"], Value::String("Meetup".into()));
    assert_eq!(changes[1].params["value"], Value::Integer(2027));
    assert_eq!(changes[2].params["value"], Value::Date(day));
    assert_eq!(
        nodes(&shell, id, cx)
            .into_iter()
            .find(|n| n.id == event.id)
            .unwrap()
            .properties,
        event.properties,
        "staging leaves the database untouched"
    );
    click("inspector-revert-property-year".into(), cx);
    assert!(!drawn("inspector-revert-property-year".into(), cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
        2
    );

    // An explicit change of type warns and still stages.
    click("inspector-edit-year".into(), cx);
    click("inspector-field-kind-0".into(), cx);
    assert!(drawn("inspector-field-message".into(), cx));
    click("inspector-stage".into(), cx);
    assert!(matches!(
        shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().compile())[2].params["value"],
        Value::String(_)
    ));
    click("inspector-remove-property-on".into(), cx);
    click("inspector-revert-property-on".into(), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
        2,
        "revert clears both the earlier date edit and its removal"
    );

    // The palette dispatches its actions from the shell root.
    cx.update(|window, cx| {
        let handle = shell.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
    });
    cx.dispatch_action(super::super::fields::AddLabel);
    cx.run_until_parked();
    assert!(drawn("inspector-stage".into(), cx));
    cx.simulate_input("Meetup");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(drawn("inspector-revert-label-Meetup".into(), cx));
    click("inspector-remove-label-Meetup".into(), cx);
    assert!(!drawn("inspector-revert-label-Meetup".into(), cx));
    click("inspector-remove-label-Event".into(), cx);
    click("inspector-revert-label-Event".into(), cx);

    let rows = query(&shell, id, "MATCH ()-[r]->() RETURN r LIMIT 1", cx);
    let Value::Relationship(rel) = &rows[0][0] else {
        panic!("relationship")
    };
    select(
        &shell,
        id,
        Some(Selected::Relationship(rel.id.to_string().into())),
        cx,
    );
    read(&shell, id, cx);
    assert!(!drawn("inspector-add-label".into(), cx));
    click("inspector-add-property".into(), cx);
    cx.simulate_input("present");
    click("inspector-field-kind-3".into(), cx);
    click("inspector-boolean-1".into(), cx);
    click("inspector-stage".into(), cx);
    assert!(shell.read_with(cx, |s, _| matches!(
        s.edits.stage(id).unwrap().changes().last(),
        Some(Change::SetProperty {
            target: Target::Relationship(_),
            value: Value::Boolean(true),
            ..
        })
    )));
    click("inspector-revert-property-present".into(), cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
        2
    );
}

#[gpui::test]
fn stage_and_revert_in_dark(cx: &mut TestAppContext) {
    edit_typed(ThemeChoice::Dark, cx);
}
#[gpui::test]
fn stage_and_revert_in_light(cx: &mut TestAppContext) {
    edit_typed(ThemeChoice::Light, cx);
}

#[gpui::test]
fn native_and_list_vectors_stay_read_only(cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    enter(&shell, id, cx);
    let node = nodes(&shell, id, cx)
        .into_iter()
        .find(|node| !identical_notes(&node.properties).is_empty())
        .unwrap();
    select(
        &shell,
        id,
        Some(Selected::Node(node.id.to_string().into())),
        cx,
    );
    read(&shell, id, cx);
    assert!(drawn("inspector-edit-name".into(), cx));
    assert!(drawn("inspector-identical".into(), cx));
    for key in ["embedding", "embeddingList"] {
        assert!(drawn(format!("inspector-property-{key}"), cx));
        assert!(!drawn(format!("inspector-edit-{key}"), cx));
        assert!(!drawn(format!("inspector-remove-property-{key}"), cx));
    }
    click("inspector-add-property".into(), cx);
    cx.simulate_input("embedding");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(drawn("inspector-field-message".into(), cx));
    assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
}

#[gpui::test]
fn property_target_invalid_element_ids_do_not_start_an_inspector_read(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = fixture_copy("basic") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell_in(theme, &mut app);
        let id = open(&shell, &path, cx);
        for (selected, selector) in [
            (
                Selected::Node("not-a-node-id".into()),
                "inspector-node-waiting",
            ),
            (
                Selected::Relationship("not-a-relationship-id".into()),
                "inspector-relationship-waiting",
            ),
        ] {
            select(&shell, id, Some(selected), cx);
            assert!(matches!(details(&shell, id, cx), Details::NotFound));
            assert!(!shell.read_with(cx, |s, cx| s.inspector.get(id).unwrap().is_busy(cx)));
            assert!(cx.debug_bounds(selector).is_some());
        }
    }
}
