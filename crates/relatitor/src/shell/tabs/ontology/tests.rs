//! Headless GPUI. The page selection message is the same one NVL sends.
use super::{form::Mode, *};
use crate::{
    query_runner::POLL_INTERVAL,
    shell::{SurfacePolicy, key_bindings},
    theme, ui,
};
use gpui::{TestAppContext, VisualTestContext, px, size};
use relatitor_core::{
    ontology::{Document, Neo4jType},
    settings::ThemeChoice,
    shell::{DatabaseRef, ShellLayout},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

pub(super) fn settle(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    done: impl Fn(&Shell) -> bool,
) {
    let started = Instant::now();
    loop {
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        if shell.read_with(cx, |shell, _| done(shell)) {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "The ontology did not load"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn exercise(choice: ThemeChoice, cx: &mut TestAppContext) {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/out");
    let path = fixtures.join("ontology");
    if !path.exists() {
        assert!(
            !std::env::var("RELATITOR_REQUIRE_FIXTURES").is_ok_and(|v| v == "1"),
            "Missing ontology fixture"
        );
        eprintln!("SKIPPED: run scripts/build-fixtures.sh");
        return;
    }
    cx.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.bind_keys(key_bindings());
    });
    let (shell, cx) = cx.add_window_view(|window, cx| {
        Shell::new(
            ShellLayout::default(),
            None,
            SurfacePolicy::Never,
            window,
            cx,
        )
    });
    cx.simulate_resize(size(px(1280.), px(840.)));
    let id = shell.update(cx, |s, cx| {
        let id = s.open_database(DatabaseRef::from_path(path), cx);
        s.select_tab(TAB, cx);
        id
    });
    settle(&shell, cx, |s| {
        matches!(
            s.ontology.0.get(&id),
            Some(Slot::Ready(_) | Slot::Failed(_))
        )
    });
    let editor = shell.read_with(cx, |s, _| {
        if let Some(Slot::Failed(message)) = s.ontology.0.get(&id) {
            panic!("{message}");
        }
        let graph = s.workspace().get(id).unwrap().graph(TAB).unwrap();
        assert_eq!(graph.nodes().len(), 3);
        assert_eq!(graph.relationships().len(), 3);
        s.ontology.get(id).unwrap().editor.clone()
    });
    let left = cx.debug_bounds("ontology-graph").unwrap();
    let right = cx.debug_bounds("ontology-document").unwrap();
    assert!(
        left.right() <= right.left() && left.size.width > px(250.) && right.size.width > px(250.)
    );
    let person = Type::Node("person".into());
    shell.update(cx, |s, cx| {
        s.record_page_selection(id, TAB, person.selection(), cx)
    });
    cx.run_until_parked();
    editor.read_with(cx, |e, _| assert_eq!(&e.text()[e.selection()], "person"));
    cx.update(|window, cx| {
        shell.update(cx, |s, cx| {
            s.start_ontology_edit(id, Mode::Property, None, window, cx)
        });
    });
    cx.run_until_parked();
    cx.simulate_input("nickname");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let yaml = editor.read_with(cx, |e, _| e.text().to_owned());
    assert_eq!(
        Document::parse(&yaml).unwrap().model().nodes["person"].properties["nickname"].r#type,
        Neo4jType::String
    );
    let change = yaml.replace("nickname", "handle");
    editor.update(cx, |e, cx| {
        e.set_text(&change, cx);
        let at = change.find("handle").unwrap();
        e.reveal(at..at, cx);
    });
    settle(&shell, cx, |s| !s.ontology.get(id).unwrap().pending);
    shell.read_with(cx, |s, _| {
        let studio = s.ontology.get(id).unwrap();
        assert!(studio.valid());
        assert!(
            person
                .properties(studio.draft.document().model())
                .contains(&("handle", Neo4jType::String))
        );
    });
    editor.update(cx, |e, cx| {
        let at = change.find("weight").unwrap();
        e.reveal(at..at, cx);
    });
    cx.run_until_parked();
    let graph = shell.read_with(cx, |s, _| {
        let db = s.workspace().get(id).unwrap();
        assert!(db.selection().is_none());
        db.graph(TAB).unwrap().clone()
    });
    assert_eq!(
        graph.selection(),
        &Type::Relationship("knows".into()).selection()
    );
    editor.update(cx, |e, cx| e.set_text("nodes: [", cx));
    settle(&shell, cx, |s| !s.ontology.get(id).unwrap().pending);
    shell.read_with(cx, |s, cx| {
        let studio = s.ontology.get(id).unwrap();
        assert!(!studio.problems.is_empty());
        assert!(editor.read(cx).syntax_error().is_some());
        assert_eq!(s.workspace().get(id).unwrap().graph(TAB).unwrap(), &graph);
    });
    assert!(cx.debug_bounds("ontology-problems").is_some());
    editor.update(cx, |e, cx| e.set_text(&change, cx));
    settle(&shell, cx, |s| s.ontology.get(id).unwrap().valid());
    let second = shell.update(cx, |s, cx| {
        let second = s.open_database(DatabaseRef::from_path(fixtures.join("basic")), cx);
        s.select_tab(TAB, cx);
        second
    });
    settle(&shell, cx, |s| {
        matches!(s.ontology.0.get(&second), Some(Slot::Empty))
    });
    assert!(cx.debug_bounds("ontology-empty").is_some());
    // Model sharing is opt-in. Backing out of the prompt or a running
    // schema read leaves the database empty, even if the read already ended.
    shell.update(cx, |s, cx| {
        s.begin_ontology_draft(second, draft::Source::Data, cx)
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ontology-sharing").is_some());
    shell.update(cx, |s, cx| {
        s.cancel_ontology_draft(second, cx);
        s.begin_ontology_draft(second, draft::Source::Schema, cx);
        s.cancel_ontology_draft(second, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ontology-empty").is_some());
    shell.update(cx, |s, cx| {
        s.begin_ontology_draft(second, draft::Source::Schema, cx)
    });
    settle(&shell, cx, |s| s.ontology.get(second).is_some());
    shell.read_with(cx, |s, cx| {
        let studio = s.ontology.get(second).unwrap();
        assert!(studio.original.is_none());
        assert!(studio.valid());
        assert!(studio.editor.read(cx).text().contains("WORKS_AT"));
        assert_eq!(
            s.workspace()
                .get(second)
                .unwrap()
                .graph(TAB)
                .unwrap()
                .nodes()
                .len(),
            3
        );
    });
    shell.update(cx, |s, cx| s.activate_database(id, cx));
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.text().to_owned()), change);
    // Select a definition well outside the initial viewport. The heading
    // and its first properties should appear together without scrolling.
    let padding = "# extra lines in a long document\n".repeat(80);
    let long_yaml = format!("{padding}{change}\n{padding}");
    editor.update(cx, |e, cx| e.set_text_at_start(&long_yaml, cx));
    settle(&shell, cx, |s| !s.ontology.get(id).unwrap().pending);
    let mut previous = None;
    for _ in 0..2 {
        shell.update(cx, |s, cx| {
            s.record_page_selection(id, TAB, person.selection(), cx)
        });
        cx.run_until_parked();
        let heading = editor.read_with(cx, |e, _| {
            assert_eq!(&e.text()[e.selection()], "person");
            e.cursor_bounds().unwrap()
        });
        let document = cx.debug_bounds("ontology-document").unwrap();
        assert!(heading.top() > document.top());
        assert!(heading.top() < document.top() + document.size.height * 0.4);
        assert!(heading.bottom() + heading.size.height * 4. <= document.bottom());
        if let Some(top) = previous {
            assert_eq!(heading.top(), top);
        }
        previous = Some(heading.top());
    }
    shell.update(cx, |s, cx| s.close_database(id, cx));
    assert!(shell.read_with(cx, |s, _| s.ontology.get(id).is_none()));
}

#[gpui::test]
fn studio_dark(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn studio_light(cx: &mut TestAppContext) {
    exercise(ThemeChoice::Light, cx);
}
