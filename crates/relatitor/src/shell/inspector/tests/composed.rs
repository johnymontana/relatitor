//! GC4 and GC11 on the temporary composition in both themes.
use super::*;
use relatitor_core::fleet::compose::{AcceptedMatch, Example, MatchEnd, compose};
use relatitor_core::session::CancelToken;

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
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let example = example();
        let composed = compose(&example.plan, None, &CancelToken::new()).unwrap();
        let id = shell.update(cx, |s, cx| s.open_example(example, composed, cx));
        settle(&shell, cx, "open composed graph", |s, _| {
            s.workspace()
                .get(id)
                .is_some_and(|db| db.state() == &OpenState::Open)
        });
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        let inspect = |selected, cx: &mut VisualTestContext| {
            select(&shell, id, Some(selected), cx);
            read(&shell, id, cx);
            cx.update(|window, _| window.debug_a11y_tree_json().unwrap())
        };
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
            let labels = inspect(Selected::Node(named(name).id.to_string().into()), cx);
            assert!(cx.debug_bounds("inspector-match-0").is_some());
            assert!(labels.contains(reason), "{name} expected {reason}");
            assert!(labels.contains("A · planner ↔ B · researcher"));
            if name == "Ada" {
                assert!(labels.contains("B · researcher ↔ C · coder"));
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
            let labels = inspect(Selected::Relationship(rel.id.to_string().into()), cx);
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
