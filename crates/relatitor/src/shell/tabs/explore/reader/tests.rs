//! Reader via the real type profile, editor, session and edit stage.
use super::super::tests::{click, copy_of, drawn, open_explore, open_shell, settle};
use super::*;
use gpui::TestAppContext;
use relatitor_core::{
    edit::Change,
    query::history::store_identity,
    settings::{SettingsStore, ThemeChoice},
    shell::DatabaseRef,
};

#[gpui::test]
fn reader_dark(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Dark, cx);
}
#[gpui::test]
fn reader_light(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Light, cx);
}

fn exercise(theme: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_one, path, settings)) = copy_of("document") else {
        return;
    };
    let Some((_two, other, _)) = copy_of("document") else {
        return;
    };
    let store = SettingsStore::at(&settings);
    let key = store_identity(&DatabaseRef::from_path(&path));
    let (shell, cx) = open_shell(theme, Some(store.clone()), cx);
    open_explore(&shell, &other, cx);
    let id = open_explore(&shell, &path, cx);
    settle(&shell, cx, "preferences", |s, _| {
        matches!(
            s.workspace().get(id).unwrap().preferences(),
            PreferencesState::Loaded(_)
        )
    });
    let ready = |s: &Shell, _: &gpui::App| s.reader(id).is_some_and(Reader::settled);
    assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Reader, cx)));
    settle(&shell, cx, "Reader load", ready);
    shell.read_with(cx, |s, _| {
        let v = s.reader(id).unwrap();
        assert!(v.error.is_none(), "{:?}", v.error);
        let (source, c) = v.page().unwrap();
        assert_eq!(source.chunks.len(), 10);
        assert_eq!(source.title, "Notes on a river survey");
        assert_eq!(c.name(c.entities[0].id), Some("north bridge"));
    });
    for selector in [
        "reader-lens",
        "reader-text",
        "reader-inspector",
        "reader-chunk-9",
        "reader-entity-0",
    ] {
        assert!(drawn(selector, cx), "{selector}");
    }
    assert!(drawn("reader-chunk-total", cx));
    for (title, first, third) in [
        (
            "reader-position-title",
            "reader-position-0",
            "reader-position-2",
        ),
        (
            "reader-entities-title",
            "reader-entities-0",
            "reader-entities-2",
        ),
        ("reader-cosine-title", "reader-cosine-0", "reader-cosine-2"),
    ] {
        let heading = cx.debug_bounds(title).unwrap();
        for selector in [first, third] {
            let value = cx.debug_bounds(selector).unwrap();
            assert_eq!(heading.left(), value.left());
            assert_eq!(heading.right(), value.right());
        }
    }
    click("reader-entity-0", cx);
    assert!(!drawn("reader-unlink", cx));
    click("reader-next", cx);
    assert!(drawn("reader-unmatched", cx));
    assert_eq!(
        shell.read_with(cx, |s, _| s.reader(id).unwrap().page().unwrap().1.position),
        1
    );
    click("reader-previous", cx);
    assert!(!drawn("reader-unmatched", cx));
    click("reader-chunk-2", cx);
    click("reader-compare", cx);
    settle(&shell, cx, "another run", ready);
    assert!(drawn("reader-run-0", cx));
    shell.read_with(cx, |s, _| {
        let v = s.reader(id).unwrap();
        let ComparisonState::Matched(matched) = &v.comparison.as_ref().unwrap().results[0].state
        else {
            panic!("expected match")
        };
        assert_eq!(
            matched.extraction.located,
            ["mill (Place)", "river (Waterway)"]
        );
    });
    // #580: changing modes and navigating must never display a previous
    // chunk's extraction. Test rapid turns before the older read finishes.
    click("reader-by-text", cx);
    shell.update(cx, |s, cx| {
        assert_eq!(
            s.reader(id).unwrap().comparison.as_ref().unwrap().by,
            MatchBy::Text
        );
        s.reader_step(1, cx);
        let ComparisonState::Reading { _job: job } =
            &s.reader(id).unwrap().comparison.as_ref().unwrap().results[0].state
        else {
            panic!("expected read")
        };
        let old = job.token.clone();
        s.reader_step(-1, cx);
        assert!(old.is_cancelled());
        assert!(matches!(
            s.reader(id).unwrap().comparison.as_ref().unwrap().results[0].state,
            ComparisonState::Reading { .. }
        ));
    });
    for (control, position) in [
        ("reader-next", 3),
        ("reader-previous", 2),
        ("reader-chunk-1", 1),
    ] {
        click(control, cx);
        settle(&shell, cx, "comparison after navigation", ready);
        shell.read_with(cx, |s, _| {
            let v = s.reader(id).unwrap();
            assert_eq!(v.comparison.as_ref().unwrap().by, MatchBy::Text);
            let ComparisonState::Matched(matched) =
                &v.comparison.as_ref().unwrap().results[0].state
            else {
                panic!("expected match")
            };
            assert_eq!(matched.extraction.position, position);
        });
    }
    shell.update(cx, |s, cx| {
        s.reader_mut(id).unwrap().stop_comparison();
        s.reader_step(1, cx);
        let v = s.reader(id).unwrap();
        assert!(v.comparison.is_none());
    });
    click("reader-mapping", cx);
    assert!(drawn("reader-editor", cx));
    click("reader-save", cx);
    settle(&shell, cx, "declared mapping", ready);
    store.flush().unwrap();
    assert_eq!(
        store
            .load_database(&key)
            .unwrap()
            .document_mapping
            .unwrap()
            .next_chunk,
        "NEXT_CHUNK"
    );
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    settle(&shell, cx, "editing", |s, _| {
        s.edits.stage(id).is_some() && s.explore_profile_settled(id)
    });
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Reader, cx)));
    settle(&shell, cx, "reader in Edit mode", ready);
    click("reader-chunk-2", cx);
    click("reader-entity-0", cx);
    click("reader-unlink", cx);
    assert!(drawn("reader-notice", cx));
    let pending = shell.read_with(cx, |s, _| {
        let stage = s.edits.stage(id).unwrap();
        assert_eq!(stage.len(), 1);
        assert!(matches!(
            stage.changes().next(),
            Some(Change::DeleteRelationship { .. })
        ));
        let session = s.workspace().get(id).unwrap().session().unwrap();
        reader::load(
            session,
            mapping(s, id).unwrap(),
            None,
            RunOptions::background(),
        )
    });
    let same = pending.wait().unwrap();
    assert_eq!(same.documents[0].chunks[2].entities.len(), 2);
    shell.update(cx, |s, cx| {
        s.edits.stage_mut(id).unwrap().undo();
        cx.notify();
    });
    cx.run_until_parked();
    click("reader-entity-0", cx);
    click("reader-merge", cx);
    click("reader-target-0", cx);
    settle(&shell, cx, "merge staged", ready);
    shell.read_with(cx, |s, _| {
        let stage = s.edits.stage(id).unwrap();
        assert!(
            stage
                .changes()
                .any(|c| matches!(c, Change::DeleteNode { detach: false, .. }))
        );
        assert!(stage.checkpoint_by_default());
    });
}

