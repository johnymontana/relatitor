//! The release example at 1280 × 800. Move through every pair and inspect
//! both the focused button and the selected pair in GPUI's accessibility tree.
use super::super::tests::{Temp, click, open_contents, window};
use super::*;
use crate::shell::{store, tests::press};
use gpui::{TestAppContext, VisualTestContext};
use relatitor_core::{
    fleet::{Registry, Snapshot, Sources},
    settings::ThemeChoice,
};

fn release_stores() -> (Temp, Snapshot) {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-comparison-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let stores = store::agent_context(&dir).unwrap();
    let dir = Temp(dir);
    // Include the cited note alongside the original note without a citation.
    {
        let db = relate::Database::open(stores.coding.to_str().unwrap()).unwrap();
        store::run_script(
            &mut db.connect().unwrap(),
            "CREATE (:Note {text:'Keep the endpoint', citation:'Docs agent · Decision D-17'});",
        )
        .unwrap();
        db.checkpoint().unwrap();
    }
    let snapshot = Registry::default().scan(&Sources {
        recents: vec![stores.docs, stores.coding, stores.compatibility],
        ..Default::default()
    });
    (dir, snapshot)
}

fn map_release_fields(shell: &Entity<Shell>, cx: &mut VisualTestContext, property: &str) {
    shell.update(cx, |s, cx| {
        let fields = &current(s).unwrap().fields;
        for (field, (label, name)) in fields.iter().zip([
            ("Decision", "id"),
            ("Note", "citation"),
            ("TestResult", "id"),
        ]) {
            let field = field.as_ref().unwrap();
            field.label.update(cx, |v, cx| v.set_text(label, cx));
            field.name.update(cx, |v, cx| v.set_text(name, cx));
            field.property.update(cx, |v, cx| v.set_text(property, cx));
        }
    });
    cx.run_until_parked();
}

fn allow_embedding(cx: &mut VisualTestContext) {
    for row in [
        "content-override-0",
        "content-override-1",
        "content-override-2",
    ] {
        click(cx, row, false);
    }
}

#[gpui::test]
fn agent_relationships_and_vectors_in_both_themes(cx: &mut TestAppContext) {
    let (_dir, snapshot) = release_stores();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot.clone(), cx));
        cx.run_until_parked();
        open_contents(&shell, cx);
        map_release_fields(&shell, cx, "embedding");
        for mode in ["content-mode-1", "content-mode-3"] {
            click(cx, mode, false);
            if mode == "content-mode-3" {
                allow_embedding(cx);
            }
            click(cx, "content-run", false);
            let names = ["A · docs.rl", "B · exporter.rl", "C · run-81.rl"];
            for (i, left) in names.iter().enumerate() {
                for (j, right) in names.iter().enumerate() {
                    match (i, j) {
                        (0, 0) => click(cx, "content-pair-0-0", false),
                        (_, 0) => press("tab tab enter", cx), // Skip the row heading.
                        _ => press("tab enter", cx),
                    }
                    let (label, reason) = if mode == "content-mode-1" {
                        ("Both empty", "two named endpoints")
                    } else if i == j {
                        ("No eligible vectors", "nonzero vector")
                    } else {
                        ("No comparable pairs", "no names in common")
                    };
                    let expected = format!("{left} and {right} · {label}");
                    let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
                    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
                    let nodes = tree["nodes"].as_object().unwrap();
                    let focused = &nodes[tree["gpui_focus"].as_str().unwrap()]["aria"];
                    assert_eq!(focused["label"], expected);
                    assert_eq!(focused["role"], "Button");
                    assert!(
                        nodes.values().any(|node| {
                            node["aria"]["role"] == "Heading" && node["aria"]["label"] == expected
                        }),
                        "{expected}"
                    );
                    assert!(
                        nodes.values().any(|node| {
                            let aria = &node["aria"];
                            aria["role"] == "Status"
                                && aria["label"].as_str().is_some_and(|text| {
                                    text.contains(reason) && text.contains("Change fields")
                                })
                        }),
                        "{reason}"
                    );
                }
            }
            for selector in ["content-fields", "content-pair-2-2", "content-summary"] {
                let bounds = cx.debug_bounds(selector).unwrap();
                assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
                assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
            }
            click(cx, "content-pair-0-0", false);
            // Back through the row and three column headings and Show queries.
            press(
                "shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab space",
                cx,
            );
            assert!(cx.debug_bounds("content-run").is_some());
        }
    }
}

