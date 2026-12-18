//! #719. Check what GPUI sends to the platform adapter, including the
//! keyboard focus and the state that AccessKit exposes as the macOS value.
use super::*;
use crate::shell::tests::{focused_label, press};
use relatitor_core::explore::filter::AreaFilter;
use serde_json::Value;

fn nodes(cx: &mut VisualTestContext) -> Vec<Value> {
    let json = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
    let tree: Value = serde_json::from_str(&json).unwrap();
    tree["nodes"]
        .as_object()
        .unwrap()
        .values()
        .cloned()
        .collect()
}

const MATCHES: [(&str, &str); 8] = [
    (
        "5",
        "Merida · #5 → Mérida, Venezuela · Preview region on this map",
    ),
    ("0", "Porto · #0 → Porto · State or province (exact)"),
    ("1", "Coimbra · #1 → Coimbra · State or province (exact)"),
    ("10", "Madrid · #10 → Madrid · State or province (exact)"),
    ("2", "Lisbon · #2 → Lisboa · State or province (alternate)"),
    ("4", "Badajoz · #4 → Badajoz · State or province (exact)"),
    (
        "7",
        "Salamanca · #7 → Salamanca · State or province (exact)",
    ),
    ("9", "Segovia · #9 → Segovia · State or province (exact)"),
];

fn check_matches(merida: bool, cx: &mut VisualTestContext) {
    let nodes = nodes(cx);
    let switches: Vec<_> = nodes
        .iter()
        .filter(|n| n["aria"]["role"] == "Switch")
        .collect();
    assert_eq!(switches.len(), MATCHES.len(), "{switches:?}");
    for (id, name) in MATCHES {
        let n = switches
            .iter()
            .find(|n| n["aria"]["label"] == name)
            .unwrap_or_else(|| panic!("{name} missing in {switches:?}"));
        assert_eq!(
            n["element_id"],
            format!(r#"Name("explore-area-match-{id}")"#)
        );
        assert!(n["aria"]["on_action"].to_string().contains("Click"));
        assert_eq!(
            n["aria"]["toggled"],
            if id == "5" && !merida {
                "False"
            } else {
                "True"
            },
            "{name}"
        );
    }
}

#[gpui::test]
fn map_accessibility_review_matches(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = copy_of("lens.rl") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let id = open_lines(&shell, &path, cx);
        pick_lines(&shell, id, "City -ROAD-> City", cx);
        let review = cx.debug_bounds("explore-area-matches").unwrap();
        cx.simulate_click(review.center(), Modifiers::none());
        cx.run_until_parked();
        check_matches(false, cx);
        press("tab space", cx);
        assert_eq!(focused_label(cx), MATCHES[0].1);
        check_matches(true, cx);
        press("enter", cx);
        check_matches(false, cx);

        // Two nodes with the same caption and candidate must still have
        // independent identities. Put the duplicate just before the last row.
        let caption = "A very long stored name ".repeat(8);
        shell.update(cx, |s, cx| {
            let hits = &mut s.map_lens_mut(id).unwrap().matches.hits;
            let mut other = hits["0"].clone();
            other.caption.clone_from(&caption);
            hits.insert("7".into(), other.clone());
            hits.insert("9".into(), other);
            cx.notify();
        });
        cx.run_until_parked();
        for (_, label) in &MATCHES[1..6] {
            press("tab", cx);
            assert_eq!(focused_label(cx), *label);
        }
        let panel = cx.debug_bounds("explore-map-side").unwrap();
        for (key, selector) in [
            ("7", "explore-area-switch-6"),
            ("9", "explore-area-switch-7"),
        ] {
            press("tab", cx);
            assert_eq!(
                focused_label(cx),
                format!("{caption} · #{key} → Porto · State or province (exact)")
            );
            let bounds = cx.debug_bounds(selector).unwrap();
            assert!(
                panel.contains(&bounds.origin) && panel.contains(&bounds.bottom_right()),
                "{bounds:?} outside {panel:?}"
            );
        }
        press("escape", cx);
        assert_eq!(focused_label(cx), "Review matches · 1 conflict");
        assert!(panel.contains(&cx.debug_bounds("explore-area-matches").unwrap().center()));
        assert!(!drawn("explore-area-switch-0", cx));
        press("space", cx);
        assert_eq!(focused_label(cx), "Hide matches");
        press("enter", cx);
        assert_eq!(focused_label(cx), "Review matches · 1 conflict");
    }
}

