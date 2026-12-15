//! AF1 and AF22, using disposable stores with the same basename.
use super::*;
use relatitor_core::{
    engine::RelateEngine,
    fleet::{Registry, context::State, table::Entry},
    ontology::{self, ConfirmedEdit, Document},
    session::{CancelToken, Location, RunOptions, Session},
};

fn create(
    choice: ThemeChoice,
    [trials, alternate]: [&str; 2],
) -> (Temp, SettingsStore, Vec<PathBuf>) {
    let root = Temp(std::env::temp_dir().join(format!(
        "relatitor-agent-context-{choice:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    let watched = root.0.join("watched");
    fs::create_dir_all(&watched).unwrap();
    let stores = store::agent_context(&root.0.join("examples")).unwrap();
    let mut paths = vec![];
    for (folder, source, name) in [
        ("Docs", Some(stores.docs), None),
        ("Exporter", Some(stores.coding), None),
        ("Trials", None, Some(trials)),
        ("Unnamed", None, Some(alternate)),
        ("Without", None, None),
    ] {
        let dir = watched.join(folder);
        fs::create_dir(&dir).unwrap();
        let path = dir.join("memory.rl");
        if let Some(source) = source {
            fs::rename(source, &path).unwrap();
        } else {
            relate::Database::open(path.to_str().unwrap())
                .unwrap()
                .checkpoint()
                .unwrap();
            if let Some(name) = name {
                let yaml = include_str!("../../../../../../fixtures/src/agent-context/docs.yaml");
                let doc =
                    Document::parse(yaml.replace("Agent Memory", &format!("{name:?}"))).unwrap();
                ontology::commit(
                    &path,
                    None,
                    ConfirmedEdit::Save(&doc),
                    RunOptions::background(),
                )
                .unwrap();
            }
        }
        paths.push(path.canonicalize().unwrap());
    }
    let settings = SettingsStore::at(root.0.join("settings"));
    settings.update_app(|a| {
        a.watch_folder(&watched);
    });
    (root, settings, paths)
}

fn wait_for_list(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
    for _ in 0..400 {
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| {
            !s.fleet.checking && !s.fleet.scanning && s.fleet.table.snapshot().rows.len() == 5
        }) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("Fleet did not finish loading");
}

fn expect_targets(shell: &Entity<Shell>, cx: &mut VisualTestContext, paths: &[PathBuf]) {
    assert!(cx.debug_bounds("fleet-review").is_some());
    assert!(cx.debug_bounds("fleet-target-0").is_some());
    shell.read_with(cx, |s, _| {
        let Some(Tool::Review(review)) = &s.fleet.tool else {
            panic!("expected review")
        };
        assert!(review.targets().iter().map(|r| &r.path).eq(paths));
        assert!(s.workspace().is_empty());
    });
}

fn check_all(shell: &Entity<Shell>, cx: &mut VisualTestContext, paths: &[PathBuf]) {
    wait_for_list(shell, cx);
    click(cx, "fleet-check-0", false);
    click(cx, "fleet-check-names", false);
    expect_targets(shell, cx, paths);
    shell.read_with(cx, |s, _| {
        assert!(
            s.fleet
                .table
                .targets()
                .iter()
                .all(|r| r.context.state == State::NotChecked)
        );
    });
    click(cx, "fleet-review-start", false);
    wait_for_list(shell, cx);
    click(cx, "fleet-check-0", false);
    click(cx, "fleet-group-by-1", false);
}

// The session layer records actual opens. Count only on this test thread,
// where the GPUI test executor runs both the renderer and its queued tasks.
thread_local! { static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
struct Opens;
impl log::Log for Opens {
    fn enabled(&self, meta: &log::Metadata<'_>) -> bool {
        meta.target() == "relatitor_core::session::open"
    }
    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            OPENS.set(OPENS.get() + 1);
        }
    }
    fn flush(&self) {}
}

#[gpui::test]
fn fleet_context_list_names_versions_and_selection(cx: &mut TestAppContext) {
    log::set_logger(&Opens).unwrap();
    let original = log::max_level();
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let (_root, settings, paths) = create(choice, ["Agent memory", " "]);
        let mut app = cx.clone();
        let (shell, ui) = window(choice, Some(settings.clone()), &mut app);
        check_all(&shell, ui, &paths);
        let checked = shell.read_with(ui, |s, _| {
            let table = &s.fleet.table;
            let rows = &table.snapshot().rows;
            assert!(rows.iter().all(|r| r.name() == "memory.rl"));
            assert_eq!(rows[0].context_name(), "Docs");
            assert_eq!(rows[1].context_name(), "Exporter");
            let groups: Vec<_> = table
                .entries()
                .iter()
                .filter_map(|e| match e {
                    Entry::Group { key, members, .. } => Some((key.heading(), members.len())),
                    _ => None,
                })
                .collect();
            assert_eq!(
                groups,
                [
                    ("Agent Memory".into(), 2),
                    ("Agent memory".into(), 1),
                    ("Unnamed ontology".into(), 1),
                    ("No ontology".into(), 1)
                ]
            );
            assert!(context::details(&rows[0]).contains("v1.2.0 · ID docs-memory · Checked"));
            assert!(context::details(&rows[1]).contains("v1.3.0 · ID coding-memory · Checked"));
            rows[0].context.checked_at.unwrap()
        });

        click(ui, "fleet-cell-2-1", false);
        click(ui, "fleet-name", false);
        let corrected = format!("Coding agent · {}", "Exporter".repeat(16));
        ui.simulate_input(&corrected);
        click(ui, "fleet-use-name", false);
        let cell = ui.debug_bounds("fleet-cell-2-1").unwrap();
        let label = ui.debug_bounds("fleet-context-2").unwrap();
        assert!(label.right() <= cell.right());
        assert!(ui.debug_bounds("fleet-preview-path").is_some());
        shell.read_with(ui, |s, _| {
            let row = s.fleet.table.preview().unwrap();
            assert_eq!(row.context_name(), corrected);
            assert_eq!(row.path, paths[1]);
        });
        click(ui, "fleet-filter", false);
        ui.simulate_input("Coding agent");
        ui.run_until_parked();
        click(ui, "fleet-check-0", false);
        click(ui, "fleet-query", false);
        expect_targets(&shell, ui, &paths[1..2]);
        click(ui, "fleet-review-back", false);
        assert_eq!(shell.read_with(ui, |s, _| s.fleet.table.targets().len()), 1);
        // Preferences live in settings. A new shell gets the exact check
        // times without another read, including after leaving Fleet.
        settings.flush().unwrap();
        let mut reopened = cx.clone();
        let (shell, ui) = window(choice, Some(settings.clone()), &mut reopened);
        wait_for_list(&shell, ui);
        log::set_max_level(log::LevelFilter::Trace);
        OPENS.set(0);
        drop(Session::open_snapshot(&RelateEngine, &Location::path(&paths[0])).unwrap());
        assert_eq!(OPENS.get(), 1);
        OPENS.set(0);
        click(ui, "fleet-group-by-1", false);
        shell.update(ui, |s, cx| {
            s.route.show_settings();
            cx.notify();
        });
        ui.run_until_parked();
        shell.update(ui, |s, cx| {
            s.route.show_fleet();
            cx.notify();
        });
        ui.run_until_parked();
        wait_for_list(&shell, ui);
        click(ui, "fleet-check-0", false);
        click(ui, "fleet-compare", false);
        expect_targets(&shell, ui, &paths[..2]);
        click(ui, "fleet-review-back", false);
        click(ui, "fleet-group-by-0", false);
        assert_eq!(OPENS.get(), 0);
        log::set_max_level(original);
        shell.read_with(ui, |s, _| {
            let rows = &s.fleet.table.snapshot().rows;
            assert_eq!(rows[1].context_name(), corrected);
            assert_eq!(rows[0].context.checked_at, Some(checked));
            assert_eq!(s.fleet.table.targets().len(), 2);
        });
        click(ui, "fleet-cell-2-1", false);
        click(ui, "fleet-reset-name", false);
        assert_eq!(
            shell.read_with(ui, |s, _| s.fleet.table.preview().unwrap().context_name()),
            "Exporter"
        );
        let saved = settings.fleet_preferences().unwrap();
        assert!(
            saved[&StoreIdentity::new(&paths[1], None)]
                .context
                .correction
                .is_none()
        );
    }
}

#[gpui::test]
fn fleet_context_list_unavailable_stale_and_replaced_targets(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (_root, settings, paths) = create(choice, ["Agent memory", " "]);
        let mut app = cx.clone();
        let (shell, ui) = window(choice, Some(settings), &mut app);
        check_all(&shell, ui, &paths);
        click(ui, "fleet-check-0", false);
        let check = shell.update(ui, |s, _| s.fleet.table.ontology_check());
        let late = check.run(None, &CancelToken::new()).unwrap();
        shell.update(ui, |s, cx| {
            let id = StoreIdentity::new(&paths[0], None);
            s.invalidate_fleet_ontology(id, cx);
            assert_eq!(
                s.fleet.table.apply_checks(late),
                [StoreIdentity::new(&paths[1], None)]
            );
            let mut fresh = Registry::default().scan(&s.fleet.sources);
            fresh.rows[1].status = Status::WriterActive;
            fresh.rows[2].status = Status::Unknown;
            s.receive_fleet(fresh, cx);
            let rows = &s.fleet.table.snapshot().rows;
            assert!(
                context::details(&rows[0])
                    .starts_with("Needs fresh check · Previously Agent Memory")
            );
            assert!(
                context::details(&rows[1])
                    .starts_with("Busy · Writer active · Previously Agent Memory")
            );
            assert!(
                context::details(&rows[2]).contains("Check failed · Writer state is unavailable.")
            );
            assert!(rows[..3].iter().all(|r| r.context.group_name().is_none()));
        });
        ui.run_until_parked();
        click(ui, "fleet-compare", false);
        expect_targets(&shell, ui, &paths[..2]);
        shell.update(ui, |s, cx| {
            let mut next = Registry::default().scan(&s.fleet.sources);
            next.rows.remove(0);
            s.receive_fleet(next, cx);
        });
        ui.run_until_parked();
        click(ui, "fleet-review-start", false);
        shell.read_with(ui, |s, _| {
            assert!(s.fleet.tool.is_none());
            assert!(
                s.fleet
                    .notice
                    .as_ref()
                    .unwrap()
                    .contains("selection changed")
            );
            assert_eq!(s.fleet.table.targets()[0].path, paths[1]);
            assert!(s.workspace().is_empty());
        });
    }
}