#[gpui::test]
fn discarding_off_query_retires_the_preview_before_a_reader_merge(cx: &mut TestAppContext) {
    use relatitor_core::{
        edit::{ElementId, canvas::graph_id},
        graph::Selection,
        query::RunKind,
        shell::Selected,
    };

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path, _)) = copy_of("document") else {
            return;
        };
        let mut app = cx.clone();
        let (shell, cx) = open_shell(theme, None, &mut app);
        let id = open_explore(&shell, &path, cx);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        settle(&shell, cx, "writer profile", |s, _| {
            s.explore
                .get(id)
                .and_then(|tab| tab.key)
                .is_some_and(|key| key.kind == relatitor_core::session::SessionKind::Writer)
                && s.explore_profile_settled(id)
        });
        shell.update(cx, |s, cx| {
            s.open_in_query(
                id,
                "MATCH (n) RETURN n LIMIT 100".into(),
                Default::default(),
                cx,
            );
        });
        cx.run_until_parked();
        shell.update(cx, |s, cx| s.run_query(id, RunKind::Run, cx));
        settle(&shell, cx, "Query graph", |s, cx| {
            !s.query.get(id).unwrap().is_busy(cx)
        });
        let (old, revision, kept) = shell.update(cx, |s, cx| {
            let graph = s
                .workspace()
                .get(id)
                .unwrap()
                .graph(DatabaseTab::Query)
                .unwrap();
            assert_eq!(graph.nodes().len(), 17);
            let kept = graph.nodes()[0].id.clone();
            let start = ElementId::Stored(kept.parse().unwrap());
            let end = ElementId::Stored(graph.nodes()[1].id.parse().unwrap());
            let stage = s.edits.stage_mut(id).unwrap();
            let edge =
                stage.create_relationship(start, end, "DISCARDED".into(), Default::default());
            cx.notify();
            (graph_id(edge), stage.revision(), kept)
        });
        cx.run_until_parked();
        shell.update(cx, |s, cx| {
            s.record_page_selection(
                id,
                DatabaseTab::Query,
                Selection {
                    nodes: vec![kept.clone()],
                    relationships: vec![old.clone()],
                },
                cx,
            );
            assert!(s.workspace().get(id).unwrap().selected_elements().is_many());
            s.select_tab(DatabaseTab::Explore, cx);
            assert!(s.select_lens(id, Lens::Reader, cx));
        });
        let ready = |s: &Shell, _: &gpui::App| s.reader(id).is_some_and(Reader::settled);
        settle(&shell, cx, "Reader", ready);
        click("reader-entity-0", cx);
        assert!(drawn("reader-unlink", cx));
        click("review-open", cx);
        click("review-discard", cx);
        click("review-discard-confirm", cx);
        shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            assert!(
                db.graph(DatabaseTab::Query)
                    .unwrap()
                    .relationship(&old)
                    .is_none(),
                "discard left a pending edge in the hidden Query graph"
            );
            assert_eq!(
                db.selected_elements().items(),
                &[Selected::Node(kept.into())]
            );
            assert!(!s.edits.stage(id).unwrap().can_undo());
        });
        assert!(!drawn("reader-unlink", cx));

        // A merge stages a group of replacement edges in one revision,
        // without rendering Query between the discard and that revision.
        click("reader-entity-0", cx);
        click("reader-merge", cx);
        click("reader-target-0", cx);
        settle(&shell, cx, "merge staged", ready);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        cx.run_until_parked();
        shell.read_with(cx, |s, _| {
            let stage = s.edits.stage(id).unwrap();
            assert!(stage.revision() > revision);
            let graph = s
                .workspace()
                .get(id)
                .unwrap()
                .graph(DatabaseTab::Query)
                .unwrap();
            assert!(graph.relationship(&old).is_none());
            assert!(!graph.relationships().is_empty());
            for edge in graph.relationships() {
                assert_eq!(edge.rel_type, "FROM_CHUNK");
            }
        });
    }
}

