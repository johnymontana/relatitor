//! The release example at 1280 × 800. Move through every pair and inspect
//! both the focused button and the selected pair in GPUI's accessibility tree.
use super::super::tests::{Temp, click, open_contents, window};
use super::*;
use crate::shell::{store, tests::press};
use gpui::TestAppContext;
use relatitor_core::{
    fleet::{Registry, Sources},
    settings::ThemeChoice,
};

#[gpui::test]
fn agent_relationships_and_vectors_in_both_themes(cx: &mut TestAppContext) {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-comparison-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let stores = store::agent_context(&dir).unwrap();
    let _dir = Temp(dir);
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
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        shell.update(cx, |s, cx| s.fleet.replace(snapshot.clone(), cx));
        cx.run_until_parked();
        open_contents(&shell, cx);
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
                field
                    .property
                    .update(cx, |v, cx| v.set_text("embedding", cx));
            }
        });
        for mode in ["content-mode-1", "content-mode-3"] {
            click(cx, mode, false);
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
