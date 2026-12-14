//! Headless, with the real indexed fixture and actual canvas events.
use super::super::tests::{click, copy_of, drawn, open_explore, open_shell, settle};
use super::*;
use gpui::{Modifiers, MouseButton, TestAppContext, point, px};
use relatitor_core::settings::ThemeChoice;

#[gpui::test]
fn vectors_dark(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Dark, cx);
}
#[gpui::test]
fn vectors_light(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Light, cx);
}

fn exercise(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path, _settings)) = copy_of("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(choice, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Item", cx);
        assert!(s.select_lens(id, Lens::Vectors, cx));
    });
    settle(&shell, cx, "projection read", |s, _| {
        s.vector_view(id).is_some_and(|v| v.settled())
    });
    let compiled = shell.update(cx, |s, cx| {
        let query = s.open_show_cypher(id, cx).unwrap().unwrap();
        s.close_explore_popover(id, cx);
        query
    });
    let at = shell.read_with(cx, |s, _| {
        let v = s.vector_view(id).unwrap();
        assert!(v.error.is_none(), "{:?}", v.error);
        let plot = v.plot.as_ref().unwrap();
        assert_eq!(plot.dots.len(), 19);
        assert_eq!(
            compiled,
            scatter::metadata(&Filter::label("Item"), &plot.projection, Some("group")).unwrap()
        );
        assert_eq!(plot.projection.property.name, "embedding");
        assert_eq!(v.colour.as_deref(), Some("group"));
        v.surface.at(plot, 0)
    });
    for selector in [
        "vectors-legend",
        "vectors-note",
        "vectors-plot",
        "vectors-inspector",
    ] {
        assert!(drawn(selector, cx), "{selector}");
    }
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    settle(&shell, cx, "neighbours", |s, cx| {
        s.vector_view(id).is_some_and(|v| v.settled())
            && s.inspector.get(id).is_some_and(|state| !state.is_busy(cx))
    });
    let (pending, hits) = shell.read_with(cx, |s, _| {
        let view = s.vector_view(id).unwrap();
        assert_eq!(view.selection.len(), 1);
        assert!(
            view.neighbours.error.is_none(),
            "{:?}",
            view.neighbours.error
        );
        let pending = similar::find_similar(
            s.workspace().get(id).unwrap().session().unwrap(),
            view.neighbours.request.as_ref().unwrap(),
            RunOptions::background(),
        );
        (pending, view.neighbours.hits.clone())
    });
    assert_eq!(pending.wait().unwrap(), hits);
    assert_eq!(hits.len(), 10);
    assert!(drawn("vectors-hit-0", cx));
    assert!(drawn("vectors-statement", cx));
    click("vectors-select-neighbours", cx);
    shell.read_with(cx, |s, _| {
        let v = s.vector_view(id).unwrap();
        assert_eq!(v.selection.len(), hits.len());
        assert!(v.neighbours.hits.is_empty());
    });
    click("vectors-colour", cx);
    let index = shell.read_with(cx, |s, _| {
        scatter::colours(super::super::state::profile(s, id).unwrap(), "Item")
            .iter()
            .position(|name| name == "id")
            .unwrap()
            + 1
    });
    let at = cx
        .debug_bounds(
            [
                "vectors-colour-0",
                "vectors-colour-1",
                "vectors-colour-2",
                "vectors-colour-3",
                "vectors-colour-4",
                "vectors-colour-5",
            ][index],
        )
        .unwrap()
        .center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
    settle(&shell, cx, "colour read", |s, _| {
        s.vector_view(id).is_some_and(|v| v.settled())
    });
    shell.read_with(cx, |s, _| {
        let v = s.vector_view(id).unwrap();
        let plot = v.plot.as_ref().unwrap();
        assert_eq!(v.selection.len(), hits.len());
        assert_eq!(v.colour.as_deref(), Some("id"));
        assert_eq!(plot.legend.len(), 6);
        assert_eq!(plot.legend[5].value, "Other");
        assert_eq!(plot.legend[5].count, 14);
    });
    assert!(drawn("vectors-group-8", cx));
    shell.update(cx, |s, cx| {
        let db = s.route.workspace_mut().get_mut(id).unwrap();
        db.select_many(SelectedElements::none());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.is_empty()));
    click("vectors-tool", cx);
    let b = cx.debug_bounds("vectors-plot").unwrap();
    let start = b.origin + point(px(2.), px(2.));
    let end = b.bottom_right() - point(px(2.), px(2.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(point(end.x, start.y), MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::none());
    cx.simulate_mouse_up(point(start.x, end.y), MouseButton::Left, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(
        shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.len()),
        19
    );
    let graph = choice == ThemeChoice::Dark;
    click(
        if graph {
            "vectors-graph"
        } else {
            "vectors-table"
        },
        cx,
    );
    settle(&shell, cx, "selected results", |s, cx| {
        s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
    });
    shell.read_with(cx, |s, _| {
        assert_eq!(s.workspace().active().unwrap().tab(), DatabaseTab::Query);
        let tab = s.query.get(id).unwrap();
        assert!(
            tab.summary.is_some(),
            "{:?}",
            tab.notice.as_ref().map(|n| (&n.text, &n.detail))
        );
        let summary = tab.summary.as_ref().unwrap();
        assert_eq!(summary.rows, 19);
        assert_eq!(summary.nodes, if graph { 19 } else { 0 });
    });
}

#[gpui::test]
fn search_by_meaning_dark(cx: &mut TestAppContext) {
    search_by_meaning(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn search_by_meaning_light(cx: &mut TestAppContext) {
    search_by_meaning(ThemeChoice::Light, cx);
}

fn search_by_meaning(choice: ThemeChoice, cx: &mut TestAppContext) {
    use relatitor_core::{
        explore::meaning::{MODELS, Source},
        model::{Embedding, RecordedClient, RecordedReply, RecordedRequest},
        query::history::store_identity,
        settings::SettingsStore,
        shell::{DatabaseRef, PreferencesState},
    };
    let Some((_dir, path, settings)) = copy_of("vectors") else {
        return;
    };
    let store = SettingsStore::at(&settings);
    let key = store_identity(&DatabaseRef::from_path(&path));
    let (shell, cx) = open_shell(choice, Some(store.clone()), cx);
    let id = open_explore(&shell, &path, cx);
    settle(&shell, cx, "preferences", |s, _| {
        matches!(
            s.workspace().get(id).unwrap().preferences(),
            PreferencesState::Loaded(_)
        )
    });
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Item", cx);
        assert!(s.select_lens(id, Lens::Vectors, cx));
    });
    let ready = |s: &Shell, _: &gpui::App| s.vector_view(id).is_some_and(|v| v.settled());
    settle(&shell, cx, "plot", ready);
    click("vectors-meaning", cx);
    settle(&shell, cx, "model check", ready);
    assert!(drawn("meaning-sharing", cx));
    assert!(drawn("meaning-model-0", cx));
    assert!(!drawn("meaning-search", cx));
    click("meaning-model-0", cx);
    assert!(drawn("meaning-text", cx));
    assert!(drawn("meaning-search", cx));
    store.flush().unwrap();
    assert_eq!(
        store
            .load_database(&key)
            .unwrap()
            .embedding_model
            .as_deref(),
        Some(MODELS[0])
    );
    let other = store_identity(&DatabaseRef::from_path(path.with_file_name("another.rl")));
    assert_eq!(store.load_database(&other).unwrap().embedding_model, None);
    click("vectors-meaning", cx);
    click("vectors-meaning", cx);
    settle(&shell, cx, "remembered choice", ready);
    assert!(!drawn("meaning-model-0", cx));
    let field = shell.read_with(cx, |s, _| {
        let panel = s.vector_view(id).unwrap().meaning.as_ref().unwrap();
        assert_eq!(
            panel.target.as_ref().unwrap().model,
            Some((MODELS[0].into(), Source::Remembered))
        );
        panel.field.clone()
    });
    let text = "an island with tall trees";
    field.update(cx, |field, cx| field.set_text(text, cx));
    cx.run_until_parked();
    let client = Arc::new(RecordedClient::new([
        RecordedReply::Embedding(Embedding {
            vector: vec![1.; 3],
            usage: Default::default(),
        }),
        RecordedReply::Embedding(Embedding {
            vector: vec![0., 0., 0., 1., 0., 0., 0., 0.],
            usage: Default::default(),
        }),
    ]));
    assert!(client.take_requests().is_empty());
    shell.update(cx, |s, cx| s.embed_search_text(id, client.clone(), cx));
    settle(&shell, cx, "dimension warning", ready);
    assert!(drawn("meaning-notice", cx));
    shell.read_with(cx, |s, _| {
        let view = s.vector_view(id).unwrap();
        assert!(view.neighbours.request.is_none());
        assert!(
            view.meaning
                .as_ref()
                .unwrap()
                .notice
                .as_ref()
                .unwrap()
                .contains("requires 8")
        );
    });
    shell.update(cx, |s, cx| s.embed_search_text(id, client.clone(), cx));
    settle(&shell, cx, "ranked search results", ready);
    assert!(drawn("vectors-hit-0", cx));
    assert!(drawn("vectors-statement", cx));
    shell.read_with(cx, |s, _| {
        let view = s.vector_view(id).unwrap();
        assert!(view.neighbours.semantic);
        let hits = &view.neighbours.hits;
        assert_eq!(hits.len(), 10);
        assert!(hits.windows(2).all(|p| p[0].score >= p[1].score));
        assert!(hits.iter().all(|hit| {
            view.plot
                .as_ref()
                .unwrap()
                .dots
                .iter()
                .any(|dot| dot.point.id == hit.node.id)
        }));
    });
    assert!(
        client.take_requests()
            == vec![
                RecordedRequest::Embedding {
                    model: MODELS[0].into(),
                    text: text.into()
                };
                2
            ]
    );
    click("vectors-select-neighbours", cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.len()),
        10
    );
}

