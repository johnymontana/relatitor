//! Conflict review uses the entire snapshot, even before a query has run.
use super::*;
use crate::shell::tests::press;
use relatitor_core::shell::DatabaseId;

fn open(shell: &Entity<Shell>, example: Example, cx: &mut VisualTestContext) -> DatabaseId {
    cx.simulate_accessibility_activation();
    let graph = compose(&example.plan, None, &CancelToken::new()).unwrap();
    let id = shell.update(cx, |s, cx| s.open_example(example, graph, cx));
    wait(shell, cx, "the example opens", |s| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    cx.run_until_parked();
    id
}

fn labels(cx: &mut VisualTestContext) -> String {
    fleet_accessibility::tree(cx).to_string()
}

#[gpui::test]
fn both_demo_disputes_can_be_reviewed_without_a_query(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        let id = open(&shell, Example::create().unwrap(), cx);
        assert!(labels(cx).contains("Conflicts · 2"));
        click(cx, "compose-conflicts", false);
        let first = labels(cx);
        for text in [
            "Decision · D-17",
            "status differs",
            "A · planner = approved",
            "B · researcher · No match in selection",
            "C · coder = superseded",
            "Unique key · Decision.id",
        ] {
            assert!(first.contains(text), "missing {text}");
        }
        let panel = cx.debug_bounds("compose-conflict-panel").unwrap();
        let list = cx.debug_bounds("compose-dispute-0").unwrap();
        let detail = cx.debug_bounds("compose-dispute-detail").unwrap();
        assert!(panel.right() <= px(1280.) && panel.bottom() <= px(800.));
        assert!(list.right() <= detail.left());
        press("down", cx);
        let tree = fleet_accessibility::tree(cx);
        let focus = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"];
        assert_eq!(focus["role"], "ListBox");
        let active = &tree["nodes"][tree["active_descendant_focus"].as_str().unwrap()]["aria"];
        assert_eq!(active["role"], "ListBoxOption");
        assert!(active.to_string().contains("Task · T-42"));
        press("tab", cx);
        let tree = fleet_accessibility::tree(cx);
        let focus = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()]["aria"];
        assert_eq!(focus["role"], "List");
        let next = labels(cx);
        for text in [
            "Task · T-42",
            "ASSIGNED_TO allows only one target",
            "A · planner = Person · Ada",
            "C · coder = Person · Bob",
            "B · researcher · No match in selection",
            "Unique key · Task.id",
        ] {
            assert!(next.contains(text), "missing {text}");
        }
        assert!(!next.contains("A · planner = approved"));
        click(cx, "compose-filter-2", false);
        assert!(labels(cx).contains("C · coder = Person · Bob"));
        click(cx, "compose-dispute-0", false);
        assert!(labels(cx).contains("C · coder = superseded"));
        click(cx, "compose-agreement-details", false);
        assert!(cx.debug_bounds("compose-conflict-panel").is_none());
        click(cx, "compose-conflicts", false);
        assert!(cx.debug_bounds("compose-coverage").is_none());
        click(cx, "compose-conflicts", false);
        assert!(cx.debug_bounds("compose-conflict-panel").is_none());
        shell.update(cx, |s, cx| s.close_database(id, cx));
    }
}

#[gpui::test]
fn zero_observed_conflicts_with_a_busy_source_reports_incomplete_coverage(cx: &mut TestAppContext) {
    let (shell, cx) = window(ThemeChoice::Dark, None, cx);
    let mut example = Example::create().unwrap();
    example.plan.sources[2].row.status = Status::WriterActive;
    open(&shell, example, cx);
    assert!(labels(cx).contains("Conflicts · 0 · Partial coverage"));
    click(cx, "compose-conflicts", false);
    assert!(labels(cx).contains("Coverage is incomplete"));
    assert!(cx.debug_bounds("compose-excluded").is_some());
}

#[gpui::test]
fn recompose_replaces_the_list_and_selection(cx: &mut TestAppContext) {
    let (shell, cx) = window(ThemeChoice::Light, None, cx);
    let example = Example::create().unwrap();
    let planner = example.plan.sources[0].row.path.clone();
    let first = open(&shell, example, cx);
    click(cx, "compose-conflicts", false);
    press("end", cx);
    assert!(labels(cx).contains("C · coder = Person · Bob"));
    let db = relate::Database::open(planner.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("MATCH (n:Decision {id:'D-17'}) SET n.status = 'superseded'")
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    wait(&shell, cx, "the stale banner", |s| {
        s.composed.get(first).is_some_and(|o| o.is_stale())
    });
    assert!(labels(cx).contains("Conflicts · 2"));
    click(cx, "compose-recompose", false);
    wait(&shell, cx, "the recomposed database", |s| {
        s.workspace().active().is_some_and(|db| {
            db.id() != first && db.state() == &OpenState::Open && s.composed.get(db.id()).is_some()
        })
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("compose-conflict-panel").is_none());
    assert!(labels(cx).contains("Conflicts · 1"));
    click(cx, "compose-conflicts", false);
    assert!(labels(cx).contains("C · coder = Person · Bob"));
}

#[gpui::test]
fn a_long_review_pages_through_the_whole_snapshot(cx: &mut TestAppContext) {
    let (shell, cx) = window(ThemeChoice::Light, None, cx);
    let example = Example::create().unwrap();
    for (i, statement) in [
        (
            0,
            "UNWIND range(100,124) AS n CREATE (:Decision {id:toString(n), status:'pending'})",
        ),
        (
            2,
            "UNWIND range(100,124) AS n CREATE (:Decision {id:toString(n), status:'approved'})",
        ),
    ] {
        let path = &example.plan.sources[i].row.path;
        let writer = relate::Database::open(path.to_str().unwrap()).unwrap();
        writer.connect().unwrap().query(statement).unwrap();
        writer.checkpoint().unwrap();
    }
    open(&shell, example, cx);
    click(cx, "compose-conflicts", false);
    assert!(labels(cx).contains("1 of 27 · Decision"));
    assert!(cx.debug_bounds("compose-dispute-26").is_none());
    press("end", cx);
    assert!(labels(cx).contains("27 of 27 · Task"));
    assert!(cx.debug_bounds("compose-dispute-26").is_some());
    assert!(cx.debug_bounds("compose-dispute-0").is_none());
    press("pageup", cx);
    assert!(labels(cx).contains("23 of 27 · Decision"));
    press("pagedown home", cx);
    assert!(labels(cx).contains("1 of 27 · Decision"));
    assert!(cx.debug_bounds("compose-dispute-0").is_some());
}
