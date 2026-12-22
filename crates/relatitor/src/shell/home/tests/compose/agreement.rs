//! GC9. Exercise the control, the graph it writes and the coverage it reports.
use super::*;
use crate::shell::tests::press;
use relatitor_core::fleet::compose::{Exclusion, StorePreview};

fn preview(shell: &Entity<Shell>, cx: &mut VisualTestContext, snapshot: Snapshot) {
    check_all(shell, cx, snapshot);
    click(cx, "fleet-compose", false);
    wait(shell, cx, "the preview", |s| {
        panel(s).is_some_and(|p| p.preview.is_some() && p.busy.is_none())
    });
}

fn open_graph(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    click(cx, "compose-run", false);
    wait(shell, cx, "the composed database", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open && s.composed.get(db.id()).is_some())
    });
    cx.run_until_parked();
}

#[gpui::test]
fn a_reply_belongs_to_one_preview_even_after_reopening_the_same_stores(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    let (shell, cx) = window(ThemeChoice::Dark, None, cx);
    preview(&shell, cx, named(&example, ["Agent Memory"; 3]));
    let old = shell.read_with(cx, |s, _| panel(s).unwrap().current_job());
    assert!(shell.read_with(cx, |s, _| old(panel(s).unwrap())));
    click(cx, "compose-close", false);
    preview(&shell, cx, named(&example, ["Agent Memory"; 3]));
    assert!(!shell.read_with(cx, |s, _| old(panel(s).unwrap())));
    let first = shell.read_with(cx, |s, _| panel(s).unwrap().current_job());
    click(cx, "compose-repreview", false);
    assert!(!shell.read_with(cx, |s, _| first(panel(s).unwrap())));
    wait(&shell, cx, "the second preview", |s| {
        panel(s).unwrap().busy.is_none()
    });
}

#[gpui::test]
fn a_two_store_match_can_be_an_addition_or_agreement(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    // Bob is now in A and C. All three stores have Person nodes.
    let planner = &example.plan.sources[0].row.path;
    let writer = relate::Database::open(planner.to_str().unwrap()).unwrap();
    writer
        .connect()
        .unwrap()
        .query("CREATE (:Person {id: 8, name: 'Bob'})")
        .unwrap();
    writer.checkpoint().unwrap();
    drop(writer);
    for (choice, lower) in [(ThemeChoice::Dark, false), (ThemeChoice::Light, true)] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        preview(&shell, cx, named(&example, ["Agent Memory"; 3]));
        assert_eq!(
            shell.read_with(cx, |s, _| panel(s).unwrap().plan.quorum),
            None
        );
        click(cx, "compose-quorum-1", false);
        press("shift-tab enter", cx);
        assert_eq!(
            shell.read_with(cx, |s, _| panel(s).unwrap().plan.quorum),
            Some(2)
        );
        if !lower {
            press("tab space", cx);
            assert_eq!(
                shell.read_with(cx, |s, _| panel(s).unwrap().plan.quorum),
                None
            );
        }
        open_graph(&shell, cx);
        click(cx, "compose-agreement-details", false);
        let labels = fleet_accessibility::tree(cx).to_string();
        let expected = if lower { "2 of 3" } else { "3 of 3" };
        assert!(labels.contains(&format!(
            "Node label · Require {expected} stores with Person"
        )));
        assert!(labels.contains("Node label · 1 of 1 stores with Source · Single source, added"));
        assert!(labels.contains("Relationship type · Require 2 of 2 stores with ASSIGNED_TO"));
        click(cx, "compose-agreement-details", false);
        assert!(cx.debug_bounds("compose-coverage").is_none());
        let id = shell.update(cx, |s, cx| {
            let id = s.workspace().active_id().unwrap();
            s.select_tab(DatabaseTab::Query, cx);
            s.open_in_query(
                id,
                "MATCH (p:Person {id: 8}) RETURN p.rt_status LIMIT 1".into(),
                Params::new(),
                cx,
            );
            s.run_query(id, RunKind::Run, cx);
            id
        });
        wait(&shell, cx, "Bob's status", |s| {
            matches!(
                s.workspace().get(id).unwrap().result(),
                ResultSlot::Ready(_)
            )
        });
        shell.read_with(cx, |s, _| {
            let ResultSlot::Ready(result) = s.workspace().get(id).unwrap().result() else {
                unreachable!()
            };
            let QueryOutput::Rows(rows) = &result.output else {
                panic!("rows")
            };
            let expected = if lower { "agreed" } else { "added" };
            assert_eq!(rows.rows[0][0], Value::String(expected.into()));
        });
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn excluded_stores_never_vote(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    let (shell, cx) = window(ThemeChoice::Dark, None, cx);
    cx.simulate_accessibility_activation();
    let mut snapshot = named(&example, ["Agent Memory"; 3]);
    snapshot.rows[1].status = Status::WriterActive;
    preview(&shell, cx, snapshot);
    assert!(cx.debug_bounds("compose-exclusion-1").is_some());
    assert!(cx.debug_bounds("compose-quorum-0").is_some());
    assert!(cx.debug_bounds("compose-quorum-1").is_none());
    open_graph(&shell, cx);
    assert!(cx.debug_bounds("compose-excluded").is_some());
    click(cx, "compose-agreement-details", false);
    let labels = fleet_accessibility::tree(cx).to_string();
    assert!(labels.contains("Agreement · 2 of 2"));
    assert!(labels.contains("Require 2 of 2 stores with Person"));
    assert!(!labels.contains("stores with Source"));
}

#[gpui::test]
fn changing_labels_invalidates_the_preview_and_the_unsent_disclosure(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    let (shell, cx) = window(ThemeChoice::Light, None, cx);
    preview(&shell, cx, named(&example, ["Agent Memory"; 3]));
    // Simulate an over-cap survey without creating tens of thousands of nodes.
    shell.update(cx, |s, cx| {
        let store = &mut s.fleet.compose_panel().unwrap().preview.as_mut().unwrap()[0];
        *store = StorePreview::Excluded {
            store: store.store().clone(),
            exclusion: Exclusion::OverCap { nodes: 60_001 },
            survey: store.survey().cloned(),
        };
        cx.notify();
    });
    cx.run_until_parked();
    click(cx, "compose-review", false);
    wait(&shell, cx, "the disclosure", |s| {
        panel(s).unwrap().busy.is_none()
    });
    assert!(cx.debug_bounds("compose-disclosure").is_some());
    click(cx, "compose-label-0-0", false);
    assert!(cx.debug_bounds("compose-needs-preview").is_some());
    assert!(cx.debug_bounds("compose-send").is_none());
    click(cx, "compose-run", false);
    assert!(shell.read_with(cx, |s, _| panel(s).unwrap().busy.is_none()));
    click(cx, "compose-repreview", false);
    wait(&shell, cx, "the fresh survey", |s| {
        panel(s).unwrap().busy.is_none()
    });
    assert!(cx.debug_bounds("compose-needs-preview").is_none());
    assert!(cx.debug_bounds("compose-send").is_none());
    assert!(cx.debug_bounds("compose-review").is_some());
    assert!(cx.debug_bounds("compose-label-0-0").is_some());
}