/// #562: both vector storage formats are plottable. Only the indexed
/// embedding can be searched. Inspecting the menu never changes the plot.
#[gpui::test]
fn property_menu_identifies_indexed_vectors_before_projecting(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Item", cx);
        assert!(s.select_lens(id, Lens::Vectors, cx));
    });
    let ready = |s: &Shell, _: &gpui::App| s.vector_view(id).is_some_and(|v| v.settled());
    settle(&shell, cx, "plot", ready);
    click("vectors-property", cx);
    assert!(drawn("vectors-option-Indexed · Item.embedding", cx));
    assert!(drawn("vectors-option-PCA only · Item.embeddingList", cx));
    click("vectors-option-PCA only · Item.embeddingList", cx);
    settle(&shell, cx, "list projection", ready);
    assert!(drawn("vectors-plot", cx));
    assert!(drawn("vectors-no-index", cx));
    click("vectors-meaning", cx);
    assert!(drawn("meaning-notice", cx));
    click("vectors-indexed-alternatives", cx);
    assert!(drawn("vectors-option-Indexed · Item.embedding", cx));
    click("vectors-option-Indexed · Item.embedding", cx);
    settle(&shell, cx, "indexed projection", ready);
    assert!(!drawn("vectors-no-index", cx));
    assert!(!drawn("meaning-notice", cx));
    assert!(drawn("vectors-plot", cx));
}

