//! Tests for the components as a set: key scoping (ADR-0010), and the keyboard
//! behaviour the issue asks for, driven through GPUI's headless test platform.

use super::*;
use gpui::Action;

/// A plain key is one pressed without Cmd, Ctrl, Alt or the function key. Shift
/// alone does not make a key a command shortcut.
fn is_plain(binding: &KeyBinding) -> bool {
    binding.keystrokes().iter().any(|keystroke| {
        let modifiers = keystroke.modifiers();
        !(modifiers.control || modifiers.alt || modifiers.platform || modifiers.function)
    })
}

#[test]
fn every_plain_key_is_bound_in_a_component_context() {
    let bindings = key_bindings();
    assert!(bindings.iter().any(is_plain));
    for binding in &bindings {
        if is_plain(binding) {
            assert!(
                binding.predicate().is_some(),
                "{:?} is bound globally; plain keys must be scoped (ADR-0010)",
                binding.action().name()
            );
        }
    }
}

#[test]
fn tab_moves_focus_only_inside_a_focus_scope() {
    let tab = key_bindings()
        .into_iter()
        .find(|binding| binding.action().name() == FocusNext.name())
        .expect("tab is bound");
    assert_eq!(
        tab.predicate().map(|p| p.to_string()).as_deref(),
        Some(FOCUS_SCOPE_CONTEXT)
    );
}

#[gpui::test]
fn assistive_technology_sees_control_state_focus_and_no_secret(cx: &mut gpui::TestAppContext) {
    use crate::theme;
    use gpui::{AppContext as _, Focusable, div, prelude::*};
    use relatitor_core::settings::ThemeChoice;

    struct Controls {
        question: gpui::Entity<text_input::TextInput>,
        key: gpui::Entity<text_input::TextInput>,
    }
    impl gpui::Render for Controls {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            div()
                .flex()
                .flex_col()
                .child(
                    tab_bar::TabBar::new("tabs", tab_bar::TabBarKind::Primary)
                        .tab(tab_bar::Tab::new("Query"))
                        .tab(tab_bar::Tab::new("Ask"))
                        .selected(1),
                )
                .child(self.question.clone())
                .child(self.key.clone())
                .child(switch::Switch::new("share", false).label("Share rows"))
                .child(
                    button::Button::new("send", "Send")
                        .disabled(true)
                        .on_click(|_, _, _| panic!()),
                )
                .child(button::Button::new("stop", "Stop").on_click(|_, _, _| {}))
        }
    }
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Light, cx);
        init(cx);
    });
    let (controls, cx) = cx.add_window_view(|_, cx| Controls {
        question: cx.new(|cx| {
            text_input::TextInput::new(cx)
                .placeholder("Question")
                .text_value("How many?")
        }),
        key: cx.new(|cx| {
            text_input::TextInput::new(cx)
                .api_key()
                .placeholder("API key")
                .text_value("sentinel-secret")
        }),
    });
    cx.simulate_accessibility_activation();
    cx.update(|window, cx| {
        window.focus(&controls.read(cx).question.read(cx).focus_handle(cx), cx);
    });
    cx.run_until_parked();
    let tree = cx.update(|window, _| window.debug_a11y_tree_json().unwrap());
    assert!(!tree.contains("sentinel-secret"));
    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
    let nodes = tree["nodes"].as_object().unwrap();
    let by_label = |label: &str| {
        nodes
            .values()
            .map(|n| &n["aria"])
            .find(|a| a["label"] == label)
            .unwrap()
    };
    assert_eq!(by_label("Ask")["role"], "Tab");
    assert_eq!(by_label("Ask")["selected"], true);
    assert_eq!(by_label("Query")["selected"], false);
    assert_eq!(by_label("Share rows")["toggled"], "False");
    assert_eq!(by_label("Stop")["role"], "Button");
    assert!(by_label("Stop")["on_action"].to_string().contains("Click"));
    assert!(by_label("Send")["on_action"].is_null());
    assert_eq!(by_label("API key")["role"], "PasswordInput");
    let focused = &nodes[tree["gpui_focus"].as_str().unwrap()]["aria"];
    assert_eq!(focused["label"], "Question");
    assert_eq!(focused["role"], "TextInput");
    assert_eq!(focused["value"], "How many?");
}
