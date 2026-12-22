use super::*;

// The Nodes group (issue #53).

/// A statement that runs until it is stopped, to hold the session's thread
/// while a search waits behind it: the same as in the query runner's tests.
const ENDLESS: &str = "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n";

/// Opens the fixture file `name` and waits until its catalog is loaded.
fn open_loaded<'a>(
    name: &str,
    cx: &'a mut TestAppContext,
) -> Option<(
    TempFolder,
    Entity<Shell>,
    &'a mut VisualTestContext,
    DatabaseId,
)> {
    let (dir, path) = fixture_copy(name)?;
    let (shell, cx) = open_shell(cx);
    let id = open_store(&shell, &path, cx);
    settle(&shell, cx, "the catalog loads", move |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.catalog().is_loaded())
    });
    Some((dir, shell, cx, id))
}

/// Holds database `id`'s session with a statement that runs until cancelled.
fn block_session(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> relatitor_core::session::Pending<relatitor_core::result::ResultSet> {
    let blocker = shell.read_with(cx, |s, _| {
        let session = s.workspace().get(id).and_then(|db| db.session()).unwrap();
        let options = relatitor_core::session::RunOptions {
            timeout: Some(Duration::from_secs(60)),
            safe_mode: None,
            ..Default::default()
        };
        session.run(ENDLESS, relatitor_core::session::Params::new(), options)
    });
    // Let the session's thread take it up.
    std::thread::sleep(Duration::from_millis(50));
    blocker
}

fn node_search_settled(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| shell.read(cx).palette().node_search().is_settled(cx))
}

