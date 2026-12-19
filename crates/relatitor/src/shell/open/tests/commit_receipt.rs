//! Exercise #713 against a disposable database in the 1280 × 800 shell.
use super::*;
use crate::shell::{inspector::selected_vector_node, tests::press};
use relatitor_core::{
    edit::{Change, ElementId, Target},
    query::RunKind,
    result::Value,
    session::{Namespace, Params},
    shell::{DatabaseTab, ResultSlot, Selected},
};

fn commit(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    wait_until(shell, cx, "checked", |s| s.edits.validation(id).is_some());
    redraw(shell, cx);
    click("review-open", cx);
    click("review-commit", cx);
    wait_until(shell, cx, "committed", |s| s.receipts.contains_key(&id));
    redraw(shell, cx);
    let bounds = cx.debug_bounds("commit-receipt").unwrap();
    assert!(bounds.bottom() <= cx.debug_bounds("database-tabs").unwrap().top());
    assert!(bounds.right() <= px(1280.) && bounds.bottom() < px(800.));
    assert!(bounds.contains(&cx.debug_bounds("receipt-dismiss").unwrap().center()));
}

fn reviewed(id: i64) -> Change {
    Change::SetProperty {
        target: Target::Node(ElementId::Stored(id)),
        key: "reviewed".into(),
        value: Value::Boolean(true),
    }
}

#[gpui::test]
fn inspect_and_verify_without_rerunning_or_losing_the_editor(cx: &mut TestAppContext) {
    let Some(source) = fixture("basic.rl") else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("receipt");
        let path = dir.join("basic.rl");
        copy_store(&source, &path);
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = edit_copy(&shell, &path, cx);
        let query = "MATCH (p:Person) WHERE p.name = $name RETURN p LIMIT 1";
        shell.update(cx, |s, cx| {
            s.open_in_query(
                id,
                query.into(),
                Params::from([("name".into(), Value::String("Person 00".into()))]),
                cx,
            );
            s.run_query(id, RunKind::Run, cx);
        });
        let ready = |s: &Shell| {
            matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Ready(_)
            )
        };
        wait_for_read(&shell, cx, ready);
        let person = shell.update(cx, |s, cx| {
            s.pin_result(id, cx);
            let Value::Node(node) = &s.query.get(id).unwrap().history.pins[0].result(cx).rows[0][0]
            else {
                panic!("Person 00")
            };
            let person = node.id;
            s.route
                .select(Some(Selected::Node(person.to_string().into())));
            person
        });
        wait_for_read(&shell, cx, |s| selected_vector_node(s, id).is_some());
        let draft = "RETURN $unfinished";
        shell.update(cx, |s, cx| {
            s.open_in_query(
                id,
                draft.into(),
                Params::from([("unfinished".into(), Value::Integer(45))]),
                cx,
            );
            s.set_query_namespace(id, Namespace::System, cx);
            s.edits.stage_mut(id).unwrap().push(reviewed(person));
            cx.notify();
        });
        commit(&shell, id, cx);
        assert_eq!(message(&shell, cx).as_deref(), Some("Committed 1 change."));
        assert!(drawn("pin-historical", cx));
        let unchanged = |cx: &mut VisualTestContext| {
            shell.read_with(cx, |s, cx| {
                let tab = s.query.get(id).unwrap();
                assert!(
                    tab.summary.is_none() && s.last_query_request(id).is_none() && !tab.is_busy(cx)
                );
                assert!(matches!(
                    s.workspace().get(id).unwrap().result(),
                    ResultSlot::Empty
                ));
                assert_eq!(tab.editor.read(cx).text(), draft);
                assert_eq!(tab.params.to_rows(cx)[0].text, "45");
                assert_eq!(tab.guardrails.namespace, Namespace::System);
                assert_eq!(tab.history.entries.len(), 1);
                let Value::Node(old) = &tab.history.pins[0].result(cx).rows[0][0] else {
                    panic!("pin")
                };
                assert!(!old.properties.contains_key("reviewed"));
            })
        };
        unchanged(cx);
        assert!(
            cx.update(|window, cx| window.focused(cx).is_some()),
            "focus after commit"
        );
        let other = dir.join("other.rl");
        copy_store(&source, &other);
        let second = shell.update(cx, |s, cx| s.open_recent(&other, cx));
        wait_until(&shell, cx, "other database", |s| settled(s, &[second]));
        redraw(&shell, cx);
        assert!(!drawn("commit-receipt", cx));
        shell.update(cx, |s, cx| s.activate_database(id, cx));
        redraw(&shell, cx);
        click("edit-toggle", cx);
        wait_until(&shell, cx, "reader", |s| settled(s, &[id]));
        redraw(&shell, cx);
        assert!(drawn("receipt-inspect-0", cx));
        palette_action("Inspect the first surviving target on the receipt page", cx);
        wait_for_read(&shell, cx, |s| selected_vector_node(s, id).is_some());
        shell.read_with(cx, |s, _| {
            let node = selected_vector_node(s, id).unwrap();
            assert_eq!(node.id, person);
            assert_eq!(node.properties["reviewed"], Value::Boolean(true));
            assert_eq!(node.properties["name"], Value::String("Person 00".into()));
        });
        click("receipt-verify-0", cx);
        assert!(drawn("receipt-cancel-0", cx));
        press("enter", cx);
        assert!(!drawn("receipt-replace-0", cx));
        assert!(
            cx.update(|window, cx| window.focused(cx).is_some()),
            "focus after cancel"
        );
        unchanged(cx);
        click("receipt-verify-0", cx);
        press("tab enter", cx);
        shell.read_with(cx, |s, cx| {
            assert_eq!(s.route().tab(), DatabaseTab::Query);
            let tab = s.query.get(id).unwrap();
            assert!(tab.editor.read(cx).text().contains("$id"));
            assert_eq!(tab.params.to_rows(cx)[0].text, person.to_string());
            assert_eq!(tab.guardrails.namespace, Namespace::Data);
            assert!(s.last_query_request(id).is_none() && !tab.is_busy(cx));
        });
        palette_action("Dismiss the commit receipt", cx);
        assert!(!drawn("commit-receipt", cx));
        shell.update(cx, |s, cx| s.run_query(id, RunKind::Run, cx));
        wait_for_read(&shell, cx, ready);
        shell.update(cx, |s, cx| {
            let ResultSlot::Ready(result) = s.workspace().get(id).unwrap().result() else {
                unreachable!()
            };
            let node = relatitor_core::inspect::node_in_result(result, person).unwrap();
            assert_eq!(node.properties["reviewed"], Value::Boolean(true));
            s.close_database(id, cx);
            s.close_database(second, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[gpui::test]
fn search_all_pages_and_omit_deleted_actions(cx: &mut TestAppContext) {
    let Some(source) = fixture("basic.rl") else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("receipt-batch");
        let path = dir.join("basic.rl");
        copy_store(&source, &path);
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = edit_copy(&shell, &path, cx);
        select_people(&shell, id, "chip-1-0", 2, cx);
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            stage.push_group((20..50).map(reviewed));
            stage.push(Change::DeleteRelationship {
                id: ElementId::Stored(0),
            });
            cx.notify();
        });
        commit(&shell, id, cx);
        shell.read_with(cx, |s, _| {
            assert!(matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Empty
            ));
            assert_eq!(s.query.get(id).unwrap().history.entries.len(), 1);
        });
        assert!(drawn("receipt-row-2", cx) && !drawn("receipt-row-3", cx));
        click("receipt-prev", cx);
        assert!(drawn("receipt-row-0", cx));
        click("receipt-next", cx);
        assert!(!drawn("receipt-row-2", cx) && drawn("receipt-row-3", cx));
        click("receipt-verify-3", cx);
        assert!(drawn("receipt-replace-3", cx));
        for _ in 1..10 {
            click("receipt-next", cx);
        }
        click("receipt-next", cx);
        assert!(drawn("receipt-row-30", cx) && !drawn("receipt-row-29", cx));
        assert!(!drawn("receipt-inspect-30", cx));
        for _ in 1..10 {
            click("receipt-prev", cx);
        }
        assert!(drawn("receipt-verify-3", cx) && !drawn("receipt-replace-3", cx));
        click("receipt-search", cx);
        cx.simulate_input("DeLeTeD");
        cx.run_until_parked();
        assert!(drawn("receipt-row-30", cx));
        assert!(!drawn("receipt-inspect-30", cx) && !drawn("receipt-verify-30", cx));
        press("escape", cx);
        cx.simulate_input("#49");
        cx.run_until_parked();
        assert!(drawn("receipt-row-29", cx) && !drawn("receipt-row-0", cx));
        click("receipt-inspect-29", cx);
        wait_for_read(&shell, cx, |s| {
            selected_vector_node(s, id).is_some_and(|n| n.id == 49)
        });
        shell.update(cx, |s, cx| s.close_database(id, cx));
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        assert!(shell.read_with(cx, |s, _| s.receipts.is_empty()));
        std::fs::remove_dir_all(&dir).ok();
    }
}

