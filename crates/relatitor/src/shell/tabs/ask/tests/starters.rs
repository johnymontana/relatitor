use super::*;

#[gpui::test]
fn schema_starters_follow_the_database_and_edit_without_sending(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use relatitor_core::catalog::CatalogState;

    const JOBS: &str = "How many people work at each company?";
    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.simulate_accessibility_activation();
        let client = Arc::new(RecordedClient::new([RecordedReply::text(COUNT)]));
        shell.update(cx, |s, _| s.ask.client = Some(client.clone()));
        let show = |path: &std::path::Path, cx: &mut VisualTestContext| {
            let id = open_query(&shell, path, cx);
            let start = Instant::now();
            while !shell.read_with(cx, |s, cx| {
                s.overview.get(id).is_some_and(|tab| !tab.is_busy(cx))
                    && s.workspace().get(id).unwrap().catalog().is_loaded()
            }) {
                assert!(start.elapsed() < Duration::from_secs(30));
                cx.executor().advance_clock(Duration::from_millis(30));
                cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(5));
            }
            shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
            cx.run_until_parked();
            id
        };
        let id = show(&path, cx);
        let (field, focus) = focus_composer(&shell, id, cx);
        assert!(tree(cx).contains(JOBS));
        assert!(!tree(cx).contains("WORKS_AT"));
        cx.simulate_input("Keep this 🔎");
        press(keys("cmd-a", "ctrl-a"), cx);
        // No model selected. Tab past both sharing switches to the disclosure.
        press("tab tab tab", cx);
        assert_eq!(focused_label(cx), "Show relevant schema");
        press("enter", cx);
        assert!(tree(cx).contains("Person — WORKS_AT → Company"));
        let body = cx.debug_bounds("ask-body").unwrap();
        for key in ["ask-starter-0", "ask-starter-1", "ask-starter-2"] {
            let bounds = cx.debug_bounds(key).unwrap();
            assert!(bounds.left() >= body.left() && bounds.right() <= body.right());
            assert!(bounds.top() >= body.top() && bounds.bottom() <= body.bottom());
        }
        assert!(cx.debug_bounds("ask-starter-3").is_none());
        press("tab", cx);
        assert_eq!(focused_label(cx), JOBS);
        press("enter", cx);
        assert!(cx.update(|w, _| focus.is_focused(w)));
        field.read_with(cx, |f, _| {
            assert_eq!(f.text(), format!("Keep this 🔎\n{JOBS}"))
        });
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(client.take_requests().is_empty());
        press(keys("cmd-z", "ctrl-z"), cx);
        field.read_with(cx, |f, _| assert_eq!(f.text(), "Keep this 🔎"));

        // The synthesized schema would combine these two links into Person → Company.
        let other = path.with_file_name("unrelated.rl");
        {
            let db = relate::Database::open(other.to_str().unwrap()).unwrap();
            db.connect()
                .unwrap()
                .query("CREATE (:Person)-[:WORKS_AT]->(:Lab), (:Artist)-[:WORKS_AT]->(:Company)")
                .unwrap();
            db.checkpoint().unwrap();
        }
        let store = configure_model(&shell, &path, client.clone(), cx);
        let second = show(&other, cx);
        assert!(!tree(cx).contains(JOBS));
        assert!(tree(cx).contains("How many nodes have the label `Artist`?"));
        assert!(!tree(cx).contains("Keep this"));
        assert!(tree(cx).contains("Show relevant schema"));
        shell.update(cx, |s, cx| {
            s.route
                .workspace_mut()
                .get_mut(second)
                .unwrap()
                .set_catalog(CatalogState::NotRead);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-starter-0").is_none());

        shell.update(cx, |s, cx| s.activate_database(id, cx));
        cx.run_until_parked();
        assert!(tree(cx).contains(JOBS));
        assert!(tree(cx).contains("Hide relevant schema"));
        cx.update(|w, cx| w.focus(&focus, cx));
        // With a configured model, Tab also visits Ask before the switches.
        press("tab tab tab tab tab enter", cx);
        assert!(cx.update(|w, _| focus.is_focused(w)));
        cx.simulate_input(" Include all companies.");
        let draft = format!("Keep this 🔎\n{JOBS} Include all companies.");
        field.read_with(cx, |f, _| assert_eq!(f.text(), draft));
        assert!(client.take_requests().is_empty());
        press(keys("cmd-enter", "ctrl-enter"), cx);
        wait_for_answer(&shell, id, cx);
        assert_eq!(client.take_requests().len(), 1);
        assert!(cx.debug_bounds("ask-starter-0").is_none());
        shell.update(cx, |s, _| {
            assert_eq!(s.ask.threads[&id].questions, [draft]);
            s.persist.store = None;
        });
        store.flush().unwrap();
    }
}
