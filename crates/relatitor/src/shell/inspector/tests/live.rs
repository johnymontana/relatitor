//! Live-store reads, paging, row budgets and copying the latest values.

use super::*;

/// A directory store of two people, one of whom knows the other.
fn people_store() -> (TempFolder, PathBuf) {
    let dir = TempFolder::new();
    let path = dir.path().join("people");
    let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
    let mut conn = db.connect().expect("connect");
    let statement = "CREATE (:Person {id: 1, name: 'Ada'})\
                     -[:KNOWS {since: 2020}]->(:Person {id: 2, name: 'Bob'})";
    conn.query(statement)
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
    drop(conn);
    db.checkpoint().expect("checkpoint");
    drop(db);
    (dir, path)
}

/// Lets the live read again come round, by the test clock, until `done`
/// holds for what the inspector of `id` shows.
fn refreshed_until(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Details) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(LIVE_REFRESH);
        cx.run_until_parked();
        read(shell, id, cx);
        if done(&details(shell, id, cx)) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not show");
        // The engine is real: give the live reader a moment to see the commit.
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn property(details: &Details, key: &str) -> Option<Value> {
    match details {
        Details::Node(d) => d.node.properties.get(key).cloned(),
        Details::Relationship(d) => d.relationship.properties.get(key).cloned(),
        _ => None,
    }
}