#[gpui::test]
fn mapping_is_reachable_when_detection_did_not_offer_the_lens(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("basic") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    assert!(!shell.update(cx, |s, cx| s.select_lens(id, Lens::Reader, cx)));
    click("reader-mapping", cx);
    let fields = shell.read_with(cx, |s, _| {
        s.reader(id)
            .unwrap()
            .editor
            .as_ref()
            .unwrap()
            .fields
            .clone()
    });
    for (entry, value) in fields
        .iter()
        .zip(["Company", "Person", "WORKS_AT", "NEXT", "MENTIONS"])
    {
        entry.update(cx, |e, cx| e.set_text(value, cx));
    }
    cx.run_until_parked();
    click("reader-save", cx);
    settle(&shell, cx, "reader declared", |s, _| {
        s.reader(id).is_some_and(Reader::settled)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().lens),
        Lens::Reader
    );
}

#[test]
fn chunk_total_uses_singular_and_groups_thousands() {
    assert_eq!(view::chunk_total(1), "1 chunk");
    assert_eq!(view::chunk_total(1200), "1,200 chunks");
}

#[gpui::test]
fn reader_pending(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use gpui::{VisualTestContext, px, size};
    use relatitor_core::session::SessionKind;

    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_one, path, _)) = copy_of("document.rl") else {
            return;
        };
        let Some((_two, other, _)) = copy_of("document.rl") else {
            return;
        };
        // A homonym on the intervening chunk has its own node id.
        {
            let db = relate::Database::open(path.to_str().unwrap()).unwrap();
            db.connect().unwrap().query("MATCH (c:Chunk {index:3}) CREATE (:Entity {name:'mill',type:'Place'})-[:FROM_CHUNK]->(c)").unwrap();
            db.checkpoint().unwrap();
        }
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        open_explore(&shell, &other, cx);
        let id = open_explore(&shell, &path, cx);
        let ready = |s: &Shell, _: &gpui::App| s.reader(id).is_some_and(Reader::settled);
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Reader, cx)));
        settle(&shell, cx, "Reader", ready);
        click("reader-chunk-2", cx);
        click("reader-by-text", cx);
        settle(&shell, cx, "comparison", ready);
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        settle(&shell, cx, "writer Reader", |s, cx| {
            ready(s, cx)
                && s.reader(id).unwrap().request.as_ref().unwrap().key.kind == SessionKind::Writer
        });
        assert!(tree(cx).contains("By text, active"));
        let stage_rename = |cx: &mut VisualTestContext| {
            assert_eq!(focused_label(cx), "Entity name");
            press(
                if cfg!(target_os = "macos") {
                    "cmd-a"
                } else {
                    "ctrl-a"
                },
                cx,
            );
            cx.simulate_input("Old Mill");
            press("tab", cx);
            assert_eq!(focused_label(cx), "Stage rename");
            press("enter", cx);
            settle(&shell, cx, "validation", |s, _| {
                s.edits.validation(id).is_some()
            });
        };
        click("reader-by-text", cx);
        press("tab tab", cx);
        assert!(focused_label(cx).starts_with("Correct mill · Place"));
        press("enter", cx);
        stage_rename(cx);
        let check_pending = |cx: &mut VisualTestContext| {
            let labels = tree(cx);
            assert!(labels.contains("Review mill → Old Mill · Pending"));
            assert!(labels.contains("Stored baseline · document.rl · Located · mill (Place)"));
            assert!(!labels.contains("Added · Old Mill"));
            assert!(cx.debug_bounds("reader-pending-0").unwrap().bottom() < px(780.));
            assert!(drawn("reader-chunk-pending-2", cx));
            assert!(drawn("reader-chunk-pending-4", cx));
            assert!(!drawn("reader-chunk-pending-3", cx));
            shell.read_with(cx, |s, _| {
                let chunk = s.reader(id).unwrap().page().unwrap().1;
                assert!(chunk.text.contains("the mill") && !chunk.text.contains("Old Mill"));
                assert_eq!(chunk.entities[0].name, "mill");
            });
        };
        check_pending(cx);
        click("reader-next", cx);
        settle(&shell, cx, "homonym", ready);
        assert!(tree(cx).contains("Correct mill · Place"));
        assert!(!tree(cx).contains("Correct Old Mill"));
        press("shift-tab enter", cx);
        settle(&shell, cx, "previous", ready);
        check_pending(cx);
        press("tab tab enter", cx);
        settle(&shell, cx, "by position", ready);
        assert!(tree(cx).contains("By position, active"));
        check_pending(cx);
        click("reader-chunk-4", cx);
        settle(&shell, cx, "second mention", ready);
        check_pending(cx);
        click("reader-entity-0", cx);
        shell.read_with(cx, |s, cx| {
            assert_eq!(
                s.reader(id)
                    .unwrap()
                    .edit
                    .as_ref()
                    .unwrap()
                    .name
                    .read(cx)
                    .text(),
                "Old Mill"
            )
        });
        assert!(!drawn("reader-merge", cx));
        cx.dispatch_action(MergeEntities);
        cx.run_until_parked();
        assert!(!drawn("reader-target-0", cx));
        press("tab tab tab tab", cx);
        assert!(focused_label(cx).starts_with("Review mill → Old Mill"));
        press("space", cx);
        assert!(drawn("review-close", cx));
        press("escape", cx);
        assert!(focused_label(cx).starts_with("Review mill → Old Mill"));
        click("review-undo", cx);
        assert!(!drawn("reader-rename", cx) && !drawn("reader-pending-0", cx));
        assert!(!drawn("reader-chunk-pending-2", cx));
        click("review-redo", cx);
        check_pending(cx);
        click("review-open", cx);
        click("review-discard", cx);
        click("review-discard-confirm", cx);
        assert!(!drawn("reader-chunk-pending-4", cx));
        assert!(tree(cx).contains("Correct mill · Place"));
        click("reader-entity-0", cx);
        click("reader-unlink", cx);
        assert!(tree(cx).contains("Pending · Link removal"));
        assert!(!drawn("reader-chunk-pending-2", cx));
        click("reader-entity-0", cx);
        assert!(!drawn("reader-rename", cx));
        click("review-undo", cx);
        click("reader-entity-0", cx);
        click("reader-merge", cx);
        click("reader-target-0", cx);
        settle(&shell, cx, "merge", ready);
        assert!(tree(cx).contains("Pending · Entity deletion"));
        click("reader-entity-1", cx);
        click("reader-merge", cx);
        assert!(drawn("reader-target-0", cx));
        shell.update(cx, |s, cx| {
            let doc = s.reader(id).unwrap().page().unwrap().0;
            let blocked = doc
                .chunks
                .iter()
                .flat_map(|c| &c.entities)
                .find(|e| e.name == "ferry landing")
                .unwrap()
                .id;
            s.correct_reader(Correction::Merge(blocked), cx);
            assert!(s.reader(id).unwrap().merging.is_none());
        });
        assert!(!tree(cx).contains("ferry landing · #"));
        click("reader-chunk-5", cx);
        settle(&shell, cx, "merge survivor", ready);
        assert!(tree(cx).contains("Review ferry landing · Pending · Links changing"));
        click("reader-entity-0", cx);
        assert!(!drawn("reader-unlink", cx));
        click("review-undo", cx);
        click("reader-chunk-2", cx);
        settle(&shell, cx, "back to the mill", ready);
        click("reader-entity-0", cx);
        stage_rename(cx);
        click("review-open", cx);
        click("review-commit", cx);
        settle(&shell, cx, "committed Reader", |s, cx| {
            s.edits.stage(id).unwrap().is_empty() && ready(s, cx)
        });
        shell.read_with(cx, |s, _| {
            let doc = s.reader(id).unwrap().page().unwrap().0;
            for pos in [2, 4] {
                let chunk = &doc.chunks[pos];
                assert!(chunk.entities.iter().any(|e| e.name == "Old Mill"));
                assert!(chunk.text.contains("the mill"));
            }
            assert!(doc.chunks[3].entities.iter().any(|e| e.name == "mill"));
        });
        assert!(!drawn("reader-chunk-pending-2", cx));
        assert!(!drawn("reader-chunk-pending-4", cx));
        for chunk in ["reader-chunk-2", "reader-chunk-4"] {
            click(chunk, cx);
            assert!(tree(cx).contains("Correct Old Mill · Place"));
            assert!(!drawn("reader-pending-0", cx));
        }
    }
}

