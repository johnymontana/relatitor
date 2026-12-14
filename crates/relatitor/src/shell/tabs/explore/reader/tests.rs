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
