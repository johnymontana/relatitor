//! Headless, with the real indexed fixture and actual canvas events.
use super::super::tests::{click, copy_of, drawn, open_explore, open_shell, settle};
use super::*;
use gpui::{Modifiers, MouseButton, TestAppContext, point, px};
use relatitor_core::{
    inspect::similar::SimilarSearch, result::Value, session::Params, settings::ThemeChoice,
};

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
        assert_eq!(view.selection.ids.len(), 1);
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
        assert_eq!(v.selection.ids.len(), hits.len());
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
        assert_eq!(v.selection.ids.len(), hits.len());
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
    assert!(shell.read_with(cx, |s, _| {
        s.vector_view(id).unwrap().selection.ids.is_empty()
    }));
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
        shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.ids.len()),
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
        let request = s.last_query_request(id).unwrap();
        assert_eq!(
            request.statement,
            if graph {
                scatter::SHOW_NODES
            } else {
                scatter::SHOW_TABLE
            }
        );
        assert!(request.params.contains_key("ids"));
        assert!(!request.params.contains_key("selection"));
    });
}

#[gpui::test]
fn ranked_neighbours(cx: &mut TestAppContext) {
    use crate::shell::{
        tabs::query::ResultView,
        tests::{focused_label, press},
    };
    use relatitor_core::{
        result::table::{to_csv, to_json},
        shell::ResultSlot,
    };

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path, _)) = copy_of("vectors.rl") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(theme, None, &mut app);
        cx.simulate_resize(gpui::size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let id = open_explore(&shell, &path, cx);
        shell.update(cx, |s, cx| {
            s.set_explore_label(id, "Item", cx);
            assert!(s.select_lens(id, Lens::Vectors, cx));
        });
        settle(&shell, cx, "projection", |s, _| {
            s.vector_view(id).is_some_and(Vectors::settled)
        });
        let at = shell.read_with(cx, |s, _| {
            let v = s.vector_view(id).unwrap();
            let plot = v.plot.as_ref().unwrap();
            v.surface.at(
                plot,
                plot.dots.iter().position(|d| d.point.id == 18).unwrap(),
            )
        });
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        settle(&shell, cx, "full-index neighbours", |s, cx| {
            s.vector_view(id).is_some_and(Vectors::settled)
                && s.inspector.get(id).is_some_and(|state| !state.is_busy(cx))
        });
        let hits = shell.read_with(cx, |s, _| {
            s.vector_view(id).unwrap().neighbours.hits.clone()
        });
        assert_eq!(hits.len(), 10);
        assert_eq!(
            hits.iter().take(3).map(|h| h.node.id).collect::<Vec<_>>(),
            [8, 16, 0]
        );
        assert_eq!(crate::shell::inspector::caption(&hits[0].node), "Item 08");
        assert_eq!(similar::score_text(hits[0].score), "0.765");
        // The query already ran. Display and selection must use the submitted
        // search metadata even if the copy of the engine parameters differs.
        shell.update(cx, |s, _| {
            let search = s
                .vector_view_mut(id)
                .unwrap()
                .neighbours
                .request
                .as_mut()
                .unwrap();
            assert_eq!(search.search.index, "item_embedding");
            assert_eq!(search.search.source, SimilarSource::Node(18));
            search
                .params
                .insert("index".into(), Value::String("other_index".into()));
            search.params.insert("id".into(), Value::Integer(7));
        });
        click("vectors-fit", cx);
        press("tab tab tab tab tab", cx);
        assert_eq!(focused_label(cx), "Select neighbours");
        press("enter", cx);
        assert_eq!(focused_label(cx), "Show as graph");
        press("tab", cx);
        assert_eq!(focused_label(cx), "Show as table");
        let ranked = shell.read_with(cx, |s, _| {
            let selection = &s.vector_view(id).unwrap().selection;
            let ranked = selection.ranked.as_ref().unwrap().selection.clone();
            assert_eq!(ranked.origin.search.index, "item_embedding");
            assert_eq!(ranked.origin.search.source, SimilarSource::Node(18));
            ranked
        });
        press("space", cx);
        settle(&shell, cx, "ranked table", |s, cx| {
            s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
        });
        let check_rows = |rows: &relatitor_core::result::ResultSet| {
            assert_eq!(rows.rows.len(), hits.len());
            let order = (0..hits.len()).collect::<Vec<_>>();
            let csv = to_csv(rows, &order);
            let json = to_json(rows, &order);
            assert!(csv.starts_with("rank,score,node\n"));
            for (i, hit) in hits.iter().enumerate() {
                assert_eq!(
                    rows.rows[i],
                    [
                        Value::Integer(i as i64 + 1),
                        Value::Float(hit.score),
                        Value::Node(hit.node.clone())
                    ]
                );
                let score = csv
                    .lines()
                    .nth(i + 1)
                    .unwrap()
                    .split(',')
                    .nth(1)
                    .unwrap()
                    .parse::<f64>()
                    .unwrap();
                assert_eq!(score, hit.score);
                assert_eq!(json[i]["score"]["value"].as_f64(), Some(hit.score));
            }
        };
        let check_visible = |cx: &mut gpui::VisualTestContext| {
            let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
            assert!(tree.contains("Item 18 (#18) · item_embedding · rebounded cosine"));
            let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
            assert!(tree["nodes"].as_object().unwrap().values().any(|node| {
                node["aria"]["role"] == "Cell" && node["aria"]["label"] == "0.765"
            }));
            assert!(drawn("chip-0-2", cx));
            let source = cx.debug_bounds("neighbour-source").unwrap();
            assert!(source.right() <= cx.debug_bounds("table-copy-control").unwrap().left());
            assert!(cx.debug_bounds("chip-0-2").unwrap().bottom() < px(780.));
        };
        let request = shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            let ResultSlot::Ready(result) = db.result() else {
                panic!("{:?}", db.result())
            };
            assert_eq!(s.query.get(id).unwrap().view, ResultView::Table);
            assert_eq!(result.request.statement, scatter::ranked_statement());
            assert_eq!(result.request.params, ranked.params);
            assert_eq!(result.request.params["limit"], Value::Integer(10));
            check_rows(result.output.rows().unwrap());
            result.request.clone()
        });
        check_visible(cx);
        let table = shell.read_with(cx, |s, _| {
            s.query.get(id).unwrap().views.table.table.clone().unwrap()
        });
        let invalid = "MATCH (bad RETURN bad LIMIT 1";
        shell.update(cx, |s, cx| {
            s.open_in_query(id, invalid.into(), Params::new(), cx);
            s.run_query(id, RunKind::Run, cx);
        });
        settle(&shell, cx, "failed rerun", |s, cx| {
            s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
        });
        assert!(drawn("explain-failure", cx));
        check_visible(cx);
        click("query-pin", cx);
        assert!(drawn("pin-view", cx));
        check_visible(cx);
        shell.read_with(cx, |s, cx| {
            let db = s.workspace().get(id).unwrap();
            assert_eq!(db.query_failure().unwrap().request.statement, invalid);
            let history = &s.query.get(id).unwrap().history;
            assert_eq!(history.entries.len(), 2);
            assert_eq!(history.entries[0].statement, invalid);
            assert_eq!(history.entries[1].statement, request.statement);
            let pin = history.shown().unwrap();
            assert_eq!(pin.request, request);
            assert_eq!(pin.table, table);
            check_rows(pin.result(cx));
            for (rank, hit) in hits.iter().enumerate() {
                assert_eq!(
                    pin.table.read(cx).node_id_at(rank),
                    Some(hit.node.id.to_string())
                );
            }
        });
        click("tab-Explore", cx);
        click("vectors-graph", cx);
        settle(&shell, cx, "selected graph", |s, cx| {
            s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
        });
        shell.read_with(cx, |s, _| {
            let tab = s.query.get(id).unwrap();
            assert_eq!(tab.view, ResultView::Graph);
            assert_eq!(tab.summary.as_ref().unwrap().nodes, 10);
            let submitted = s.last_query_request(id).unwrap();
            assert_eq!(submitted.statement, scatter::SHOW_NODES);
        });

        // Even the same statement with the old source parameter shape is
        // ordinary when submitted from the editor.
        let mut params = request.params.clone();
        let Value::Map(selection) = params.get_mut("selection").unwrap() else {
            panic!("the generated selection contains a map");
        };
        selection.insert("source".into(), Value::String("Untrusted caption".into()));
        shell.update(cx, |s, cx| {
            s.open_in_query(id, request.statement.clone(), params, cx);
            s.run_query(id, RunKind::Run, cx);
        });
        settle(
            &shell,
            cx,
            "ordinary query with identical Cypher",
            |s, cx| s.query.get(id).is_some_and(|tab| !tab.is_busy(cx)),
        );
        let check_ordinary = |s: &Shell, cx: &gpui::App| {
            let tab = s.query.get(id).unwrap();
            assert_eq!(tab.view, ResultView::Graph);
            assert_eq!(tab.summary.as_ref().unwrap().nodes, 10);
            let pin = tab.history.pins.first().unwrap();
            assert_eq!(pin.request, request);
            check_rows(pin.result(cx));
        };
        shell.read_with(cx, check_ordinary);
        assert!(!drawn("neighbour-source", cx));

        let edited = format!("{}\n// Rerun from the editor", request.statement);
        shell.update(cx, |s, cx| {
            let editor = s.query.get(id).unwrap().editor.clone();
            editor.update(cx, |editor, cx| editor.set_text_at_start(&edited, cx));
            s.run_query(id, RunKind::Run, cx);
        });
        settle(&shell, cx, "edited rerun", |s, cx| {
            s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
        });
        shell.read_with(cx, |s, cx| {
            check_ordinary(s, cx);
            assert_eq!(s.last_query_request(id).unwrap().statement, edited);
        });
        shell.update(cx, |s, cx| s.run_ranked_query(id, ranked, cx));
        settle(&shell, cx, "ranked rows before Explain", |s, cx| {
            !s.query.get(id).unwrap().is_busy(cx)
        });
        assert!(drawn("neighbour-source", cx));
        shell.update(cx, |s, cx| s.run_query(id, RunKind::Explain, cx));
        settle(&shell, cx, "explain ranked statement", |s, cx| {
            !s.query.get(id).unwrap().is_busy(cx)
        });
        shell.read_with(cx, |s, _| {
            let tab = s.query.get(id).unwrap();
            assert_eq!(tab.view, ResultView::Plan);
            assert!(tab.summary.is_none());
            assert!(tab.views.table.table.is_none());
        });
        assert!(!drawn("neighbour-source", cx));
    }
}