#[gpui::test]
fn a_live_store_updates_the_selected_node(cx: &mut TestAppContext) {
    let (_dir, path) = people_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    let rows = query(
        &shell,
        id,
        "MATCH (a:Person {id: 1})-[k:KNOWS]->() RETURN a, k LIMIT 1",
        cx,
    );
    let (ada, knows) = match (&rows[0][0], &rows[0][1]) {
        (Value::Node(a), Value::Relationship(k)) => (a.clone(), k.clone()),
        other => panic!("a node and a relationship, not {other:?}"),
    };
    let refreshes = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().refresh.is_some())
    };

    // A snapshot cannot change: nothing is read again.
    select(&shell, id, Some(Selected::Node(ada.id.to_string())), cx);
    read(&shell, id, cx);
    assert_eq!(
        property(&details(&shell, id, cx), "name"),
        Some(Value::String("Ada".into()))
    );
    assert!(!refreshes(&shell, cx));

    // Following live: the inspector is made again for the new session.
    shell.update(cx, |s, cx| s.toggle_live(cx));
    settle(&shell, cx, "live", |s, _| {
        s.route().mode() == Mode::ReadOnlyLive
    });
    read(&shell, id, cx);
    assert!(refreshes(&shell, cx));
    assert_eq!(
        property(&details(&shell, id, cx), "name"),
        Some(Value::String("Ada".into()))
    );

    // A writer changes the node: the inspector shows the new name.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    writer
        .connect()
        .expect("connect the writer")
        .query("MATCH (p:Person {id: 1}) SET p.name = 'Grace'")
        .expect("write");
    refreshed_until(&shell, id, cx, "the new name", |d| {
        property(d, "name") == Some(Value::String("Grace".into()))
    });
    assert!(drawn("inspector-node".into(), cx));
    // The groups stay: one KNOWS, open, with Bob.
    let groups = shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().groups().to_vec());
    assert_eq!(groups.len(), 1);
    assert!(groups[0].open);
    assert_eq!(groups[0].loaded.len(), 1);

    // And a relationship.
    select(
        &shell,
        id,
        Some(Selected::Relationship(knows.id.to_string())),
        cx,
    );
    read(&shell, id, cx);
    assert!(refreshes(&shell, cx));
    assert_eq!(
        property(&details(&shell, id, cx), "since"),
        Some(Value::Integer(2020))
    );
    writer
        .connect()
        .expect("connect the writer")
        .query("MATCH ()-[k:KNOWS]->() SET k.since = 2021")
        .expect("write");
    refreshed_until(&shell, id, cx, "the new year", |d| {
        property(d, "since") == Some(Value::Integer(2021))
    });
    assert!(drawn("inspector-relationship".into(), cx));

    // The writer goes before the reader.
    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- out-of-date neighbour rows on a live store (issue #271) ---------------

/// Lets the live read again come round, by the test clock, until `done`
/// holds for the inspector of `id`.
fn state_refreshed_until(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&super::super::state::InspectorState) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(LIVE_REFRESH);
        cx.run_until_parked();
        read(shell, id, cx);
        if shell.read_with(cx, |s, _| done(s.inspector.get(id).expect("an inspector"))) {
            return;
        }
        assert!(started.elapsed() < PATIENCE, "{what} did not show");
        // The engine is real: give the live reader a moment to see the commit.
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Follows database `id` live with node `node` selected in the inspector.
fn follow_live(shell: &Entity<Shell>, id: DatabaseId, node: i64, cx: &mut VisualTestContext) {
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    select(shell, id, Some(Selected::Node(node.to_string())), cx);
    read(shell, id, cx);
    shell.update(cx, |s, cx| s.toggle_live(cx));
    settle(shell, cx, "live", |s, _| {
        s.route().mode() == Mode::ReadOnlyLive
    });
    read(shell, id, cx);
}

fn ids(rows: &[relatitor_core::inspect::Neighbour]) -> Vec<i64> {
    rows.iter().map(|n| n.relationship.id).collect()
}

/// The relationship ids of the rows whose neighbour is named one of `names`.
fn ids_named(rows: &[relatitor_core::inspect::Neighbour], names: &[&str]) -> Vec<i64> {
    rows.iter()
        .filter(|n| {
            names
                .iter()
                .any(|name| n.node.properties.get("name") == Some(&Value::String((*name).into())))
        })
        .map(|n| n.relationship.id)
        .collect()
}

fn groups(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Vec<GroupView> {
    shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().groups().to_vec())
}

/// Runs `statement` on the writer.
fn write(writer: &relate::Database, statement: &str) {
    writer
        .connect()
        .expect("connect the writer")
        .query(statement)
        .unwrap_or_else(|err| panic!("{statement}: {err}"));
}

#[gpui::test]
fn a_group_opened_by_hand_follows_a_live_store(cx: &mut TestAppContext) {
    use relatitor_core::inspect::OPEN_GROUPS;
    // A node with more groups than are read with it.
    let dir = TempFolder::new();
    let path = dir.path().join("centre");
    {
        let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
        let mut conn = db.connect().expect("connect");
        let statement = "CREATE (c:Centre {name: 'centre'}) \
                         CREATE (c)-[:A]->(:Leaf {name: 'a'}), (c)-[:B]->(:Leaf {name: 'b'}), \
                         (c)-[:C]->(:Leaf {name: 'c'}), (c)-[:D]->(:Leaf {name: 'd'})";
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
        drop(conn);
        db.checkpoint().expect("checkpoint");
    }
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let centre = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Centre"])
        .expect("the centre");
    follow_live(&shell, id, centre.id, cx);
    let last = OPEN_GROUPS;
    let before = groups(&shell, id, cx);
    assert_eq!(before.len(), OPEN_GROUPS + 1);
    assert_eq!(before[last].group.rel_type, "D");
    assert!(!before[last].open && before[last].loaded.is_empty());

    // Opened by hand: it reads its first page.
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, last, cx));
    read(&shell, id, cx);
    assert_eq!(groups(&shell, id, cx)[last].loaded.len(), 1);

    // The writer adds a D: the group shows it, and agrees with its count.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (c:Centre) CREATE (c)-[:D]->(:Leaf {name: 'new'})",
    );
    state_refreshed_until(&shell, id, cx, "the new neighbour", |state| {
        state.groups()[last].loaded.len() == 2
    });
    let group = groups(&shell, id, cx)[last].clone();
    assert_eq!(group.group.count, 2);
    assert!(!group.stale, "read again");
    assert!(group.open);
    assert_eq!(ids_named(&group.loaded, &["new"]).len(), 1);
    redraw(&shell, cx);
    assert!(!drawn(format!("inspector-stale-{last}"), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_group_paged_past_one_page_follows_a_live_store(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    // Show more twice: three pages.
    for _ in 0..2 {
        shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
        read(&shell, id, cx);
    }
    let before = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(before.len(), 3 * NEIGHBOUR_PAGE);

    // The writer takes away one of the first page and one of the third, and
    // adds one: every row shown after the first moves.
    let gone = ids_named(&before, &["leaf 10", "leaf 121"]);
    assert_eq!(gone.len(), 2);
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(l:Leaf) WHERE l.name IN ['leaf 10', 'leaf 121'] DELETE r",
    );
    write(
        &writer,
        "MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf 501'})",
    );
    state_refreshed_until(&shell, id, cx, "the rows read again", |state| {
        let group = &state.groups()[0];
        group.group.count == 499
            && !group.stale
            && !group
                .loaded
                .iter()
                .any(|n| gone.contains(&n.relationship.id))
    });
    let group = groups(&shell, id, cx)[0].clone();
    assert_eq!(
        group.loaded.len(),
        3 * NEIGHBOUR_PAGE,
        "as many as were shown"
    );
    // The same rows as a fresh read of that many.
    let fresh = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        relatitor_core::inspect::reload_neighbours(
            session,
            hub.id,
            &group.group,
            3 * NEIGHBOUR_PAGE,
            RunOptions::default(),
        )
    });
    assert_eq!(
        ids(&group.loaded),
        ids(&fresh.wait().expect("a fresh read"))
    );

    // Show more goes on from there, with no row twice.
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    let more = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(more.len(), 4 * NEIGHBOUR_PAGE);
    let unique: std::collections::HashSet<i64> = ids(&more).into_iter().collect();
    assert_eq!(unique.len(), more.len());

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_failed_read_again_keeps_the_rows_and_says_why(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    let before = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(before.len(), 2 * NEIGHBOUR_PAGE);
    let gone = ids_named(&before, &["leaf 3"]);
    assert_eq!(gone.len(), 1);

    // The read again after the writer's change fails.
    let failure = SessionError::Engine {
        message: "the disk went away".into(),
    };
    let words = failure.to_string();
    shell.update(cx, |s, _| {
        s.inspector.get_mut(id).unwrap().fail_next_page = Some(failure);
    });
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(l:Leaf {name: 'leaf 3'}) DELETE r",
    );
    state_refreshed_until(&shell, id, cx, "the failed read again", |state| {
        state.page_error.is_some()
    });
    let (error, group, rows) = shell.read_with(cx, |s, _| {
        let state = s.inspector.get(id).unwrap();
        (
            state.page_error.clone(),
            state.groups()[0].clone(),
            relationship_rows(state.groups(), state.page_error.as_ref().map(|e| e.0)),
        )
    });
    assert_eq!(error, Some((0, words.clone())));
    assert!(group.stale, "still out of date");
    // The count is 499, or still 500 when the live reader saw the commit
    // between the node's statements; the next round has it either way.
    assert!((499..=500).contains(&group.group.count));
    // The rows read stay. They are those read before the change, or, when
    // a round's quiet check (issue #309) saw the commit before the node's
    // read did, the rows that check read, already without the one taken away.
    assert_eq!(group.loaded.len(), before.len(), "the rows read stay");
    assert!(
        ids(&group.loaded) == ids(&before) || !ids(&group.loaded).contains(&gone[0]),
        "the rows read stay"
    );
    assert_eq!(
        rows[..3],
        [RelRow::Header(0), RelRow::Stale(0), RelRow::MoreError(0)]
    );
    redraw(&shell, cx);
    assert!(drawn("inspector-stale-0".into(), cx));
    assert!(drawn("inspector-more-error-0".into(), cx));

    // The next round reads them again, and the error goes.
    state_refreshed_until(&shell, id, cx, "the rows read again", |state| {
        !state.groups()[0].stale && state.groups()[0].group.count == 499
    });
    let (error, group) = shell.read_with(cx, |s, _| {
        let state = s.inspector.get(id).unwrap();
        (state.page_error.clone(), state.groups()[0].clone())
    });
    assert_eq!(error, None);
    assert_eq!(group.loaded.len(), 2 * NEIGHBOUR_PAGE);
    assert!(!ids(&group.loaded).contains(&gone[0]));
    redraw(&shell, cx);
    assert!(!drawn("inspector-stale-0".into(), cx));
    assert!(!drawn("inspector-more-error-0".into(), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- rows that change with the same count on a live store (issue #309) -----

#[test]
fn the_groups_checked_are_those_the_node_read_does_not_cover() {
    use relatitor_core::inspect::{Neighbour, NeighbourGroup};
    let group = |loaded: usize, stale: bool| GroupView {
        group: NeighbourGroup {
            rel_type: "T".into(),
            outgoing: true,
            count: 500,
        },
        open: loaded > 0,
        loaded: (0..loaded)
            .map(|i| Neighbour {
                relationship: relatitor_core::result::Relationship {
                    id: i as i64,
                    start: 0,
                    end: 1,
                    rel_type: "T".into(),
                    properties: Default::default(),
                },
                node: Node {
                    id: 1,
                    labels: Vec::new(),
                    properties: Default::default(),
                },
            })
            .collect(),
        stale,
    };
    let groups = vec![
        // Read with the node, one page: its first page covers it.
        group(NEIGHBOUR_PAGE, false),
        // Paged past one page.
        group(2 * NEIGHBOUR_PAGE, false),
        // Paged past one page, but out of date: it is read again anyway.
        group(2 * NEIGHBOUR_PAGE, true),
        // Not read with the node and never opened: nothing shown.
        group(0, false),
        // Opened by hand.
        group(1, false),
        // Opened by hand and out of date.
        group(1, true),
    ];
    assert_eq!(groups_to_check(&groups, 3), [1, 4]);
    // With no first pages, every group that shows rows and is current.
    assert_eq!(groups_to_check(&groups, 0), [0, 1, 4]);
    assert_eq!(groups_to_check(&[], 3), Vec::<usize>::new());
}

#[gpui::test]
fn a_group_paged_past_one_page_notices_rows_changed_with_the_same_count(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    // Show more twice: three pages.
    for _ in 0..2 {
        shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
        read(&shell, id, cx);
    }
    let before = groups(&shell, id, cx)[0].loaded.clone();
    assert_eq!(before.len(), 3 * NEIGHBOUR_PAGE);
    let gone = ids_named(&before, &["leaf 121"]);
    assert_eq!(gone.len(), 1);

    // In one statement the writer takes away one of the third page and adds
    // one at the end: the count stays 500 and the first page is the same, so
    // the node read again is the same.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(:Leaf {name: 'leaf 121'}) DELETE r \
         WITH count(*) AS gone \
         MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf 501'})",
    );
    state_refreshed_until(&shell, id, cx, "the changed rows", |state| {
        let group = &state.groups()[0];
        // Quiet: never out of date, never Loading….
        assert!(!group.stale, "the group is not marked out of date");
        assert_eq!(state.loading_group(), None, "nothing shows as loading");
        group.loaded.len() == 3 * NEIGHBOUR_PAGE
            && !group
                .loaded
                .iter()
                .any(|n| gone.contains(&n.relationship.id))
    });
    let group = groups(&shell, id, cx)[0].clone();
    assert_eq!(group.group.count, 500);
    assert!(!group.stale);
    // The same rows as a fresh read of that many.
    let fresh = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        relatitor_core::inspect::reload_neighbours(
            session,
            hub.id,
            &group.group,
            3 * NEIGHBOUR_PAGE,
            RunOptions::default(),
        )
    });
    assert_eq!(group.loaded, fresh.wait().expect("a fresh read"));
    redraw(&shell, cx);
    assert!(!drawn("inspector-stale-0".into(), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_group_opened_by_hand_notices_rows_changed_with_the_same_count(cx: &mut TestAppContext) {
    use relatitor_core::inspect::OPEN_GROUPS;
    // A node with more groups than are read with it.
    let dir = TempFolder::new();
    let path = dir.path().join("centre");
    {
        let db = relate::Database::open(path.to_str().expect("UTF-8 path")).expect("create");
        let mut conn = db.connect().expect("connect");
        let statement = "CREATE (c:Centre {name: 'centre'}) \
                         CREATE (c)-[:A]->(:Leaf {name: 'a'}), (c)-[:B]->(:Leaf {name: 'b'}), \
                         (c)-[:C]->(:Leaf {name: 'c'}), (c)-[:D]->(:Leaf {name: 'd'})";
        conn.query(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
        drop(conn);
        db.checkpoint().expect("checkpoint");
    }
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let centre = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Centre"])
        .expect("the centre");
    follow_live(&shell, id, centre.id, cx);
    let last = OPEN_GROUPS;
    assert_eq!(groups(&shell, id, cx)[last].group.rel_type, "D");

    // Opened by hand: it reads its first page.
    shell.update(cx, |s, cx| s.inspector_toggle_group(id, last, cx));
    read(&shell, id, cx);
    let before = groups(&shell, id, cx)[last].loaded.clone();
    assert_eq!(ids_named(&before, &["d"]).len(), 1);

    // In one statement the writer swaps its one D for another: the count
    // stays 1.
    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(
        &writer,
        "MATCH (:Centre)-[r:D]->(:Leaf {name: 'd'}) DELETE r \
         WITH count(*) AS gone \
         MATCH (c:Centre) CREATE (c)-[:D]->(:Leaf {name: 'd2'})",
    );
    state_refreshed_until(&shell, id, cx, "the new neighbour", |state| {
        let group = &state.groups()[last];
        assert!(!group.stale, "the group is not marked out of date");
        assert_eq!(state.loading_group(), None, "nothing shows as loading");
        ids_named(&group.loaded, &["d2"]).len() == 1
    });
    let group = groups(&shell, id, cx)[last].clone();
    assert_eq!(group.group.count, 1);
    assert!(group.open);
    assert_eq!(group.loaded.len(), 1);
    assert!(
        ids_named(&group.loaded, &["d"]).is_empty(),
        "the old one is gone"
    );
    redraw(&shell, cx);
    assert!(!drawn(format!("inspector-stale-{last}"), cx));

    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[test]
fn invalidating_a_quiet_read_preserves_a_click_on_another_group() {
    use super::super::state::NeighbourRead;
    let check = |pending| NeighbourRead::Check {
        g: 1,
        count: 50,
        pending,
    };
    assert_eq!(check(None).invalidate(), None);
    let queued = check(Some(3));
    assert_eq!(queued.invalidate(), Some(queued));
    assert_eq!(NeighbourRead::Append { g: 2, skip: 50 }.invalidate(), None);
}

#[gpui::test]
fn show_more_during_a_check_reads_the_next_page(cx: &mut TestAppContext) {
    let (_dir, path) = hub_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .expect("the hub");
    follow_live(&shell, id, hub.id, cx);
    shell.update(cx, |s, cx| s.inspector_show_more(id, 0, cx));
    read(&shell, id, cx);
    assert_eq!(groups(&shell, id, cx)[0].loaded.len(), 2 * NEIGHBOUR_PAGE);

    // The test clock comes round to a live round and its check of the group.
    settle(&shell, cx, "a check", |s, _| {
        s.inspector.get(id).is_some_and(|state| state.is_checking())
    });
    // A repeated press while the check stops must not append twice.
    shell.update(cx, |s, cx| {
        s.inspector_show_more(id, 0, cx);
        s.inspector_show_more(id, 0, cx);
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().loading_group()),
        Some(0),
        "Loading… shows"
    );
    read(&shell, id, cx);
    let group = groups(&shell, id, cx)[0].clone();
    assert_eq!(group.loaded.len(), 3 * NEIGHBOUR_PAGE);
    assert!(!group.stale);
    let unique: std::collections::HashSet<i64> = ids(&group.loaded).into_iter().collect();
    assert_eq!(unique.len(), group.loaded.len());
    assert_eq!(
        shell.read_with(cx, |s, _| s.inspector.get(id).unwrap().loading_group()),
        None
    );

    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

// ---- bounded live checks (issue #369) --------------------------------------

#[gpui::test]
fn live_rounds_share_a_limit_and_mark_deep_rows_out_of_date(cx: &mut TestAppContext) {
    use super::super::state::LIVE_RELOAD_ROWS;

    let (_dir, path) = hub_store();
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        write(
            &db,
            "MATCH (h:Hub) UNWIND range(501, 2000) AS i \
             CREATE (h)-[:LINKS]->(:Leaf {name: 'leaf ' + toString(i)})",
        );
        write(
            &db,
            "MATCH (h:Hub) UNWIND range(1, 300) AS i \
             CREATE (h)-[:M]->(:Leaf), (h)-[:N]->(:Leaf)",
        );
        db.checkpoint().unwrap();
    }
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let hub = nodes(&shell, id, cx)
        .into_iter()
        .find(|n| n.labels == ["Hub"])
        .unwrap();
    follow_live(&shell, id, hub.id, cx);

    // Load the same rows as 52 pages of Show more without advancing the
    // test clock through dozens of reads before the first live round.
    for (g, count) in [2000, 300, 300].into_iter().enumerate() {
        let rows = shell
            .read_with(cx, |s, _| {
                let group = &s.inspector.get(id).unwrap().groups()[g].group;
                let session = s.workspace().get(id).unwrap().session().unwrap();
                relatitor_core::inspect::reload_neighbours(
                    session,
                    hub.id,
                    group,
                    count,
                    RunOptions::default(),
                )
            })
            .wait()
            .unwrap();
        assert_eq!(rows.len(), count);
        shell.update(cx, |s, _| {
            s.inspector.get_mut(id).unwrap().groups[g].loaded = rows
        });
    }
    let before = groups(&shell, id, cx);
    assert_eq!(ids_named(&before[0].loaded, &["leaf 1900"]).len(), 1);
    let writer = relate::Database::open(path.to_str().unwrap()).unwrap();
    write(
        &writer,
        "MATCH (:Hub)-[r:LINKS]->(:Leaf {name: 'leaf 1900'}) DELETE r \
         WITH count(*) AS gone MATCH (h:Hub) CREATE (h)-[:LINKS]->(:Leaf {name: 'new'})",
    );
    // Wait for this reader to see the replacement. Its count and first page
    // are unchanged.
    let started = Instant::now();
    while query(
        &shell,
        id,
        "MATCH (l:Leaf {name: 'new'}) RETURN l LIMIT 1",
        cx,
    )
    .is_empty()
    {
        assert!(started.elapsed() < PATIENCE);
        std::thread::sleep(Duration::from_millis(20));
    }

    // Only one of the two smaller groups fits. The next round retries the
    // stale one first and still cannot reread all 2,000 rows.
    for (choice, skipped) in [(ThemeChoice::Dark, 2), (ThemeChoice::Light, 1)] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.executor().advance_clock(LIVE_REFRESH);
        cx.run_until_parked();
        read(&shell, id, cx);
        shell.read_with(cx, |s, _| {
            let state = s.inspector.get(id).unwrap();
            let groups = state.groups();
            assert_eq!(LIVE_RELOAD_ROWS - state.reload_left(), 300);
            assert_eq!(groups[0].group.count, 2000);
            assert_eq!(groups[0].loaded, before[0].loaded);
            assert!(groups[0].stale);
            assert!(groups[skipped].stale);
            assert!(!groups[3 - skipped].stale);
        });
        redraw(&shell, cx);
        assert!(drawn("inspector-stale-0".into(), cx));
    }

    // Even a fully loaded group with no Show more row can be refreshed.
    // Stop the test clock from starting a third live round as we wait for
    // this explicit read of all 2,000 rows to finish.
    shell.update(cx, |s, _| s.inspector.get_mut(id).unwrap().refresh = None);
    for _ in 0..2 {
        shell.update(cx, |s, cx| s.inspector_toggle_group(id, 0, cx));
    }
    read(&shell, id, cx);
    let after = groups(&shell, id, cx);
    assert!(after[0].open);
    assert!(!after[0].stale);
    assert_eq!(after[0].loaded.len(), 2000);
    assert!(ids_named(&after[0].loaded, &["leaf 1900"]).is_empty());
    assert_eq!(ids_named(&after[0].loaded, &["new"]).len(), 1);
    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}

#[gpui::test]
fn a_live_store_updates_the_rows_and_what_copy_copies(cx: &mut TestAppContext) {
    let (_dir, path) = people_store();
    let (shell, cx) = open_shell(cx);
    let id = open(&shell, &path, cx);
    let rows = query(&shell, id, "MATCH (a:Person {id: 1}) RETURN a LIMIT 1", cx);
    let Value::Node(ada) = &rows[0][0] else {
        panic!("a node");
    };
    follow_live(&shell, id, ada.id, cx);
    redraw(&shell, cx);
    click("inspector-copy-value-name".into(), cx);
    assert_eq!(clipboard(cx), "Ada");

    let writer = relate::Database::open(path.to_str().expect("UTF-8")).expect("open the writer");
    write(&writer, "MATCH (p:Person {id: 1}) SET p.name = 'Grace'");
    refreshed_until(&shell, id, cx, "the new name", |d| {
        property(d, "name") == Some(Value::String("Grace".into()))
    });
    // The rows hold the new value.
    let shown = shell.read_with(cx, |s, _| {
        cell_pairs(&s.inspector.get(id).expect("an inspector").cells)
    });
    assert!(
        shown.contains(&("name".to_owned(), Value::String("Grace".into()))),
        "{shown:?}"
    );
    // Copy copies the value as it is when clicked: before the panel is drawn
    // again, and after.
    clear_clipboard(cx, "");
    shell.update(cx, |s, cx| s.inspector_copy_property(id, "name", cx));
    assert_eq!(clipboard(cx), "Grace");
    redraw(&shell, cx);
    clear_clipboard(cx, "");
    click("inspector-copy-value-name".into(), cx);
    assert_eq!(clipboard(cx), "Grace");

    // A relationship's property rows copy on the click too.
    let rows = query(&shell, id, "MATCH ()-[k:KNOWS]->() RETURN k LIMIT 1", cx);
    let Value::Relationship(knows) = &rows[0][0] else {
        panic!("a relationship");
    };
    select(
        &shell,
        id,
        Some(Selected::Relationship(knows.id.to_string())),
        cx,
    );
    read(&shell, id, cx);
    let since = |cx: &mut VisualTestContext| {
        shell.read_with(cx, |s, _| {
            let cells = s.inspector.get(id).unwrap().cells.cells();
            assert_eq!(cells[0].key.as_ref(), "since");
            cells[0].value.clone()
        })
    };
    let before = since(cx);
    assert_eq!(*before, Value::Integer(2020));
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        redraw(&shell, cx);
        assert!(Rc::ptr_eq(&before, &since(cx)));
        clear_clipboard(cx, "");
        click("inspector-copy-value-since".into(), cx);
        assert_eq!(clipboard(cx), cell_text(&before));
    }

    // An unchanged live read keeps the cell. A changed read replaces it.
    cx.executor().advance_clock(LIVE_REFRESH);
    cx.run_until_parked();
    read(&shell, id, cx);
    assert!(Rc::ptr_eq(&before, &since(cx)));
    write(&writer, "MATCH ()-[k:KNOWS]->() SET k.since = 2021");
    refreshed_until(&shell, id, cx, "the new year", |d| {
        property(d, "since") == Some(Value::Integer(2021))
    });
    let after = since(cx);
    assert!(!Rc::ptr_eq(&before, &after));
    assert_eq!(*after, Value::Integer(2021));
    redraw(&shell, cx);
    clear_clipboard(cx, "");
    click("inspector-copy-value-since".into(), cx);
    assert_eq!(clipboard(cx), cell_text(&after));

    // The writer goes before the reader.
    drop(writer);
    shell.update(cx, |s, cx| s.close_database(id, cx));
    cx.run_until_parked();
}