#[gpui::test]
fn closed_writer_does_not_deliver_a_receipt_to_another_database(cx: &mut TestAppContext) {
    use crate::shell::edit::review::CommitChanges;
    let Some(source) = fixture("basic.rl") else {
        return;
    };
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let dir = scratch("receipt-closed");
        let first = dir.join("first.rl");
        let second = dir.join("second.rl");
        copy_store(&source, &first);
        copy_store(&source, &second);
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let other = edit_copy(&shell, &second, cx);
        let id = edit_copy(&shell, &first, cx);
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().push(reviewed(20));
            s.open_review(id, cx);
            cx.notify();
        });
        wait_until(&shell, cx, "checked", |s| s.edits.validation(id).is_some());
        redraw(&shell, cx);
        cx.update(|window, cx| {
            window.dispatch_action(Box::new(CommitChanges), cx);
        });
        shell.update(cx, |s, cx| {
            assert!(s.edits.busy(id));
            // Simulate teardown before delivery, bypassing the normal busy veto.
            s.edits.drop_for(id);
            s.close_database(id, cx);
            s.activate_database(other, cx);
            s.edits.stage_mut(other).unwrap().push(reviewed(21));
        });
        wait_until(&shell, cx, "closed", |s| {
            s.workspace().get(id).is_none() && s.edits.validation(other).is_some()
        });
        redraw(&shell, cx);
        assert!(!drawn("commit-receipt", cx));
        shell.update(cx, |s, cx| {
            assert!(s.receipts.is_empty());
            assert!(s.begin_notice(id, cx).is_none());
            assert_eq!(s.workspace().active_id(), Some(other));
            assert_eq!(s.edits.stage(other).unwrap().at(0), Some(&reviewed(21)));
            s.edits.stage_mut(other).unwrap().clear();
            s.close_database(other, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
        std::fs::remove_dir_all(dir).ok();
    }
}