#[gpui::test]
fn ranked_neighbours_search_by_meaning_dark(cx: &mut TestAppContext) {
    search_by_meaning(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn ranked_neighbours_search_by_meaning_light(cx: &mut TestAppContext) {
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
        assert!(view.neighbours.is_meaning_search());
        assert_eq!(
            view.neighbours.request.as_ref().unwrap().search,
            SimilarSearch {
                index: "item_embedding".into(),
                source: SimilarSource::Meaning,
            }
        );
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
    let hits = shell.update(cx, |s, _| {
        let neighbours = &mut s.vector_view_mut(id).unwrap().neighbours;
        let search = neighbours.request.as_mut().unwrap();
        search.params.insert("id".into(), Value::Integer(18));
        search.params.remove("index");
        neighbours.hits.clone()
    });
    click("vectors-select-neighbours", cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.vector_view(id).unwrap().selection.ids.len()),
        10
    );
    click("vectors-table", cx);
    settle(&shell, cx, "semantic table", |s, cx| {
        s.query.get(id).is_some_and(|tab| !tab.is_busy(cx))
    });
    shell.read_with(cx, |s, _| {
        use crate::shell::tabs::query::ResultView;
        use relatitor_core::shell::ResultSlot;

        let tab = s.query.get(id).unwrap();
        assert_eq!(tab.view, ResultView::Table);
        let db = s.workspace().get(id).unwrap();
        let ResultSlot::Ready(result) = db.result() else {
            panic!("{:?}", db.result());
        };
        let request = &result.request;
        assert_eq!(request.statement, scatter::ranked_statement());
        let selection = &s.vector_view(id).unwrap().selection;
        let ranked = &selection.ranked.as_ref().unwrap().selection;
        assert_eq!(request.params, ranked.params);
        let origin = &ranked.origin;
        assert_eq!(origin.search.source, SimilarSource::Meaning);
        assert_eq!(origin.search.index, "item_embedding");
        assert_eq!(
            origin.caption,
            "Search by meaning · item_embedding · rebounded cosine"
        );
        let rows = result.output.rows().unwrap();
        assert_eq!(rows.rows.len(), hits.len());
        for (i, (row, hit)) in rows.rows.iter().zip(&hits).enumerate() {
            assert_eq!(
                row,
                &[
                    Value::Integer(i as i64 + 1),
                    Value::Float(hit.score),
                    Value::Node(hit.node.clone()),
                ]
            );
        }
        assert!(!format!("{:?}", request.params).contains(text));
        assert!(!request.params.contains_key("vector"));
    });
    assert!(drawn("neighbour-source", cx));
    store.flush().unwrap();
    let history = store.history(&key).unwrap();
    assert_eq!(history[0].statement, scatter::ranked_statement());
    assert!(history[0].parameter_values.is_none());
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