#[gpui::test]
fn reader_comparison(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use gpui::{VisualTestContext, px, size};

    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_one, path, _)) = copy_of("document.rl") else {
            return;
        };
        let Some((_two, other, _)) = copy_of("document.rl") else {
            return;
        };
        let Some((_unrelated, basic, _)) = copy_of("basic.rl") else {
            return;
        };
        let Some((_extra, typed, _)) = copy_of("typed.rl") else {
            return;
        };
        // Chunk 1 stays identical. Chunk 2 has both endpoints of the added relationship.
        {
            let db = relate::Database::open(other.to_str().unwrap()).unwrap();
            db.connect().unwrap().query("MATCH (a:Entity {name:'mill'}), (b:Entity {name:'river'}) CREATE (a)-[:NEAR]->(b)").unwrap();
            db.connect().unwrap().query("MATCH (a:Entity {name:'mill'})-[:FROM_CHUNK]->(c:Chunk) CREATE (a)-[:MENTIONED_IN]->(c)").unwrap();
            db.checkpoint().unwrap();
        }
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        for store in [&basic, &typed] {
            open_explore(&shell, store, cx);
        }
        let destination = open_explore(&shell, &other, cx);
        let id = open_explore(&shell, &path, cx);
        let ready = |s: &Shell, _: &gpui::App| s.reader(id).is_some_and(Reader::settled);
        assert!(shell.update(cx, |s, cx| s.select_lens(id, Lens::Reader, cx)));
        settle(&shell, cx, "Reader", ready);
        click("reader-next", cx);
        press("tab", cx);
        assert_eq!(focused_label(cx), "By position");
        press("enter", cx);
        settle(&shell, cx, "position", ready);
        let counts = "Chunk 1 · 1 entity · 0 located · 1 unlocated · 0 mentions · 0 relationships";
        assert_eq!(tree(cx).matches(counts).count(), 2);
        press("shift-tab enter", cx);
        settle(&shell, cx, "next position", ready);
        assert!(tree(cx).contains("By position, active"));
        assert!(tree(cx).contains("Chunk 2 · 2 entities · 2 located"));
        press("shift-tab enter", cx);
        settle(&shell, cx, "previous position", ready);
        press("tab tab tab enter", cx);
        settle(&shell, cx, "text", ready);
        assert_eq!(focused_label(cx), "By text, active");
        assert_eq!(tree(cx).matches(counts).count(), 2);
        assert!(!tree(cx).contains("No Reader mapping. Configure it in Explore."));
        let run = cx.debug_bounds("reader-run-2").unwrap();
        let stores = cx.debug_bounds("reader-unmatched-stores").unwrap();
        assert!(run.bottom() <= stores.top() && stores.bottom() < px(780.));
        press("tab tab", cx);
        assert_eq!(
            focused_label(cx),
            "Current · document.rl · Unlocated · river (Waterway)"
        );
        press("tab", cx);
        assert_eq!(
            focused_label(cx),
            "document.rl · Unlocated · river (Waterway)"
        );
        press("tab", cx);
        assert_eq!(focused_label(cx), "Show 2 unmatched stores");
        press("space", cx);
        assert_eq!(
            tree(cx)
                .matches("No Reader mapping. Configure it in Explore.")
                .count(),
            2
        );
        press("tab", cx);
        assert_eq!(
            focused_label(cx),
            "basic.rl · No Reader mapping. Configure it in Explore."
        );
        press("shift-tab enter", cx);
        for _ in 0..6 {
            press("shift-tab", cx);
        }
        assert_eq!(focused_label(cx), "Next");
        press("enter", cx);
        settle(&shell, cx, "next text", ready);
        assert!(tree(cx).contains("By text, active"));
        assert!(tree(cx).contains("2 mentions · 1 relationship"));
        for _ in 0..8 {
            press("tab", cx);
        }
        assert!(cx.debug_bounds("reader-run-2").unwrap().bottom() < px(780.));
        assert_eq!(
            focused_label(cx),
            "document.rl · Relationship · mill (Place) — NEAR → river (Waterway)"
        );
        press("tab", cx);
        assert_eq!(
            focused_label(cx),
            "document.rl · Added · mill (Place) — NEAR → river (Waterway)"
        );
        shell.update(cx, |s, cx| {
            s.compare_reader(MatchBy::Text, cx);
            let reader = s.reader_mut(id).unwrap();
            let active = reader.comparison.as_mut().unwrap();
            active.show_unmatched = true;
            let ComparisonState::Reading { _job: job } = &active.results[2].state else {
                panic!("expected read")
            };
            let old = job.token.clone();
            reader.stop_comparison();
            assert!(old.is_cancelled());
            let mut custom = mapping(s, destination).unwrap();
            custom.chunk_to_entity = "MENTIONED_IN".into();
            s.change_preferences(
                destination,
                |prefs| prefs.document_mapping = Some(custom),
                cx,
            );
            assert_ne!(mapping(s, id), mapping(s, destination));
            s.compare_reader(MatchBy::Text, cx);
        });
        settle(
            &shell,
            cx,
            "restart with a different destination mapping",
            ready,
        );
        shell.read_with(cx, |s, _| {
            let active = s.reader(id).unwrap().comparison.as_ref().unwrap();
            assert!(!active.show_unmatched);
            let ComparisonState::Matched(m) = &active.results[2].state else {
                panic!("expected destination match")
            };
            assert_eq!(m.extraction.located, ["mill (Place)"]);
        });
    }
}
