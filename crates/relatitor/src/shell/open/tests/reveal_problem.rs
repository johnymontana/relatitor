//! #687. Issue positions and change positions can differ, even in one group.
use super::*;
use crate::shell::{
    edit::{NextEditProblem, PreviousEditProblem, review::Review},
    tests::{focused_label, press},
};
use relatitor_core::{
    edit::{Change, ElementId, Target},
    result::{Map, Value},
};

fn announcement(cx: &mut VisualTestContext) -> String {
    let tree: serde_json::Value =
        cx.update(|w, _| serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap());
    let issue = tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .find(|n| n["aria"]["label"] == "Staged edit issue")
        .unwrap();
    assert_eq!(issue["aria"]["role"], "Status");
    issue["aria"]["value"].as_str().unwrap().to_owned()
}

fn visible(selector: &'static str, cx: &mut VisualTestContext) {
    let list = cx.debug_bounds("review-list").unwrap();
    let field = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is missing for {}", announcement(cx)));
    assert!(
        list.top() <= field.top() && field.bottom() <= list.bottom(),
        "{selector} {field:?} outside {list:?}"
    );
    assert!(field.right() <= list.right());
}

#[gpui::test]
fn reveal_problem_navigates_one_group_and_tracks_only_the_current_revision(
    cx: &mut TestAppContext,
) {
    let Some(source) = fixture("ontology.rl") else {
        return;
    };
    let dir = scratch("reveal-problem");
    let file = dir.join("review.rl");
    copy_store(&source, &file);
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_accessibility_activation();
        let id = edit_copy(&shell, &file, cx);
        let checked = |count, cx: &mut VisualTestContext| {
            wait_until(&shell, cx, "current validation", |s| {
                s.edits
                    .validation(id)
                    .is_some_and(|v| v.problems().len() == count)
            });
            redraw(&shell, cx);
        };
        shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            // The fixture starts with ten cities and ten companies.
            stage.push_group((20..50).map(|n| Change::SetProperty {
                target: Target::Node(ElementId::Stored(n)),
                key: "age".into(),
                value: Value::Float(35.0),
            }));
            cx.notify();
        });
        checked(30, cx);
        cx.dispatch_action(Review);
        cx.run_until_parked();
        assert!(drawn("review-current-0", cx));
        let bar = cx.debug_bounds("edit-checks").unwrap();
        let mut left = cx.debug_bounds("edit-problem").unwrap().right();
        for selector in [
            "edit-show-field",
            "edit-previous-problem",
            "edit-next-problem",
            "edit-override",
        ] {
            let control = cx.debug_bounds(selector).unwrap();
            assert!(left <= control.left() && control.right() <= bar.right());
            left = control.right();
        }

        click("edit-show-field", cx);
        press("tab tab", cx);
        for _ in 0..3 {
            press("enter", cx);
            assert_eq!(focused_label(cx), "Next issue");
        }
        let fourth = announcement(cx);
        for text in [
            "4 of 30",
            "Change 4 ·",
            "node #23",
            "Person 03",
            "age · FLOAT 35.0",
        ] {
            assert!(fourth.contains(text), "{fourth}");
        }
        assert!(drawn("review-current-3", cx));
        for selector in [
            "review-description-3",
            "review-problem-3",
            "review-diff-3",
            "review-statement-3",
        ] {
            visible(selector, cx);
        }
        press("shift-tab enter", cx);
        assert_eq!(focused_label(cx), "Previous issue");
        assert!(drawn("review-current-2", cx));
        click("edit-next-problem", cx);
        assert_eq!(announcement(cx), fourth);
        assert_eq!(focused_label(cx), "Next issue");
        assert!(drawn("review-current-3", cx));
        visible("review-problem-3", cx);
        visible("review-statement-3", cx);

        click("review-remove-3", cx);
        checked(29, cx);
        assert!(announcement(cx).contains("1 of 29"));
        assert!(drawn("review-current-0", cx));
        assert!(!drawn("review-problem-3", cx));
        click("review-undo", cx);
        checked(30, cx);
        assert!(announcement(cx).contains("1 of 30"));
        assert!(drawn("review-current-0", cx));

        // The last two warnings now share a creation outside the viewport.
        let person = shell.update(cx, |s, cx| {
            let stage = s.edits.stage_mut(id).unwrap();
            let person = stage.create_node(
                vec!["Person".into()],
                Map::from([
                    ("id".into(), Value::Integer(300)),
                    ("age".into(), Value::Float(42.5)),
                ]),
            );
            assert!(s.edits.validation(id).is_none());
            cx.notify();
            person
        });
        checked(32, cx);
        cx.dispatch_action(PreviousEditProblem);
        cx.run_until_parked();
        assert!(announcement(cx).contains("32 of 32 · Change 31"));
        assert!(announcement(cx).contains("age · FLOAT 42.5"));
        assert!(drawn("review-current-30", cx));
        visible("review-problem-30", cx);
        // With 32 issues MIN is a full cycle and MAX is one step back.
        for (offset, position) in [(isize::MIN, 32), (isize::MAX, 31), (2, 1), (-1, 32)] {
            shell.update(cx, |s, cx| s.move_edit_problem(offset, cx));
            cx.run_until_parked();
            assert!(announcement(cx).contains(&format!("· {position} of 32 ·")));
        }
        click("edit-previous-problem", cx);
        assert!(announcement(cx).contains("31 of 32 · Change 31"));
        assert!(announcement(cx).contains("Missing required property · name"));
        visible("review-missing-30", cx);
        assert!(!drawn("review-problem-30", cx));
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().push(Change::SetProperty {
                target: Target::Node(person),
                key: "name".into(),
                value: Value::String("Another person".into()),
            });
            cx.notify();
        });
        checked(31, cx);
        assert!(announcement(cx).contains("1 of 31 · Change 1"));
        assert_eq!(focused_label(cx), "Previous issue");
        press("enter", cx);
        let last = announcement(cx);
        assert!(last.contains("31 of 31 · Change 31"), "{last}");
        visible("review-problem-30", cx);
        assert!(!drawn("review-missing-30", cx));
        cx.dispatch_action(NextEditProblem);
        cx.run_until_parked();
        assert!(announcement(cx).contains("1 of 31 · Change 1"));
        visible("review-problem-0", cx);
        shell.update(cx, |s, cx| {
            s.edits.stage_mut(id).unwrap().clear();
            s.close_database(id, cx);
        });
        wait_until(&shell, cx, "closed", |s| s.workspace().is_empty());
    }
    std::fs::remove_dir_all(dir).ok();
}