fn check_tools(active: &str, cx: &mut VisualTestContext) {
    let nodes = nodes(cx);
    for label in ["Select", "Box", "Circle", "Polygon"] {
        let tool = nodes
            .iter()
            .map(|n| &n["aria"])
            .find(|a| a["role"] == "RadioButton" && a["label"] == label)
            .unwrap();
        assert_eq!(tool["selected"], label == active, "{tool}");
        assert_eq!(
            tool["toggled"],
            if label == active { "True" } else { "False" }
        );
        assert!(tool["description"].is_string());
        assert!(tool["on_action"].to_string().contains("Click"));
    }
}

// Four choices, Clear area when enabled and Coordinates.
fn tab_to(label: &str, key: &'static str, cx: &mut VisualTestContext) {
    for _ in 0..5 {
        press(key, cx);
        if focused_label(cx) == label {
            return;
        }
    }
    panic!("Could not reach {label} with {key}");
}

#[gpui::test]
fn map_accessibility_keyboard_shapes(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let Some((_dir, path)) = copy_of("lens.rl") else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open_shell(choice, &mut app);
        cx.simulate_resize(size(px(1280.), px(800.)));
        cx.simulate_accessibility_activation();
        let id = open_map(&shell, &path, cx);
        check_tools("Select", cx);
        let select = cx.debug_bounds("explore-map-tools-0").unwrap();
        cx.simulate_click(select.center(), Modifiers::none());
        cx.run_until_parked();
        for (tool, key, coords) in [
            ("Box", "space", "-10,36,3,44"),
            ("Circle", "enter", "-3.7,40.4,20000"),
            ("Polygon", "space", "-10,36,3,36,-3,44"),
        ] {
            tab_to(tool, if tool == "Box" { "tab" } else { "shift-tab" }, cx);
            let before = cx.debug_bounds("explore-map").unwrap();
            press(key, cx);
            assert_eq!(focused_label(cx), tool);
            assert_eq!(cx.debug_bounds("explore-map").unwrap(), before);
            check_tools(tool, cx);
            tab_to("Coordinates…", "tab", cx);
            press("enter", cx);
            let panel = cx.debug_bounds("map-coordinate-panel").unwrap();
            assert!(
                panel.left() >= px(0.)
                    && panel.top() >= px(0.)
                    && panel.bottom() <= px(800.)
                    && panel.right() <= px(1280.)
            );
            press("tab", cx);
            assert!(focused_label(cx).starts_with(tool));
            if tool == "Polygon" {
                let previous = frame_area(&shell, id, cx);
                cx.simulate_input("0,0,3,3,0,3,3,0");
                press("enter", cx);
                assert_eq!(frame_area(&shell, id, cx), previous);
                assert!(nodes(cx).iter().any(|n| n["aria"]["role"] == "Alert"
                    && n["aria"]["label"].as_str().unwrap().contains("crosses")));
                press(
                    if cfg!(target_os = "macos") {
                        "cmd-a"
                    } else {
                        "ctrl-a"
                    },
                    cx,
                );
            }
            cx.simulate_input(coords);
            if tool == "Circle" {
                press("tab", cx);
                assert_eq!(focused_label(cx), "Apply area");
                press("space", cx);
            } else {
                press("enter", cx);
            }
            settle(&shell, cx, "the map filter", |s, _| s.map_settled(id));
            assert_eq!(focused_label(cx), "Coordinates…");
            assert!(!drawn("map-coordinate-panel", cx));
            let area = frame_area(&shell, id, cx).unwrap();
            assert!(
                matches!(
                    (tool, &area),
                    (
                        "Box",
                        AreaFilter::Box {
                            west: -10.,
                            north: 44.,
                            ..
                        }
                    ) | ("Circle", AreaFilter::Radius { metres: 20000., .. })
                        | ("Polygon", AreaFilter::Polygon { .. })
                ),
                "{area:?}"
            );
        }
        tab_to("Select", "shift-tab", cx);
        press("space", cx);
        check_tools("Select", cx);
    }
}