/// #576: rendering a resized plot must refresh the count even with no
/// pointer movement, additional queries or other notifications.
#[gpui::test]
fn resized_vector_plot_refreshes_the_in_view_count(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Item", cx);
        assert!(s.select_lens(id, Lens::Vectors, cx));
    });
    settle(&shell, cx, "plot", |s, _| {
        s.vector_view(id).is_some_and(|v| v.settled())
    });
    cx.simulate_resize(gpui::size(px(2300.), px(650.)));
    cx.run_until_parked();
    shell.update(cx, |s, cx| {
        s.vector_view_mut(id).unwrap().surface.view.pan = [800., 0.];
        cx.notify();
    });
    cx.run_until_parked();
    let visible = |s: &Shell, _: &gpui::App| {
        let v = s.vector_view(id).unwrap();
        v.surface.visible(v.plot.as_ref().unwrap())
    };
    let wide = shell.read_with(cx, visible);
    cx.simulate_resize(gpui::size(px(968.), px(650.)));
    cx.run_until_parked();
    let narrow = shell.read_with(cx, visible);
    assert!(narrow < wide, "{narrow} vs {wide}");
    assert!(drawn(
        Box::leak(format!("vectors-in-view-{narrow}").into_boxed_str()),
        cx
    ));
    click("vectors-fit", cx);
    assert!(cx.debug_bounds("vectors-in-view-19").is_none());
}
