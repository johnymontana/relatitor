//! Exercise setup through its public events, with actual snapshots and isolated settings.
use super::setup::{Event, mapping::MappingSetup, meaning::MeaningSetup};
use super::*;
use crate::services::AppSecrets;
use relatitor_core::{
    engine::RelateEngine,
    explore::meaning::MODELS,
    fleet::{
        Registry,
        evidence::{self, Field},
        meaning::{self, Issue, State},
    },
    session::{CancelToken, Location, Session},
    settings::{ModelProvider, SecretKey, SecretValue},
};

fn temp(theme: ThemeChoice) -> Temp {
    let dir = Temp(std::env::temp_dir().join(format!(
        "relatitor-setup-{theme:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    fs::create_dir(&dir.0).unwrap();
    dir
}

fn target(path: &Path) -> Row {
    Registry::default()
        .scan(&Sources {
            recents: vec![path.to_path_buf()],
            ..Default::default()
        })
        .rows
        .pop()
        .unwrap()
}

fn report(path: &Path) -> evidence::Report {
    let reader = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    evidence::inspect(&reader).wait().unwrap()
}

fn mount<T: Render + gpui::EventEmitter<Event> + 'static>(
    app: &mut TestAppContext,
    choice: ThemeChoice,
    secrets: AppSecrets,
    build: impl FnOnce(&mut Context<T>) -> T,
) -> (
    futures::channel::mpsc::UnboundedReceiver<Event>,
    &mut VisualTestContext,
) {
    app.update(|cx| {
        theme::init_for_tests(choice, cx);
        ui::init(cx);
        cx.set_global(secrets);
    });
    let (panel, ui) = app.add_window_view(|_, cx| build(cx));
    ui.simulate_resize(size(px(1120.), px(800.)));
    ui.run_until_parked();
    (ui.events(&panel), ui)
}

#[gpui::test]
fn correct_a_reversed_source_then_reuse_or_browse_generically(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = temp(theme);
        let settings = SettingsStore::at(root.0.join("settings"));
        let stores = store::agent_context(&root.0.join("agents")).unwrap();
        let original = report(&stores.docs).suggestions.remove(0).mapping;
        let src = store::repository_root().join("fixtures/src/agent-context");
        let script = fs::read_to_string(src.join("docs.cypher")).unwrap();
        fs::write(
            root.0.join("reverse.cypher"),
            script.replace("(s)-[:EXTRACTED_FROM]->(m)", "(s)<-[:EXTRACTED_FROM]-(m)"),
        )
        .unwrap();
        fs::copy(src.join("docs.yaml"), root.0.join("docs.yaml")).unwrap();
        let path = root.0.join("reversed.rl");
        store::build_store(&root.0, "reverse.cypher", Some("docs.yaml"), &path).unwrap();
        let before = fs::read(&path).unwrap();
        let row = target(&path);
        let key = row.identity();
        settings.save_fleet_edit(&key, &row.context, FleetEdit::Mapping(Some(original)));
        settings.flush().unwrap();
        let fresh = report(&path);
        assert!(fresh.gaps.iter().any(|gap| gap.contains("EXTRACTED_FROM")));
        assert!(fresh.suggestions[0].mapping.steps.is_empty());
        let open = |cx: &mut Context<MappingSetup>| {
            MappingSetup::new(row.clone(), report(&path), Some(settings.clone()), cx)
        };
        let mut app = cx.clone();
        let (mut events, ui) = mount(&mut app, theme, AppSecrets::memory(), open);
        assert!(ui.debug_bounds("fleet-reason-0-0").is_some());
        assert!(ui.debug_bounds("fleet-mapping-stale").is_some());
        assert!(ui.debug_bounds("fleet-mapping-reuse").is_none());
        click(ui, "fleet-mapping-save", false);
        assert!(events.try_recv().is_err());
        click(ui, "fleet-suggestion-0", false);
        // Message.id and Message.text are the two alternatives. MENTIONS
        // stays available only as generic context.
        assert!(ui.debug_bounds("fleet-source-2").is_none());
        click(ui, "fleet-source-1", false);
        click(ui, "fleet-mapping-save", false);
        let Event::Confirmed(id, Some(mapping)) = events.try_recv().unwrap() else {
            panic!("missing confirmation")
        };
        assert_eq!(id, key);
        assert_eq!(mapping.claim, Field::new("Statement", "text"));
        assert_eq!(mapping.steps.len(), 1);
        assert_eq!(mapping.steps[0].source, Field::new("Message", "text"));
        assert!(!mapping.steps[0].forward);
        assert_eq!(mapping.steps[0].rel_type, "EXTRACTED_FROM");
        fresh.validate(&mapping).unwrap();
        for (button, expected) in [
            ("fleet-mapping-reuse", Some(mapping.clone())),
            ("fleet-mapping-generic", None),
        ] {
            let mut next = cx.clone();
            let (mut events, ui) = mount(&mut next, theme, AppSecrets::memory(), open);
            assert!(ui.debug_bounds("fleet-mapping-stale").is_none());
            click(ui, button, false);
            assert_eq!(
                events.try_recv().unwrap(),
                Event::Confirmed(key.clone(), expected)
            );
        }
        let preferences = settings.fleet_preferences().unwrap();
        assert_eq!(preferences.len(), 1);
        assert_eq!(preferences[&key].mapping.as_ref(), Some(&mapping));
        assert_eq!(before, fs::read(path).unwrap());
    }
}

#[gpui::test]
fn dismiss_missing_index_and_recheck_an_original_model_locally(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = temp(theme);
        let settings = SettingsStore::at(root.0.join("settings"));
        let stores = store::agent_context(&root.0.join("agents")).unwrap();
        let unknown = root.0.join("unknown.rl");
        store::build_store(
            &store::repository_root().join("fixtures/src"),
            "agent-context/docs.cypher",
            None,
            &unknown,
        )
        .unwrap();
        let before = fs::read(&unknown).unwrap();
        let no_index = fs::read(&stores.compatibility).unwrap();
        let secrets = AppSecrets::memory();
        let rows = [target(&stores.compatibility), target(&unknown)];
        let plan = meaning::check(
            &rows,
            Some(&settings),
            secrets.secrets.as_ref(),
            &CancelToken::new(),
        );
        let dbs = plan.databases();
        assert_eq!(dbs[0].result.as_ref().unwrap_err(), &Issue::NoIndex);
        let mut app = cx.clone();
        let (mut events, ui) = mount(&mut app, theme, secrets.clone(), |_| {
            MeaningSetup::new(dbs[0].clone(), Some(settings.clone()))
        });
        assert!(ui.debug_bounds("fleet-meaning-issue").is_some());
        assert!(ui.debug_bounds("fleet-meaning-sharing").is_some());
        assert!(ui.debug_bounds("fleet-meaning-rerun").is_none());
        click(ui, "fleet-setup-close", false);
        assert_eq!(events.try_recv().unwrap(), Event::Cancel);
        assert_eq!(no_index, fs::read(&stores.compatibility).unwrap());
        let key = rows[1].identity();
        assert!(matches!(
            dbs[1].result.as_ref().unwrap().indexes[0].state,
            State::Unavailable(Issue::UnknownModel)
        ));
        let mut next = cx.clone();
        let (mut events, ui) = mount(&mut next, theme, secrets.clone(), |_| {
            MeaningSetup::new(dbs[1].clone(), Some(settings.clone()))
        });
        click(ui, "fleet-model-0", false);
        assert!(
            settings
                .load_database(&key)
                .unwrap()
                .embedding_model
                .is_none()
        );
        click(ui, "fleet-meaning-recheck", false);
        assert_eq!(
            settings
                .load_database(&key)
                .unwrap()
                .embedding_model
                .as_deref(),
            Some(MODELS[0])
        );
        assert!(ui.debug_bounds("fleet-meaning-issue").is_some());
        assert!(ui.debug_bounds("fleet-meaning-rerun").is_none());
        secrets
            .secrets
            .set(
                SecretKey::ApiKey(ModelProvider::OpenAi),
                &SecretValue::new("offline"),
            )
            .unwrap();
        click(ui, "fleet-meaning-recheck", false);
        assert!(events.try_recv().is_err());
        assert!(ui.debug_bounds("fleet-meaning-issue").is_none());
        assert!(ui.debug_bounds("fleet-meaning-models").is_some());
        click(ui, "fleet-meaning-rerun", false);
        assert_eq!(events.try_recv().unwrap(), Event::Rerun(key.clone()));
        assert!(settings.history(&key).unwrap().is_empty());
        assert_eq!(before, fs::read(unknown).unwrap());
    }
}
