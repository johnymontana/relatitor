use super::*;
use relatitor_core::{
    serve::{ServeMode, Surface},
    shell::{DatabaseRef, Mode},
};

#[gpui::test]
fn ask_explains_which_field_evidence_is_available(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        let example = Example::create().unwrap();
        let graph = compose(&example.plan, None, &CancelToken::new()).unwrap();
        let copy = graph.path().parent().unwrap().join("ask-copy.rl");
        graph.save(&copy).unwrap();
        let id = shell.update(cx, |s, cx| s.open_example(example, graph, cx));
        wait(&shell, cx, "the composition opens", |s| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.state() == &OpenState::Open)
        });
        let ask = |cx: &mut VisualTestContext| {
            shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
            cx.run_until_parked();
            cx.update(|w, _| w.debug_a11y_tree_json().unwrap())
        };
        assert!(ask(cx).contains("check each field in the inspector"));
        let saved = shell.update(cx, |s, cx| {
            s.open_database(DatabaseRef::from_path(copy), cx)
        });
        wait(&shell, cx, "saved provenance is available", |s| {
            s.workspace()
                .get(saved)
                .is_some_and(|db| db.state() == &OpenState::Open && db.is_composed())
        });
        let text = ask(cx);
        assert!(text.contains("A saved graph keeps conflicts"));
        assert!(!text.contains("check each field in the inspector"));
        shell.update(cx, |s, cx| s.close_database(saved, cx));
        shell.update(cx, |s, cx| s.close_database(id, cx));
    }
}

#[gpui::test]
fn temporary_graph_refuses_writers_but_its_saved_copy_can_be_edited(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        let example = Example::create().unwrap();
        let composed = compose(&example.plan, None, &CancelToken::new()).unwrap();
        let copy = composed.path().parent().unwrap().join("copy.rl");
        composed.save(&copy).unwrap();
        let id = shell.update(cx, |s, cx| s.open_example(example, composed, cx));
        wait(&shell, cx, "the composed database opens", |s| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.state() == &OpenState::Open)
        });
        assert!(cx.debug_bounds("mode-pill").is_some());
        assert!(cx.debug_bounds("edit-toggle").is_none());

        // The palette and debug actions can bypass a disabled control.
        shell.update(cx, |s, cx| {
            s.toggle_edit(cx);
            let message = s.status_bar().message(s.route()).unwrap();
            assert!(message.text.contains("read-only"));
            s.set_serve_port(id, Surface::Http, 7474, cx);
            let error = s.start_serving(id, ServeMode::ReadWrite, cx).unwrap_err();
            assert!(error.contains("read-only"), "{error}");
            assert!(!s.serve.served_read_write(id));
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            assert!(s.edits.stage(id).is_none());
        });

        let saved = shell.update(cx, |s, cx| {
            s.open_database(DatabaseRef::from_path(copy), cx)
        });
        wait(&shell, cx, "the saved graph opens", |s| {
            s.workspace()
                .get(saved)
                .is_some_and(|db| db.state() == &OpenState::Open && db.is_composed())
        });
        assert!(cx.debug_bounds("edit-toggle").is_some());
        shell.update(cx, |s, cx| s.toggle_edit(cx));
        wait(&shell, cx, "the saved copy acquires a lease", |s| {
            s.edits.stage(saved).is_some() && s.route.mode() == Mode::Editing
        });
        shell.update(cx, |s, cx| s.close_database(saved, cx));
        cx.run_until_parked();
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
    }
}