#[gpui::test]
fn comparison_fields_check_each_mapping_and_explain_null_only_agreement(cx: &mut TestAppContext) {
    use gpui::Focusable;
    use relatitor_core::{fleet::content::Coverage, result::Value};
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (dir, snapshot) = release_stores();
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
        cx.run_until_parked();
        open_contents(&shell, cx);
        map_release_fields(&shell, cx, "");
        click(cx, "content-mode-3", false);
        for (warning, action) in [
            ("content-warning-0", "content-override-0"),
            ("content-warning-1", "content-override-1"),
            ("content-warning-2", "content-override-2"),
        ] {
            assert!(cx.debug_bounds(warning).is_some());
            assert!(cx.debug_bounds(action).is_none());
        }
        let (label, property) = shell.read_with(cx, |s, _| {
            let fields = current(s).unwrap().fields[0].as_ref().unwrap();
            (fields.label.clone(), fields.property.clone())
        });
        // A's known vector is on Statement, never on Decision.
        label.update(cx, |v, cx| v.set_text("Statement", cx));
        cx.update(|w, cx| w.focus(&property.focus_handle(cx), cx));
        cx.simulate_input("embeding");
        cx.run_until_parked();
        let accessibility =
            |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(accessibility(cx).contains("Unobserved on Statement · embeding"));
        press("tab enter", cx);
        let tree = accessibility(cx);
        assert!(tree.contains("embedding · VECTOR<FLOAT32 NOT NULL>(4)"));
        assert!(!tree.contains("project · STRING"));
        press("tab enter", cx);
        assert_eq!(
            property.read_with(cx, |v, _| v.text().to_owned()),
            "embedding"
        );
        assert!(cx.debug_bounds("content-warning-0").is_none());
        shell.update(cx, |s, cx| {
            for fields in current(s).unwrap().fields[1..].iter().flatten() {
                fields
                    .property
                    .update(cx, |v, cx| v.set_text("embedding", cx));
            }
        });
        cx.run_until_parked();
        click(cx, "content-override-1", false);
        click(cx, "content-override-2", false);
        click(cx, "content-run", false);
        shell.read_with(cx, |s, _| {
            let report = current(s).unwrap().report.as_ref().unwrap();
            assert_eq!(
                report.columns[0].facts.as_ref().unwrap().profile.dimensions[&4],
                1
            );
        });
        click(cx, "content-fields", false);
        label.update(cx, |v, cx| v.set_text("Decision", cx));
        cx.run_until_parked();
        allow_embedding(cx);
        // A vector override doesn't silently approve a Values comparison.
        click(cx, "content-mode-2", false);
        shell.update(cx, run);
        shell.read_with(cx, |s, cx| {
            let tab = current(s).unwrap();
            assert!(tab.cancel.is_none() && tab.report.is_none());
            assert!(!tab.can_compare(cx));
            assert!(
                tab.fields
                    .iter()
                    .flatten()
                    .all(|f| f.read(cx).property == "embedding")
            );
        });
        for selector in [
            "content-warning-0",
            "content-warning-1",
            "content-warning-2",
            "content-override-2",
        ] {
            let b = cx.debug_bounds(selector).unwrap();
            assert!(b.left() >= px(0.) && b.right() <= px(1280.) && b.bottom() <= px(800.));
        }
        cx.update(|w, cx| w.focus(&property.focus_handle(cx), cx));
        press("tab tab enter", cx); // Past the dropdown to Use anyway.
        click(cx, "content-override-1", false);
        click(cx, "content-override-2", false);
        cx.update(|w, cx| w.focus(&label.focus_handle(cx), cx));
        press("shift-tab enter", cx);
        shell.read_with(cx, |s, _| {
            let tab = current(s).unwrap();
            let report = tab.report.as_ref().unwrap();
            for i in 0..3 {
                for j in 0..3 {
                    assert_eq!(report.coverage(i, j), Coverage::OnlyNullShared);
                }
            }
            assert_eq!(tab.rows.all.len(), 1);
            let row = &tab.rows.all[0];
            assert_eq!(
                (row.key.as_str(), row.left.as_str(), row.right.as_str()),
                ("NULL", "1 · 100.0%", "2 · 100.0%")
            );
        });
        let tree = accessibility(cx);
        assert!(tree.contains("Note.citation · embedding · 0 non-null · 2 NULL"));
        assert!(tree.contains("A · docs.rl and B · exporter.rl · Only NULL in common"));
        assert!(cx.debug_bounds("content-row-0-0").unwrap().bottom() <= px(800.));
        click(cx, "content-queries", false);
        assert!(cx.debug_bounds("content-trace-2").is_some());
        shell.read_with(cx, |s, _| {
            for c in &current(s).unwrap().report.as_ref().unwrap().columns {
                assert_eq!(
                    c.queries[1].params["property"],
                    Value::String("embedding".into())
                );
            }
        });
        click(cx, "content-fields", false);
        assert_eq!(
            property.read_with(cx, |v, _| v.text().to_owned()),
            "embedding"
        );
        // B has a real citation on one of its two notes.
        map_release_fields(&shell, cx, "project");
        shell.update(cx, |s, cx| {
            current(s).unwrap().fields[1]
                .as_ref()
                .unwrap()
                .property
                .update(cx, |v, cx| v.set_text("citation", cx));
        });
        cx.run_until_parked();
        click(cx, "content-run", false);
        assert!(accessibility(cx).contains("Note.citation · citation · 1 non-null · 1 NULL"));
        click(cx, "content-fields", false);
        // A changed after review. Verify the fresh read catches it before MATCH.
        {
            let db = relate::Database::open(dir.0.join("docs.rl").to_str().unwrap()).unwrap();
            store::run_script(
                &mut db.connect().unwrap(),
                "MATCH (d:Decision) REMOVE d.project;",
            )
            .unwrap();
            db.checkpoint().unwrap();
        }
        click(cx, "content-run", false);
        shell.read_with(cx, |s, _| {
            let columns = &current(s).unwrap().report.as_ref().unwrap().columns;
            assert!(
                columns[0]
                    .facts
                    .as_ref()
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("Schema changed")
            );
            assert_eq!(columns[0].queries.len(), 1);
            assert!(columns[1].facts.is_ok() && columns[2].facts.is_ok());
        });
        click(cx, "content-fields", false);
        assert!(accessibility(cx).contains("Unobserved on Decision · project"));
    }
}