#[gpui::test]
fn fleet_context_list_ontology_status_and_matching_names_have_independent_actions(
    cx: &mut TestAppContext,
) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let (_root, settings, paths) = create(choice, ["No ontology", "“No ontology”"]);
        let mut app = cx.clone();
        let (shell, ui) = window(choice, Some(settings), &mut app);
        check_all(&shell, ui, &paths);

        let headings = ["“No ontology”", "““No ontology””", "No ontology"];
        let folds = |ui: &mut VisualTestContext| {
            shell.read_with(ui, |s, _| {
                let groups: Vec<_> = s
                    .fleet
                    .table
                    .entries()
                    .iter()
                    .filter_map(|entry| match entry {
                        Entry::Group { key, collapsed, .. } => Some((key.heading(), *collapsed)),
                        Entry::Store(_) => None,
                    })
                    .collect();
                assert!(
                    groups[1..]
                        .iter()
                        .map(|(heading, _)| heading.as_str())
                        .eq(headings)
                );
                [groups[1].1, groups[2].1, groups[3].1]
            })
        };
        for (i, (heading, checkbox)) in [
            ("fleet-group-name-3", "fleet-check-3"),
            ("fleet-group-name-5", "fleet-check-5"),
            ("fleet-group-name-7", "fleet-check-7"),
        ]
        .into_iter()
        .enumerate()
        {
            click(ui, heading, false);
            assert_eq!(folds(ui), std::array::from_fn(|j| i == j));
            click(ui, checkbox, false);
            shell.read_with(ui, |s, _| {
                assert!(
                    s.fleet
                        .table
                        .targets()
                        .iter()
                        .map(|row| &row.path)
                        .eq(&paths[2..=i + 2])
                );
            });
            click(ui, heading, false);
            assert_eq!(folds(ui), [false; 3]);
        }
        click(ui, "fleet-compare", false);
        expect_targets(&shell, ui, &paths[2..]);
    }
}
