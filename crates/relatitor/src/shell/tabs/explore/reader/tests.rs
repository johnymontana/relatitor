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
        let text = v.results[0].result.as_ref().unwrap().as_ref().unwrap();
        assert!(text.contains("mill") && text.contains("river"));
    });
    // #580: changing modes and navigating must never display a previous
    // chunk's extraction. Test rapid turns before the older read finishes.
    click("reader-by-text", cx);
    shell.update(cx, |s, cx| {
        assert_eq!(s.reader(id).unwrap().comparing, Some(MatchBy::Text));
        s.reader_step(1, cx);
        let old = s.reader(id).unwrap().results[0]
            .job
            .as_ref()
            .unwrap()
            .token
            .clone();
        s.reader_step(-1, cx);
        assert!(old.is_cancelled());
        assert!(s.reader(id).unwrap().results[0].result.is_none());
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
            assert_eq!(v.comparing, Some(MatchBy::Text));
            let text = v.results[0].result.as_ref().unwrap().as_ref().unwrap();
            assert!(text.contains(&format!("Chunk {position} ·")), "{text}");
        });
    }
    shell.update(cx, |s, cx| {
        s.reader_mut(id).unwrap().stop_comparison();
        s.reader_step(1, cx);
        let v = s.reader(id).unwrap();
        assert!(v.comparing.is_none() && v.results.is_empty());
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
            assert_eq!(db.selected_elements().items(), &[Selected::Node(kept)]);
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
