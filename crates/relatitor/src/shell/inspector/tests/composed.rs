//! GC4 and GC11 on the temporary composition in both themes.
use super::*;
use relatitor_core::fleet::compose::{AcceptedMatch, Example, MatchEnd, compose};
use relatitor_core::session::CancelToken;

#[test]
fn field_previews_preserve_blanks_and_mark_long_values() {
    use super::super::sources::field_value;
    let preview = |text: &str| field_value(text.to_owned(), 8);
    assert_eq!(preview(""), r#""""#);
    assert_eq!(preview(" "), r#"" ""#);
    assert_ne!(preview(""), preview(r#""""#));
    assert_eq!(preview("a\nb"), r#""a\nb""#);
    assert_eq!(preview("approved"), "approved");
    assert_eq!(preview("approved!"), "approved… (+1)");
}

fn open_composition(
    shell: &Entity<Shell>,
    example: Example,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    cx.simulate_resize(size(px(1280.), px(800.)));
    cx.simulate_accessibility_activation();
    let composed = compose(&example.plan, None, &CancelToken::new()).unwrap();
    let id = shell.update(cx, |s, cx| s.open_example(example, composed, cx));
    settle(shell, cx, "open composed graph", |s, _| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
    id
}

fn inspect(
    shell: &Entity<Shell>,
    id: DatabaseId,
    selected: Selected,
    cx: &mut VisualTestContext,
) -> String {
    select(shell, id, Some(selected), cx);
    read(shell, id, cx);
    cx.update(|window, _| window.debug_a11y_tree_json().unwrap())
}

fn example() -> Example {
    let mut example = Example::create().unwrap();
    let sources = &example.plan.sources;
    for (source, statement) in sources.iter().zip([
        "CREATE (:Concept {name:'Release notes'}), (:Concept {name:'Export API'})",
        "CREATE (:Concept {name:'release   NOTES'}), (:Concept {name:'Legacy endpoint'})",
    ]) {
        let db = relate::Database::open(source.row.path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query(statement).unwrap();
        db.checkpoint().unwrap();
    }
    example.plan.matches.push(AcceptedMatch {
        label: "Concept".into(),
        left: MatchEnd::reviewed(&sources[0].row, "Export API"),
        right: MatchEnd::reviewed(&sources[1].row, "Legacy endpoint"),
    });
    example
}

#[gpui::test]
fn match_reasons_and_competing_assignments_name_their_sources(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell_in(choice, &mut app);
        let id = open_composition(&shell, example(), cx);
        let nodes = nodes(&shell, id, cx);
        let named = |name: &str| {
            nodes
                .iter()
                .find(|n| matches!(n.properties.get("name"), Some(Value::String(s)) if s == name))
                .unwrap()
        };
        for (name, reason) in [
            ("Ada", "Unique key · Person.id"),
            ("Release notes", "Normalised name · Concept.name"),
            ("Export API", "Approved alias · Concept"),
        ] {
            let labels = inspect(
                &shell,
                id,
                Selected::Node(named(name).id.to_string().into()),
                cx,
            );
            assert!(cx.debug_bounds("inspector-match-0").is_some());
            assert!(labels.contains(reason), "{name} expected {reason}");
            assert!(labels.contains("A · planner ↔ B · researcher"));
            if name == "Ada" {
                assert!(labels.contains("B · researcher ↔ C · coder"));
                assert!(labels.contains("name = Ada · A · planner, B · researcher, C · coder"));
            } else {
                let other = if name == "Release notes" {
                    "release   NOTES"
                } else {
                    "Legacy endpoint"
                };
                assert!(labels.contains("name · 2 sources · Matched spellings"));
                assert!(labels.contains(&format!("name = {name} · A · planner")));
                assert!(labels.contains(&format!("name = {other} · B · researcher")));
                assert!(labels.contains("name · No match in selection · C · coder"));
            }
        }
        let assignments = query(
            &shell,
            id,
            "MATCH ()-[r:ASSIGNED_TO]->() RETURN r LIMIT 5",
            cx,
        );
        assert_eq!(assignments.len(), 2);
        for row in assignments {
            let Value::Relationship(rel) = &row[0] else {
                panic!("missing assignment")
            };
            let labels = inspect(
                &shell,
                id,
                Selected::Relationship(rel.id.to_string().into()),
                cx,
            );
            assert!(cx.debug_bounds("inspector-match-0").is_none());
            for (name, source) in [("Ada", "A · planner"), ("Bob", "C · coder")] {
                let target = named(name);
                let selected = if target.id == rel.end {
                    " · selected"
                } else {
                    ""
                };
                assert!(labels.contains(&format!(
                    "Person · {name} · #{}{selected} · {source}",
                    target.id
                )));
            }
            let left = cx.debug_bounds("inspector-target-0-0").unwrap();
            let right = cx.debug_bounds("inspector-target-0-1").unwrap();
            assert_eq!(left.top(), right.top());
            assert!(left.right() <= right.left());
            assert!(right.right() <= px(1280.) && right.bottom() <= px(800.));
        }
        shell.update(cx, |s, cx| s.close_database(id, cx));
    }
}

#[gpui::test]
fn field_evidence_separates_support_from_record_agreement(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell_in(choice, &mut app);
        let example = Example::create().unwrap();
        for (source, extra) in example.plan.sources.iter().zip([
            "CREATE (:Decision {id:'D-18', status:'approved'}), (:Person {id:12})-[:KNOWS {rank:1, note:'Field omitted'}]->(:Person {id:13})",
            "CREATE (:Decision {id:'D-18'}), (:Person {id:12})-[:KNOWS {rank:2}]->(:Person {id:13})",
            "CREATE (:Decision {id:'D-18'}), (:Person {id:12})-[:KNOWS]->(:Person {id:13})",
        ]) {
            let db = relate::Database::open(source.row.path.to_str().unwrap()).unwrap();
            let mut conn = db.connect().unwrap();
            conn.query(extra).unwrap();
            conn.query("CREATE (:Decision {id:'D-19', status:'approved'})").unwrap();
            drop(conn);
            db.checkpoint().unwrap();
        }
        let id = open_composition(&shell, example, cx);
        let decisions = query(
            &shell,
            id,
            "MATCH (d:Decision) RETURN d ORDER BY d.id LIMIT 3",
            cx,
        );
        let decision = |i: usize, cx: &mut VisualTestContext| {
            let [Value::Node(d)] = decisions[i].as_slice() else {
                panic!("expected a decision")
            };
            inspect(&shell, id, Selected::Node(d.id.to_string().into()), cx)
        };
        let disputed = decision(0, cx);
        assert!(disputed.contains("status · 2 sources · Conflict"));
        assert!(disputed.contains("status = approved · A · planner"));
        assert!(disputed.contains("status = superseded · C · coder"));
        assert!(disputed.contains("status · No match in selection · B · researcher"));
        let bounds = cx.debug_bounds("inspector-conflict-0").unwrap();
        assert!(bounds.right() <= px(1280.) && bounds.bottom() <= px(800.));

        let sparse = decision(1, cx);
        assert!(sparse.contains("status · 1 source"));
        assert!(sparse.contains("status = approved · A · planner"));
        assert!(sparse.contains("status · Field omitted · B · researcher, C · coder"));
        assert!(cx.debug_bounds("inspector-conflict-0").is_none());
        let unanimous = decision(2, cx);
        assert!(unanimous.contains("status · 3 sources"));
        assert!(unanimous.contains("status = approved · A · planner, B · researcher, C · coder"));

        let links = query(&shell, id, "MATCH ()-[r:KNOWS]->() RETURN r LIMIT 2", cx);
        let [Value::Relationship(rel)] = links[0].as_slice() else {
            panic!("expected a link")
        };
        let labels = inspect(
            &shell,
            id,
            Selected::Relationship(rel.id.to_string().into()),
            cx,
        );
        assert!(labels.contains("rank · 2 sources · Conflict"));
        assert!(labels.contains("rank = 1 · A · planner"));
        assert!(labels.contains("rank = 2 · B · researcher"));
        assert!(labels.contains("rank · Field omitted · C · coder"));
        assert!(labels.contains("note = Field omitted · A · planner"));
        assert!(labels.contains("note · Field omitted · B · researcher, C · coder"));
        shell.update(cx, |s, cx| s.close_database(id, cx));
    }
}

#[gpui::test]
fn field_coverage_distinguishes_unselected_labels_and_excluded_sources(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell_in(choice, &mut app);
        let mut example = Example::create().unwrap();
        example.plan.sources[1].labels.insert("Person".into());
        example.plan.sources[2].row.status = relatitor_core::fleet::Status::WriterActive;
        let id = open_composition(&shell, example, cx);
        let node = nodes(&shell, id, cx)
            .into_iter()
            .find(|n| n.labels == ["Decision"])
            .unwrap();
        let labels = inspect(&shell, id, Selected::Node(node.id.to_string().into()), cx);
        assert!(labels.contains("status · Outside chosen labels · B · researcher"));
        assert!(labels.contains("status · Excluded · A writer holds this database."));
        assert!(labels.contains("preview again. · C · coder"));
        assert!(!labels.contains("status · Field omitted"));
        shell.update(cx, |s, cx| s.close_database(id, cx));
    }
}

#[gpui::test]
fn saved_copy_keeps_conflicts_without_claiming_field_coverage(cx: &mut TestAppContext) {
    let dir = TempFolder::new();
    let path = dir.path().join("saved.rl");
    let example = Example::create().unwrap();
    compose(&example.plan, None, &CancelToken::new())
        .unwrap()
        .save(&path)
        .unwrap();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = open_shell_in(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let id = open(&shell, &path, cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        let node = nodes(&shell, id, cx)
            .into_iter()
            .find(|n| n.labels == ["Decision"])
            .unwrap();
        let labels = inspect(&shell, id, Selected::Node(node.id.to_string().into()), cx);
        assert!(cx.debug_bounds("inspector-conflict-0").is_some());
        assert!(cx.debug_bounds("inspector-field-1").is_none());
        assert!(!labels.contains("status · 2 sources"));
        shell.update(cx, |s, cx| s.close_database(id, cx));
    }
}