fn runner_busy(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> bool {
    cx.update(|_, cx| {
        shell
            .read(cx)
            .palette()
            .node_search()
            .runner()
            .is_some_and(|runner| runner.read(cx).is_busy())
    })
}

fn started(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> usize {
    shell.read_with(cx, |s, _| s.palette().node_search().started())
}

fn node_rows(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<NodeRow> {
    shell.read_with(cx, |s, _| s.palette().node_rows().to_vec())
}

/// The row index, past the listed entries, of the first node row that
/// `find` accepts.
fn node_row_index(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    find: impl Fn(&NodeRow) -> bool,
) -> Option<usize> {
    shell.read_with(cx, |s, _| {
        let at = s.palette().node_rows().iter().position(find)?;
        Some(s.palette().listed().len() + at)
    })
}

/// Types `text` one character at a time, without moving the clock.
fn type_quickly(text: &str, cx: &mut VisualTestContext) {
    for c in text.chars() {
        cx.simulate_input(&c.to_string());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn typing_fast_arms_one_timer_and_the_fallback_shows_its_notice(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("basic.rl", cx) else {
        return;
    };
    press(CMD_K, cx);
    type_quickly("lisb", cx);
    assert!(shell.read_with(cx, |s, _| s.palette().node_search().is_armed()));
    assert_eq!(started(&shell, cx), 0, "typing starts no search");
    cx.executor()
        .advance_clock(SEARCH_DEBOUNCE - Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(started(&shell, cx), 0, "not before the wait is over");
    cx.executor().advance_clock(Duration::from_millis(2));
    cx.run_until_parked();
    assert_eq!(started(&shell, cx), 1, "one search for the last text");
    settle(&shell, cx, "the search ends", |s, cx| {
        s.palette().node_search().is_settled(cx)
    });
    assert_eq!(started(&shell, cx), 1);
    let outcome = shell.read_with(cx, |s, _| s.palette().node_search().outcome().cloned());
    let outcome = outcome.expect("an outcome");
    assert!(outcome.fallback, "basic has no fulltext index");
    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(outcome.hits[0].caption, "Lisbon");

    // The group: its heading, the fallback notice, the label, the hit, the
    // pin row.
    let rows = node_rows(&shell, cx);
    assert_eq!(rows[0], NodeRow::Heading { searching: false });
    assert!(
        rows.iter().any(|row| matches!(
            row,
            NodeRow::Notice { warning: true, text } if text == FALLBACK_NOTICE
        )),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| matches!(row, NodeRow::Label { label, .. } if label == "City"))
    );
    let pin = rows
        .iter()
        .find_map(|row| match row {
            NodeRow::Pin { filter, words, .. } => Some((filter.clone(), words.clone())),
            _ => None,
        })
        .expect("a pin row");
    assert_eq!(pin.0.property.as_deref(), Some("name"));
    assert_eq!(pin.0.index, None);
    assert_eq!(pin.1, "Filter Explore by ‘lisb’ on City");
    assert!(
        cx.debug_bounds("command-palette").is_some(),
        "the panel draws the group"
    );

    // Down reaches the hit, skipping the heading, the notice and the label.
    let hit_row =
        node_row_index(&shell, cx, |row| matches!(row, NodeRow::Hit { .. })).expect("a hit row");
    let listed = shell.read_with(cx, |s, _| s.palette().listed().len());
    for _ in 0..listed {
        press("down", cx);
    }
    assert_eq!(shell.read_with(cx, |s, _| s.palette().selected()), hit_row);

    // Choosing the hit selects the node and closes the palette.
    let node = outcome.hits[0].element_id();
    press("enter", cx);
    assert!(!is_open(&shell, cx));
    let selection = shell.read_with(cx, |s, _| {
        s.workspace().get(id).and_then(|db| db.selection().cloned())
    });
    assert_eq!(selection, Some(Selected::Node(node.into())));
    // It opens on the Explore tab's Graph lens, on the hit's label (#420).
    assert_eq!(
        shell.read_with(cx, |s, _| (
            s.route().tab(),
            s.explore_frame(id).map(|f| f.lens),
            s.explore_frame(id)
                .and_then(|f| f.filter())
                .map(|f| f.label.clone())
        )),
        (
            DatabaseTab::Explore,
            Some(relatitor_core::settings::Lens::Graph),
            Some("City".to_owned())
        )
    );
    assert_eq!(
        shell.read_with(cx, |s, _| s.palette().node_search().started()),
        0,
        "closing forgets the search"
    );
}

#[gpui::test]
fn more_typing_while_a_search_runs_never_starts_a_second(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("basic.rl", cx) else {
        return;
    };
    let blocker = block_session(&shell, id, cx);
    press(CMD_K, cx);
    type_quickly("lisb", cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    cx.run_until_parked();
    assert_eq!(started(&shell, cx), 1);
    assert!(
        runner_busy(&shell, cx),
        "the search waits behind the blocker"
    );
    assert!(
        node_rows(&shell, cx).contains(&NodeRow::Heading { searching: true }),
        "the group says it is searching"
    );

    // More text while it runs: the running search is stopped, and only the
    // newest text waits. No second search starts.
    for more in ["o", "n"] {
        type_quickly(more, cx);
        cx.executor().advance_clock(SEARCH_DEBOUNCE);
        cx.run_until_parked();
        assert_eq!(started(&shell, cx), 1, "never a second search");
        assert!(runner_busy(&shell, cx));
    }
    let pending = shell.read_with(cx, |s, _| {
        s.palette().node_search().pending().map(str::to_owned)
    });
    assert_eq!(pending.as_deref(), Some("lisbon"), "only the newest text");

    // The blocker ends; the stopped search ends; the pending one runs.
    blocker.cancel();
    settle(&shell, cx, "the pending search ends", |s, cx| {
        s.palette().node_search().is_settled(cx)
    });
    assert_eq!(started(&shell, cx), 2);
    let shown = shell.read_with(cx, |s, _| {
        s.palette().node_search().shown_for().map(str::to_owned)
    });
    assert_eq!(shown.as_deref(), Some("lisbon"));
    let items = shell.read_with(cx, |s, _| s.palette().node_items());
    assert_eq!(items.len(), 1);
    assert!(
        matches!(&items[0], PaletteItem::Node { db, label, .. } if *db == id && label == "City")
    );
}

#[gpui::test]
fn closing_the_palette_stops_the_search(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("basic.rl", cx) else {
        return;
    };
    let blocker = block_session(&shell, id, cx);
    press(CMD_K, cx);
    type_quickly("lisb", cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    cx.run_until_parked();
    let runner = shell
        .read_with(cx, |s, _| s.palette().node_search().runner().cloned())
        .expect("a runner");
    assert!(runner.read_with(cx, |r, _| r.is_busy()));

    press("escape", cx);
    assert!(!is_open(&shell, cx));
    assert!(
        shell.read_with(cx, |s, _| s.palette().node_search().runner().is_none()),
        "the palette lets go of its runner"
    );
    assert!(node_search_settled(&shell, cx));
    assert!(matches!(
        runner.read_with(cx, |r, _| r.state().clone()),
        crate::query_runner::RunState::Stopping { .. }
    ));
    blocker.cancel();
    let started_at = Instant::now();
    while runner.read_with(cx, |r, _| r.is_busy()) {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        assert!(started_at.elapsed() < PATIENCE, "the search did not stop");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        runner.read_with(cx, |r, _| r.state().clone()),
        crate::query_runner::RunState::Cancelled
    );
    // A text typed after closing searches nothing: the palette is closed.
    assert_eq!(started(&shell, cx), 0);
}

#[gpui::test]
fn the_vectors_fulltext_index_lists_hits_by_label_and_pins_a_filter(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_loaded("vectors.rl", cx) else {
        return;
    };
    press(CMD_K, cx);
    type_quickly("oceans", cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    settle(&shell, cx, "the search ends", |s, cx| {
        s.palette().node_search().is_settled(cx) && s.palette().node_search().outcome().is_some()
    });
    let outcome = shell
        .read_with(cx, |s, _| s.palette().node_search().outcome().cloned())
        .expect("an outcome");
    assert!(!outcome.fallback);
    assert_eq!(outcome.hits.len(), 6);
    assert!(outcome.hits.iter().all(|h| h.score.is_some()));
    let rows = node_rows(&shell, cx);
    assert!(
        !rows.iter().any(|row| matches!(row, NodeRow::Notice { .. })),
        "no fallback notice: {rows:?}"
    );
    assert_eq!(
        rows.iter()
            .filter(|row| matches!(row, NodeRow::Hit { .. }))
            .count(),
        6
    );

    // Pin the search as the Explore tab's text filter.
    let pin =
        node_row_index(&shell, cx, |row| matches!(row, NodeRow::Pin { .. })).expect("a pin row");
    shell.update_in(cx, |s, window, cx| s.choose_palette(Some(pin), window, cx));
    cx.run_until_parked();
    assert!(!is_open(&shell, cx));
    let (tab, filter) = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        (db.tab(), db.explore().frame.filter().cloned())
    });
    assert_eq!(tab, DatabaseTab::Explore);
    let filter = filter.expect("a filter");
    assert_eq!(filter.label, "Item");
    let text = filter.text.expect("a text match");
    assert_eq!(text.index.as_deref(), Some("item_text"));
    assert_eq!(text.text, relatitor_core::search::fulltext_query("oceans"));
}

/// Issue #453: the palette's pin row must drop an extra search hit even
/// while the Graph lens is hidden and cannot notice the label change.
#[gpui::test]
fn pinning_a_search_on_another_label_drops_the_hits_node(cx: &mut TestAppContext) {
    let Some((_dir, shell, cx, id)) = open_explore_at_root("lens.rl", cx) else {
        return;
    };
    let settled = |s: &Shell, cx: &gpui::App| s.explore_lens_settled(id, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    settle(&shell, cx, "the Member sample", settled);

    // Search for a fixture member outside the sample, whatever its order.
    let name = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        let graph = db.graph(DatabaseTab::Explore).unwrap();
        assert_eq!(graph.nodes().len(), 1_000);
        let shown: HashSet<_> = graph.nodes().iter().map(|n| n.caption.as_str()).collect();
        (0..2_000)
            .rev()
            .map(|i| format!("Member {i}"))
            .find(|name| !shown.contains(name.as_str()))
            .expect("a Member outside the sample")
    });
    press(CMD_K, cx);
    type_quickly(&name, cx);
    cx.executor().advance_clock(SEARCH_DEBOUNCE);
    settle(&shell, cx, "the Member search", |s, cx| {
        s.palette().node_search().is_settled(cx)
    });
    let hit = node_row_index(&shell, cx, |row| matches!(row, NodeRow::Hit { .. })).expect("a hit");
    shell.update_in(cx, |s, window, cx| s.choose_palette(Some(hit), window, cx));
    settle(&shell, cx, "the sample with the hit", settled);
    assert!(shell.read_with(cx, |s, _| s.explore_graph_added(id)));

    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Table, cx)));
    shell.update(cx, |s, cx| {
        let filter = relatitor_core::search::contains_match("Lisbon", "name");
        s.pin_search_filter(id, "City", filter, cx);
        let frame = s.explore_frame(id).unwrap();
        assert_eq!(frame.filter().unwrap().label, "City");
    });
    settle(&shell, cx, "the City page", settled);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Member", cx));
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Graph, cx)));
    settle(&shell, cx, "the plain Member sample", settled);
    shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        let graph = db.graph(DatabaseTab::Explore).unwrap();
        assert_eq!(graph.nodes().len(), 1_000);
        assert!(!s.explore_graph_added(id));
        assert!(graph.nodes().iter().all(|n| n.caption != name));
    });
}
