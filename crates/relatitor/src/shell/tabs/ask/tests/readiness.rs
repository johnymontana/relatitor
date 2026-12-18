use super::*;

#[gpui::test]
fn ask_readiness_keyboard_returns_to_the_draft_in_tab_and_rail(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    use relatitor_core::shell::Scope;

    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.simulate_accessibility_activation();
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([]));
        let store = SettingsStore::at(path.parent().unwrap());
        shell.update(cx, |s, cx| {
            s.persist.store = Some(store.clone());
            s.ask.client = Some(client.clone());
            s.select_tab(DatabaseTab::Ask, cx);
            s.prepare_ask_provider(cx);
            assert_eq!(s.provider.readiness(id, None), AskReadiness::Checking);
        });
        cx.run_until_parked();
        let (field, focus) = focus_composer(&shell, id, cx);
        cx.simulate_input("Which people work together?");
        for rail in [false, true] {
            if rail {
                shell.update(cx, |s, cx| {
                    s.select_tab(DatabaseTab::Query, cx);
                    s.route.toggle_ask();
                });
                cx.run_until_parked();
                cx.update(|w, cx| w.focus(&focus, cx));
            }
            let view = tree(cx);
            assert!(view.contains("OpenAI · No model selected."));
            assert!(view.contains("Choose model"));
            assert!(!view.contains("API key") && !view.contains("Replace key"));
            assert!(!view.contains("sk-recorded"));
            press(keys("cmd-enter", "ctrl-enter"), cx);
            press("shift-tab shift-tab enter", cx);
            assert_eq!(focused_label(cx), "Enter a model ID");
            let bounds = cx.debug_bounds("provider-model").unwrap();
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
            assert!(!tree(cx).contains("sk-recorded"));
            if rail {
                cx.simulate_input("recorded");
                press("tab enter", cx);
                assert_eq!(store.load_app().model, Some(model()));
            }
            press("tab enter", cx);
            assert!(cx.update(|w, _| focus.is_focused(w)));
            shell.read_with(cx, |s, cx| {
                assert_eq!(s.route.scope(), Scope::Database);
                assert_eq!(s.route.ask_open(), rail);
                assert_eq!(s.route.is_showing(DatabaseTab::Ask), !rail);
                assert_eq!(field.read(cx).text(), "Which people work together?");
                assert!(s.ask.threads[&id].running.is_none());
            });
            assert!(client.take_requests().is_empty());
        }
        assert!(tree(cx).contains("OpenAI · recorded"));

        // An external key removal is noticed when the rail changes targets.
        let other = path.with_file_name("second.rl");
        std::fs::copy(&path, &other).unwrap();
        cx.update(|_, cx| {
            cx.global::<AppSecrets>()
                .secrets
                .delete(SecretKey::ApiKey(model().provider))
                .unwrap()
        });
        let second = open_query(&shell, &other, cx);
        assert!(tree(cx).contains("Add API key"));
        let (other_field, other_focus) = focus_composer(&shell, second, cx);
        cx.simulate_input("Another draft");
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert_eq!(
            other_field.read_with(cx, |f, _| f.text().to_owned()),
            "Another draft"
        );
        press("shift-tab shift-tab shift-tab enter", cx);
        assert_eq!(focused_label(cx), "Enter API key");
        let bounds = cx.debug_bounds("provider-key").unwrap();
        assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
        cx.simulate_input("sk-hidden-draft");
        cx.run_until_parked();
        assert!(!tree(cx).contains("sk-hidden-draft"));
        let button = cx.debug_bounds("providers-1").unwrap();
        cx.simulate_click(button.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(tree(cx).contains("Anthropic · No API key saved."));
        assert!(shell.read_with(cx, |s, _| choice(s).is_none()));
        // Returning also works if the user closed the rail while in Settings.
        cx.dispatch_action(crate::shell::ToggleAsk);
        cx.run_until_parked();
        assert!(cx.debug_bounds("ask-composer").is_none());
        let input = cx.debug_bounds("provider-model").unwrap();
        cx.simulate_click(input.center(), gpui::Modifiers::none());
        press("tab enter", cx);
        assert!(cx.update(|w, _| other_focus.is_focused(w)));
        assert!(tree(cx).contains("Another draft"));
        assert!(client.take_requests().is_empty());
        shell.update(cx, |s, _| s.persist.store = None);
        store.flush().unwrap();
    }
}

#[gpui::test]
fn ask_readiness_unavailable_retries_locally_without_sending(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use relatitor_core::settings::{Secrets, SecretsError};

    struct Locked;
    impl Secrets for Locked {
        fn get(&self, _: SecretKey) -> Result<Option<SecretValue>, SecretsError> {
            Err(SecretsError::Unavailable("sensitive detail".into()))
        }
        fn set(&self, _: SecretKey, _: &SecretValue) -> Result<(), SecretsError> {
            panic!("setup must not write a key")
        }
        fn delete(&self, _: SecretKey) -> Result<(), SecretsError> {
            panic!("setup must not remove a key")
        }
    }

    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let Some((_temp, path)) = basic_copy() else {
            return;
        };
        let mut app = cx.new_app();
        let (shell, cx) = open(&mut app, theme);
        cx.simulate_accessibility_activation();
        let service = cx.update(|_, cx| {
            let service = cx.global::<AppSecrets>().clone();
            cx.set_global(AppSecrets {
                secrets: Arc::new(Locked),
                memory: true,
            });
            service
        });
        let id = open_query(&shell, &path, cx);
        let client = Arc::new(RecordedClient::new([]));
        let store = configure_model(&shell, &path, client.clone(), cx);
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Ask, cx));
        cx.run_until_parked();
        let tree = cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("Keychain unavailable") && tree.contains("Retry"));
        assert!(!tree.contains("sensitive detail") && !tree.contains("Add API key"));
        let draft = shell.read_with(cx, |s, _| s.ask.threads[&id].field.clone());
        cx.update(|w, cx| {
            w.focus(&draft.focus_handle(cx), cx);
            cx.set_global(service);
        });
        cx.simulate_input("Keep this question");
        press(keys("cmd-enter", "ctrl-enter"), cx);
        assert!(client.take_requests().is_empty());
        assert_eq!(
            draft.read_with(cx, |f, _| f.text().to_owned()),
            "Keep this question"
        );
        // Local review is available even while the keychain is locked.
        press("shift-tab shift-tab shift-tab enter", cx);
        assert!(
            cx.update(|w, _| w.debug_a11y_tree_json().unwrap())
                .contains("OpenAI · recorded")
        );
        assert!(client.take_requests().is_empty());
        shell.update(cx, |s, _| s.persist.store = None);
        store.flush().unwrap();
    }
}
