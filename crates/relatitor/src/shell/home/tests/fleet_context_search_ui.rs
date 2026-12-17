//! Local synthetic snapshots and a recorded embedding. No external calls.
use super::super::tests::{Temp, click, window};
use super::*;
use crate::shell::store;
use gpui::{TestAppContext, VisualTestContext, size};
use relatitor_core::{
    engine::RelateEngine,
    fleet::{Registry, Sources, evidence, table::GroupBy},
    model::{Embedding, RecordedClient, RecordedReply, RecordedRequest, Usage},
    session::{Location, Session},
    settings::{FleetEdit, SecretKey, SecretValue, SettingsStore, ThemeChoice},
    shell::{DatabaseTab, Mode, Scope, Selected},
};
use std::fs;
use store::{AGENT_QUERY, AGENT_VECTOR};

struct Example<'a> {
    _dir: Temp,
    settings: SettingsStore,
    registry: Registry,
    sources: Sources,
    shell: Entity<Shell>,
    ui: &'a mut VisualTestContext,
}

fn example(choice: ThemeChoice, app: &mut TestAppContext) -> Example<'_> {
    let temp = Temp(std::env::temp_dir().join(format!(
        "relatitor-investigate-{choice:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    fs::create_dir(&temp.0).unwrap();
    let dir = temp.0.join("agents");
    let stores = store::agent_context(&dir).unwrap();
    // Two independent contexts cite the same decision.
    fs::copy(&stores.docs, dir.join("other.rl")).unwrap();
    let settings = SettingsStore::at(temp.0.join("settings"));
    let mut registry = Registry::default();
    let sources = Sources {
        watched_folders: vec![dir],
        ..Default::default()
    };
    let mut snapshot = registry.scan(&sources);
    assert_eq!(snapshot.rows.len(), 4);
    for i in [0, 2] {
        let row = &mut snapshot.rows[i];
        let reader = Session::open_snapshot(&RelateEngine, &Location::path(&row.path)).unwrap();
        let mapping = evidence::inspect(&reader)
            .wait()
            .unwrap()
            .suggestions
            .remove(0)
            .mapping;
        row.context.correction = Some(if i == 0 { "Docs" } else { "Other agent" }.into());
        settings.save_fleet_edit(&row.identity(), &row.context, FleetEdit::Name);
        settings.save_fleet_edit(
            &row.identity(),
            &row.context,
            FleetEdit::Mapping(Some(mapping)),
        );
    }
    settings.flush().unwrap();
    let secrets = AppSecrets::memory();
    secrets
        .secrets
        .set(
            SecretKey::ApiKey(ModelProvider::OpenAi),
            &SecretValue::new("recorded only"),
        )
        .unwrap();
    app.update(|cx| cx.set_global(secrets));
    let (shell, ui) = window(choice, Some(settings.clone()), app);
    shell.update(ui, |s, cx| {
        s.fleet.replace(snapshot, cx);
        let table = &mut s.fleet.table;
        for i in 0..4 {
            table.click(i, true, false);
        }
        let checks = table
            .ontology_check()
            .run(None, &CancelToken::new())
            .unwrap();
        table.apply_checks(checks);
        table.clear_selection();
        s.fleet.group(GroupBy::Ontology, cx);
    });
    ui.run_until_parked();
    Example {
        _dir: temp,
        registry,
        sources,
        settings,
        shell,
        ui,
    }
}

impl Example<'_> {
    fn read<T>(&mut self, f: impl FnOnce(&Investigation) -> T) -> T {
        self.shell
            .read_with(self.ui, |s, _| f(s.fleet.investigation().unwrap()))
    }

    fn click(&mut self, selector: &'static str) {
        click(self.ui, selector, false);
    }

    fn wait(&mut self) {
        for _ in 0..500 {
            self.ui.executor().advance_clock(Duration::from_millis(60));
            self.ui.run_until_parked();
            if !self.read(Investigation::busy) {
                return;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        panic!("search did not finish");
    }

    fn scroll(&mut self, index: usize) {
        self.shell.update(self.ui, |s, cx| {
            s.fleet.investigation().unwrap().list.scroll_to(index);
            cx.notify();
        });
        self.ui.run_until_parked();
    }

    fn record(&mut self) -> Arc<RecordedClient> {
        let recorded = Arc::new(RecordedClient::new([RecordedReply::Embedding(Embedding {
            vector: AGENT_VECTOR.to_vec(),
            usage: Usage::default(),
        })]));
        self.shell.update(self.ui, |s, _| {
            s.fleet.investigation_mut().unwrap().client = recorded.clone();
        });
        recorded
    }

    fn search(&mut self) {
        self.click("fleet-search");
        assert!(self.ui.debug_bounds("fleet-target-0").is_some());
        self.read(|tab| assert!(tab.run.is_none()));
        self.click("fleet-search-text");
        self.ui.simulate_input(AGENT_QUERY);
        self.ui.run_until_parked();
        self.click("fleet-search-local");
        self.wait();
    }
}

#[gpui::test]
fn passages_first_keeps_matches_and_coverage_independent(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    let tree = |ui: &mut VisualTestContext| ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        // The three release stores plus a fourth, skipped, context.
        let busy = demo.sources.watched_folders[0].join("other.rl");
        let _writer = relate::Database::open(busy.to_str().unwrap()).unwrap();
        demo.click("fleet-check-0");
        demo.click("fleet-check-4");
        demo.click("fleet-search");
        let recorded = demo.record();
        demo.click("fleet-search-text");
        demo.ui.simulate_input(AGENT_QUERY);
        press("enter", demo.ui);
        demo.wait();
        let viewport = demo.ui.debug_bounds("fleet-passages").unwrap();
        let coverage = demo.ui.debug_bounds("fleet-coverage-0").unwrap();
        assert!(viewport.right() <= coverage.left() && coverage.right() <= px(1280.));
        for selector in ["fleet-coverage-1", "fleet-coverage-2", "fleet-coverage-3"] {
            let bounds = demo.ui.debug_bounds(selector).unwrap();
            assert_eq!(coverage.size.width, bounds.size.width);
            assert!(bounds.bottom() <= viewport.bottom());
        }
        for selector in [
            "fleet-passage-1-0",
            "fleet-method-1-0-0",
            "fleet-passage-3-0",
            "fleet-method-3-0-0",
        ] {
            let bounds = demo.ui.debug_bounds(selector).unwrap();
            assert!(
                bounds.left() >= viewport.left() && bounds.right() <= viewport.right(),
                "{selector} {bounds:?}"
            );
            assert!(
                bounds.top() >= viewport.top() && bounds.bottom() <= viewport.bottom(),
                "{selector} {bounds:?}"
            );
        }
        let initial = tree(demo.ui);
        for label in [
            "Docs · 0 matches · Partial",
            "1 match · Partial",
            "Busy · Active writer",
            "Remove export API in 2.4",
            "Task #0 · T-42",
            "Local text · Task.title",
            "Export API compatibility test passed.",
            "TestResult #0 · R-81",
            "Local text · TestResult.result",
        ] {
            assert!(initial.contains(label), "{label}");
        }
        assert!(!initial.contains("limit 25"));
        // Start from the search input and select the task.
        press("tab tab tab tab tab space", demo.ui);
        assert_eq!(focused_label(demo.ui), "Deselect");
        let before = demo.ui.debug_bounds("fleet-passage-1-0").unwrap();
        demo.click("fleet-coverage-toggle-1");
        assert!(focused_label(demo.ui).starts_with("Hide coverage for "));
        let lines = tree(demo.ui);
        assert!(lines.contains("limit 25") && lines.contains("No vector index"));
        assert!(
            lines.contains("Readiness unchecked")
                && !lines.contains("Search by meaning unavailable")
        );
        assert!(demo.ui.debug_bounds("fleet-fields-1").is_some());
        assert_eq!(
            demo.ui.debug_bounds("fleet-coverage-1").unwrap().size.width,
            coverage.size.width
        );
        press("space", demo.ui);
        assert!(focused_label(demo.ui).starts_with("Show coverage for "));
        press("enter", demo.ui);
        assert_eq!(demo.ui.debug_bounds("fleet-passage-1-0").unwrap(), before);
        press("tab enter", demo.ui);
        assert_eq!(focused_label(demo.ui), "Show in graph");
        let focus = demo.ui.update(|w, cx| w.focused(cx).unwrap());
        press("enter", demo.ui);
        demo.wait();
        demo.shell.read_with(demo.ui, |s, _| {
            assert_eq!(s.route.tab(), DatabaseTab::Explore)
        });
        demo.click("fleet-graph-back");
        assert!(demo.ui.update(|w, _| focus.is_focused(w)));
        assert_eq!(demo.ui.debug_bounds("fleet-passage-1-0").unwrap(), before);
        assert!(demo.ui.debug_bounds("fleet-fields-1").is_some());
        demo.read(|tab| {
            assert_eq!(tab.selected.len(), 1);
            assert_eq!(tab.selected[0].db, 1);
        });
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn identifier_search_uses_keys_in_one_context_without_sending_text(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        let recorded = demo.record();
        demo.click("fleet-search-text");
        demo.ui.simulate_input("T-42");
        press("enter", demo.ui);
        demo.wait();
        demo.read(|tab| {
            let db = &tab.run.as_ref().unwrap().databases()[0];
            assert_eq!(db.state, State::Empty);
            assert!(
                db.report
                    .as_ref()
                    .unwrap()
                    .omitted
                    .contains(&evidence::Field::new("Task", "id"))
            );
        });
        // Local, review, passage list, coverage list, disclosure.
        press("tab tab tab tab tab enter", demo.ui);
        // Evidence, meaning, uncovered fields.
        press("tab tab tab enter", demo.ui);
        let panel = demo
            .ui
            .debug_bounds("fleet-fields-panel")
            .expect("field picker");
        assert!(panel.left() >= px(0.) && panel.right() <= px(1280.));
        assert!(panel.top() >= px(0.) && panel.bottom() <= px(800.));
        press("escape", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-fields-panel").is_none());
        press("enter", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-fields-panel").is_some());
        press("tab", demo.ui);
        demo.ui.simulate_input("task.ID");
        demo.ui.run_until_parked();
        press("tab space", demo.ui);
        press("tab enter", demo.ui);
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-fields-panel").is_none());
        assert!(demo.ui.debug_bounds("fleet-hit-0-0").is_some());
        demo.read(|tab| {
            let db = &tab.run.as_ref().unwrap().databases()[0];
            let report = db.report.as_ref().unwrap();
            assert_eq!(db.state, State::Partial);
            assert_eq!(report.hits[0].passage, "T-42");
            assert!(matches!(
                &report.hits[0].reasons[..],
                [Reason::Text {field, ..}] if *field == evidence::Field::new("Task", "id")
            ));
            assert_eq!(
                report.text.last().unwrap().limit,
                relatitor_core::search::FALLBACK_HITS
            );
            assert!(tab.overrides.is_empty());
            assert!(tab.pending_send.is_none());
        });
        // A second scan's queued reply cannot attach to changed text.
        demo.click("fleet-fields-0");
        press("tab", demo.ui);
        demo.ui.simulate_input("status");
        demo.ui.run_until_parked();
        press("tab space", demo.ui);
        press("tab enter", demo.ui);
        assert!(demo.read(Investigation::busy));
        demo.click("fleet-search-text");
        demo.ui.simulate_input("x");
        demo.wait();
        demo.read(|tab| {
            let db = &tab.run.as_ref().unwrap().databases()[0];
            assert_eq!(db.state, State::Stopped);
            let report = db.report.as_ref().unwrap();
            assert!(
                report
                    .omitted
                    .contains(&evidence::Field::new("Task", "status"))
            );
            assert_eq!(report.hits[0].passage, "T-42");
        });
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn evidence_routes_compare_one_decision_and_cite_the_selected_origin(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    let mapped = "Mapped source · Statement #0 · S-1 —EXTRACTED_FROM→ Message #1 · M-8 —CITES→ Decision #2 · D-17";
    let direct = "Direct hit · Decision #2 · D-17";
    let tree = |cx: &mut VisualTestContext| cx.update(|w, _| w.debug_a11y_tree_json().unwrap());
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        let recorded = demo.record();
        demo.click("fleet-search-text");
        demo.ui.simulate_input("2.4");
        press("enter", demo.ui);
        demo.wait();
        demo.click("fleet-select-0-0-path-0-1");
        demo.scroll(1);
        demo.click("fleet-select-0-1");
        demo.click("fleet-search-compare");
        let comparison = tree(demo.ui);
        assert!(comparison.contains("1 record · 2 occurrences"));
        assert!(comparison.contains("same node in this snapshot"));
        assert!(!comparison.contains("Shared reference"));
        assert!(comparison.contains(mapped) && comparison.contains(direct));
        assert!(demo.ui.debug_bounds("fleet-comparison-1").is_none());
        for selector in ["fleet-origin-0", "fleet-origin-1"] {
            let bounds = demo.ui.debug_bounds(selector).unwrap();
            assert!(bounds.left() >= px(0.) && bounds.right() <= px(1280.));
            assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(800.));
        }

        demo.click("fleet-origin-details-0");
        assert!(demo.ui.debug_bounds("fleet-origin-passage-0").is_some());
        assert!(demo.ui.debug_bounds("fleet-origin-passage-1").is_none());
        press("tab tab tab tab space", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-origin-passage-0").is_some());
        assert!(demo.ui.debug_bounds("fleet-origin-passage-1").is_some());
        press("tab tab enter", demo.ui);
        assert_eq!(
            demo.read(Investigation::citation_route).as_deref(),
            Some(direct)
        );
        // A citation disables both same-store task buttons.
        press("shift-tab shift-tab shift-tab enter", demo.ui);
        assert_eq!(
            demo.read(Investigation::citation_route).as_deref(),
            Some(mapped)
        );
        press("shift-tab shift-tab space", demo.ui);
        press("tab tab tab space", demo.ui);
        assert!(demo.ui.debug_bounds("fleet-origin-passage-0").is_none());
        assert!(demo.ui.debug_bounds("fleet-origin-passage-1").is_none());

        demo.click("fleet-results-back");
        demo.click("fleet-jump-1");
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-compare");
        let comparison = tree(demo.ui);
        assert!(comparison.contains("2 records · 3 occurrences"));
        assert!(!comparison.contains("Shared reference"));
        let task = demo.ui.debug_bounds("fleet-task-2").unwrap();
        assert!(task.bottom() <= px(800.), "{task:?}");
        demo.click("fleet-task-2");
        demo.read(|tab| assert!(tab.task_record().is_some(), "{task:?}"));
        demo.click("fleet-clarify");
        demo.wait();
        demo.read(|tab| {
            assert!(
                matches!(tab.page, Page::Clarification(_)),
                "{:?}",
                tab.notice
            )
        });
        assert!(tree(demo.ui).contains(&format!("Citation route · {mapped} · Local only")));
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn record_roles_keep_both_references_and_the_selected_route(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};
    let tree = |ui: &mut VisualTestContext| ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
    let citation = "Citation · Docs · Decision #2 · D-17";
    let task = "Task · agents · exporter · Task #0 · T-42";
    let alternative = "Task · agents · exporter · Task #2 · No ID";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        change_store(
            &demo._dir.0.join("agents/exporter.rl"),
            "CREATE (:Task {title: 'Review the 2.4 release and every compatibility test across the whole exporter project before deciding whether to change the public API or retain the old endpoint.', status: 'Proposed'});",
        );
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        let recorded = demo.record();
        demo.click("fleet-search-text");
        demo.ui.simulate_input("2.4");
        press("enter", demo.ui);
        demo.wait();
        demo.click("fleet-select-0-0-path-0-1");
        demo.scroll(1);
        demo.click("fleet-select-0-1");
        demo.click("fleet-jump-1");
        demo.click("fleet-select-1-0");
        demo.scroll(3);
        demo.click("fleet-select-1-1");
        demo.click("fleet-search-compare");
        let initial = tree(demo.ui);
        for label in [
            "3 records · 4 occurrences",
            "Wording",
            "Project",
            "Release",
            "Status",
            "Date",
            "Source",
            "2026-11-30",
            "Open",
            "Proposed",
            "retain the old endpoint.",
        ] {
            assert!(initial.contains(label), "{label}");
        }
        for field in 0..6 {
            let bounds = |ui: &mut VisualTestContext, i| {
                ui.debug_bounds(Box::leak(
                    format!("fleet-field-{i}-{field}").into_boxed_str(),
                ))
                .unwrap()
            };
            let first = bounds(demo.ui, 0);
            let second = bounds(demo.ui, 1);
            let third = bounds(demo.ui, 2);
            assert_eq!(first.top(), second.top());
            assert_eq!(second.top(), third.top());
            assert!(first.right() <= second.left() && second.right() <= third.left());
            assert!(
                third.right() <= px(1280.) && third.bottom() < px(800.),
                "{third:?}"
            );
        }
        // Select the mapped occurrence and the first task by keyboard.
        demo.click("fleet-origin-details-0");
        press("tab tab enter", demo.ui);
        assert!(focused_label(demo.ui).starts_with("Clear citation · Docs · Mapped source"));
        let route = demo.read(Investigation::citation_route).unwrap();
        assert!(route.contains("M-8") && route.contains("D-17"));
        press("tab tab tab tab tab tab tab space", demo.ui);
        assert!(
            focused_label(demo.ui).ends_with("T-42"),
            "{}",
            focused_label(demo.ui)
        );
        let selected = tree(demo.ui);
        assert!(selected.contains(citation) && selected.contains(task));
        press("tab tab tab enter", demo.ui);
        let changed = tree(demo.ui);
        assert!(changed.contains(alternative) && !changed.contains(task));
        assert_eq!(
            demo.read(Investigation::citation_route).as_ref(),
            Some(&route)
        );
        press("shift-tab shift-tab shift-tab enter", demo.ui);
        demo.click("fleet-origin-details-0");
        for width in [620., 1280.] {
            demo.ui.simulate_resize(size(px(width), px(800.)));
            demo.ui.run_until_parked();
            let summary = tree(demo.ui);
            assert!(summary.contains(citation) && summary.contains(task));
            let roles = demo.ui.debug_bounds("fleet-roles").unwrap();
            let add = demo.ui.debug_bounds("fleet-clarify").unwrap();
            let list = demo.ui.debug_bounds("fleet-compare-records").unwrap();
            assert!(roles.right() <= px(width) && roles.bottom() <= list.top());
            assert!(add.right() <= roles.right() && add.bottom() <= roles.bottom());
            if width < 1280. {
                assert!(roles.size.height > add.size.height);
                let first = demo.ui.debug_bounds("fleet-field-0-5").unwrap();
                let second = demo.ui.debug_bounds("fleet-comparison-1").unwrap();
                assert!(first.bottom() <= second.top() && second.right() <= px(width));
            }
        }
        demo.click("fleet-clarify");
        demo.wait();
        assert!(tree(demo.ui).contains(&format!("Citation route · {route} · Local only")));
        assert!(recorded.take_requests().is_empty());
    }
}

#[gpui::test]
fn grouped_search_review_paths_and_comparison(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.ui.simulate_accessibility_activation();
        demo.click("fleet-check-0");
        demo.click("fleet-check-4");
        demo.search();
        assert!(demo.ui.debug_bounds("fleet-coverage-0").is_some());
        demo.read(|tab| {
            let db = tab.run.as_ref().unwrap().databases();
            assert_eq!(db.len(), 4);
            assert_eq!(db[0].state, State::Empty);
            assert!(db[0].report.as_ref().unwrap().partial);
            let task = &db[1].report.as_ref().unwrap().hits[0];
            assert!(task.passage.contains("Remove export API"));
            assert!(matches!(task.reasons[0], Reason::Text { .. }));
            assert_eq!(task.trace.neighbours[0].relationship.rel_type, "ABOUT");
        });
        demo.click("fleet-coverage-toggle-0");
        demo.click("fleet-search-map-0");
        demo.click("fleet-mapping-reuse");
        demo.read(|tab| assert_eq!(tab.overrides.len(), 1));
        let recorded = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-search-disclosure").is_some());
        assert!(demo.ui.debug_bounds("fleet-search-submission").is_some());
        assert!(demo.ui.debug_bounds("fleet-search-send").is_some());
        demo.read(|tab| {
            let Page::Consent(proposal) = &tab.page else {
                panic!("no consent")
            };
            assert_eq!(proposal.text(), AGENT_QUERY);
            assert_eq!(proposal.plan().models(), ["text-embedding-3-small"]);
            assert_eq!(
                proposal.plan().databases()[3].result.as_ref().unwrap_err(),
                &meaning::Issue::NoIndex
            );
        });
        demo.click("fleet-results-back");
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-review");
        demo.wait();
        demo.click("fleet-search-send");
        demo.wait();
        assert!(
            recorded.take_requests()
                == [RecordedRequest::Embedding {
                    model: "text-embedding-3-small".into(),
                    text: AGENT_QUERY.into()
                }]
        );
        demo.read(|tab| {
            let db = tab.run.as_ref().unwrap().databases();
            let docs = &db[0].report.as_ref().unwrap().hits[0];
            assert_eq!(docs.context, "Docs");
            assert!(matches!(docs.reasons[0], Reason::Meaning { rank: 1, .. }));
            assert_eq!(docs.trace.paths[0].outcome, Outcome::Source);
            assert_eq!(docs.trace.paths[0].steps[1].relationship.rel_type, "CITES");
            assert_eq!(db[3].state, State::Partial);
        });
        demo.click("fleet-coverage-toggle-3");
        let checked = demo.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(checked.contains("Search by meaning unavailable · No vector index"));
        assert!(!checked.contains("Readiness unchecked"));
        demo.click("fleet-search-setup-3");
        assert!(demo.ui.debug_bounds("fleet-meaning-issue").is_some());
        demo.click("fleet-setup-close");
        demo.click("fleet-jump-2");
        demo.click("fleet-select-2-0-path-0-1");
        demo.click("fleet-jump-0");
        demo.click("fleet-select-0-0-path-0-1");
        demo.click("fleet-jump-1");
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-compare");
        demo.ui.simulate_resize(size(px(1280.), px(1280.)));
        demo.ui.run_until_parked();
        let comparison = demo.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(comparison.contains("3 records · 3 occurrences"));
        assert!(comparison.contains("Shared reference · Separate records name D-17."));
        assert!(!comparison.contains("same node in this snapshot"));
        demo.click("fleet-cite-0");
        demo.click("fleet-task-2");
        demo.read(|tab| {
            assert_eq!(tab.selected.len(), 3);
            let (source, record) = tab.citation_record().unwrap();
            assert_eq!(record.reference.as_deref(), Some("D-17"));
            assert_eq!(record.release.as_deref(), Some("2.4"));
            assert!(record.date.is_some());
            assert_eq!(record.project.as_deref(), Some("Exporter"));
            let other = tab.selected[1].reference(tab).unwrap();
            assert_eq!(other.key(), source.key());
            assert_ne!(other.origin().path(), source.origin().path());
            assert_eq!(tab.task_record().unwrap().owner().name(), "Task");
        });
        demo.click("fleet-results-back");
        demo.ui.simulate_resize(size(px(1280.), px(800.)));
        demo.click("fleet-jump-2");
        let before = demo.read(|tab| tab.list.first_visible());
        assert!(before > 0);
        demo.click("fleet-inspect-2-0-path-0-1");
        demo.wait();
        let (source, expected) = demo.read(|tab| {
            let (source, record) = tab.citation_record().unwrap();
            (source, Selected::Node(record.node.id.to_string()))
        });
        demo.shell.read_with(demo.ui, |s, _| {
            assert_eq!(s.route.scope(), Scope::Database);
            assert_eq!(s.route.tab(), DatabaseTab::Explore);
            assert_eq!(s.route.selection(), Some(&expected));
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            assert_eq!(
                s.workspace().active().unwrap().database().path(),
                source.origin().path()
            );
        });
        demo.click("fleet-graph-back");
        demo.read(|tab| tab.query.clone())
            .read_with(demo.ui, |input, _| assert_eq!(input.text(), AGENT_QUERY));
        demo.read(|tab| {
            assert_eq!(tab.selected.len(), 3);
            assert_eq!(tab.list.first_visible(), before);
        });
        assert!(
            demo.settings
                .history(&StoreIdentity::new(source.origin().path(), None))
                .unwrap()
                .is_empty()
        );
    }
}

#[gpui::test]
fn single_target_stop_missing_source_and_stale_updates(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-2");
        demo.search();
        demo.read(|tab| assert_eq!(tab.rows.len(), 1));
        // Stop during refresh, before the new run can replace the completed
        // one. A fast reader can already have delivered its report by the
        // time a second simulated click runs.
        demo.shell.update(demo.ui, |s, cx| {
            s.check_search(SearchRequest::Local, cx);
            let job = s.fleet.investigation().unwrap().job.clone().unwrap();
            s.stop_search(cx);
            assert!(job.is_cancelled());
        });
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-coverage-0").is_some());
        assert!(demo.ui.debug_bounds("fleet-hit-0-0").is_some());
        demo.read(|tab| {
            assert!(!tab.busy());
            assert_eq!(
                tab.run.as_ref().unwrap().databases()[0].state,
                State::Partial
            );
        });
        demo.click("fleet-search-local");
        demo.wait();
        let path = demo.read(|tab| tab.rows[0].path.clone());
        fs::rename(&path, path.with_extension("moved")).unwrap();
        demo.click("fleet-inspect-0-0");
        demo.wait();
        demo.read(|tab| assert!(tab.notice.as_deref().unwrap().contains("missing")));
        assert!(
            demo.shell
                .read_with(demo.ui, |s, _| s.workspace().is_empty())
        );
        // Deliver the watcher update before the worker can publish a new run.
        demo.shell.update(demo.ui, |s, cx| {
            s.check_search(SearchRequest::Local, cx);
            assert!(s.fleet.investigation().unwrap().busy());
            s.fleet.replace(Default::default(), cx);
        });
        demo.wait();
        demo.read(|tab| {
            assert!(tab.stale);
            assert!(
                !tab.run.as_ref().unwrap().databases()[0]
                    .report
                    .as_ref()
                    .unwrap()
                    .hits
                    .is_empty()
            );
        });
        demo.click("fleet-search-back");
        assert!(demo.shell.read_with(demo.ui, |s, _| s.fleet.tool.is_none()));
    }
}

#[gpui::test]
fn stop_syncs_completed_hits_into_the_results_list(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        let (row, settings) = (
            demo.read(|tab| tab.rows[0].clone()),
            demo.settings.store_path(),
        );
        let mut run = Run::start(vec![row.into()], Some(&settings), AGENT_QUERY).unwrap();
        // Collect the real report without letting the GPUI poller rebuild the list.
        let until = std::time::Instant::now() + Duration::from_secs(10);
        while run.pending() > 0 {
            assert!(std::time::Instant::now() < until);
            run.poll();
            std::thread::yield_now();
        }
        let pending_check = CancelToken::new();
        demo.shell.update(demo.ui, |s, cx| {
            let tab = s.fleet.investigation_mut().unwrap();
            tab.run = Some(run);
            tab.job = Some(pending_check.clone());
            cx.notify();
        });
        demo.ui.run_until_parked();
        assert!(demo.ui.debug_bounds("fleet-hit-0-0").is_none());
        demo.click("fleet-search-stop");
        assert!(pending_check.is_cancelled());
        assert!(demo.ui.debug_bounds("fleet-hit-0-0").is_some());
        demo.click("fleet-select-0-0");
        demo.read(|tab| assert_eq!(tab.selected.len(), 1));
    }
}

fn change_store(path: &std::path::Path, statement: &str) {
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    store::run_script(&mut db.connect().unwrap(), statement).unwrap();
    db.checkpoint().unwrap();
}

#[gpui::test]
fn setup_rechecks_in_place_and_reviews_the_new_index(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        let docs = demo._dir.0.join("agents/docs.rl");
        change_store(&docs, "DROP INDEX statement_embedding;");
        demo.click("fleet-check-0");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        let original = demo.read(|tab| {
            let Page::Consent(p) = &tab.page else {
                panic!()
            };
            let db = &tab.run.as_ref().unwrap().databases()[0];
            assert_eq!(
                p.plan().databases()[0].result.as_ref().unwrap_err(),
                &meaning::Issue::NoIndex
            );
            db.row.clone()
        });
        demo.click("fleet-review-setup-0");
        assert!(demo.ui.debug_bounds("fleet-meaning-issue").is_some());
        change_store(
            &docs,
            include_str!("../../../../../../fixtures/src/agent-context/docs.cypher")
                .split_once(';')
                .unwrap()
                .0,
        );
        demo.click("fleet-meaning-recheck");
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-meaning-rerun");
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-search-disclosure").is_some());
        demo.read(|tab| {
            let Page::Consent(p) = &tab.page else {
                panic!()
            };
            assert_eq!(p.plan().models(), ["text-embedding-3-small"]);
            assert!(!p.targets()[0].row.same_observation(&original));
            assert_eq!(p.targets()[0].row.context_name(), "Docs");
            assert_eq!(p.targets()[0].row, p.plan().databases()[0].row);
            assert!(p.targets()[0].mapping.is_some());
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].row, original);
        });
        demo.click("fleet-results-back");
        demo.read(|tab| assert_eq!(tab.run.as_ref().unwrap().databases()[0].row, original));
        demo.click("fleet-search-review");
        demo.wait();
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-send");
        demo.wait();
        assert!(
            recorded.take_requests()
                == [RecordedRequest::Embedding {
                    model: "text-embedding-3-small".into(),
                    text: AGENT_QUERY.into()
                }]
        );
        demo.read(|tab| {
            let db = tab.run.as_ref().unwrap().databases();
            for (i, name) in [(0, "Docs"), (2, "Other agent")] {
                let hit = &db[i].report.as_ref().unwrap().hits[0];
                assert_eq!(hit.context, name);
                assert_eq!(hit.origin.path(), db[i].row.path);
                assert!(matches!(hit.reasons[0], Reason::Meaning { rank: 1, .. }));
            }
        });
    }
}

#[gpui::test]
fn late_send_cannot_replace_a_new_local_search_or_renew_consent(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        demo.shell.update(demo.ui, |s, cx| {
            s.approve_meaning(cx);
            assert!(s.fleet.investigation().unwrap().pending_send.is_some());
            s.check_search(SearchRequest::Local, cx);
        });
        demo.wait();
        demo.read(|tab| {
            assert!(matches!(tab.page, Page::Results));
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
        });
        demo.click("fleet-search-review");
        demo.wait();
        assert!(demo.ui.debug_bounds("fleet-search-disclosure").is_some());
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-send");
        demo.wait();
        assert_eq!(recorded.take_requests().len(), 1);
        demo.read(|tab| {
            assert_eq!(
                tab.run.as_ref().unwrap().databases()[0]
                    .report
                    .as_ref()
                    .unwrap()
                    .hits
                    .len(),
                1
            )
        });
    }
}

#[gpui::test]
fn replaced_store_cannot_receive_consent_or_replace_results(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-0");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-review");
        demo.wait();
        let path = demo.read(|tab| tab.rows[0].path.clone());
        // A transient writer observation withdraws consent even if the
        // writer has gone away by the time the user would press Send.
        demo.shell.update(demo.ui, |s, cx| {
            let mut snapshot = Registry::default().scan(&Sources {
                watched_folders: vec![path.parent().unwrap().to_owned()],
                ..Default::default()
            });
            snapshot
                .rows
                .iter_mut()
                .find(|r| r.path == path)
                .unwrap()
                .status = relatitor_core::fleet::Status::WriterActive;
            s.fleet.replace(snapshot, cx);
        });
        demo.ui.run_until_parked();
        demo.read(|tab| assert!(matches!(tab.page, Page::Results)));
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-review");
        demo.wait();
        // A watcher update can also arrive after Send, before the UI
        // receives the worker's final check. The file itself stays ready.
        demo.shell.update(demo.ui, |s, cx| {
            s.approve_meaning(cx);
            assert!(s.fleet.investigation().unwrap().busy());
            s.fleet.check_investigation_selection(true);
            assert!(!s.fleet.investigation().unwrap().busy());
        });
        demo.ui.run_until_parked();
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-review");
        demo.wait();
        let old = path.with_extension("old");
        fs::rename(&path, &old).unwrap();
        fs::copy(old, &path).unwrap();
        demo.click("fleet-search-send");
        demo.wait();
        assert!(recorded.take_requests().is_empty());
        demo.read(|tab| {
            assert!(tab.notice.as_ref().unwrap().contains("changed"));
            assert_eq!(tab.selected.len(), 1);
            assert!(tab.selected[0].reference(tab).is_ok());
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
        });
    }
}

#[gpui::test]
fn watcher_drops_one_pending_read_and_keeps_the_other_hit_usable(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        demo.click("fleet-search-text");
        demo.ui.simulate_input(AGENT_QUERY);
        let rows = demo.read(|tab| tab.rows.clone());
        let docs = &rows[0].path;
        let away = docs.with_extension("away");
        let sources = Sources {
            watched_folders: vec![docs.parent().unwrap().to_owned()],
            ..Default::default()
        };
        let mut registry = Registry::default();
        registry.scan(&sources);
        fs::rename(docs, &away).unwrap();
        let removed = registry.scan(&sources);
        // Hold both the refresh callback and the GPUI poller until the
        // watcher has reported the disappearance and the same file's return.
        demo.shell.update(demo.ui, |s, cx| {
            s.check_search(SearchRequest::Local, cx);
            assert!(s.fleet.investigation().unwrap().busy());
            s.fleet.replace(removed, cx);
            fs::rename(&away, docs).unwrap();
            s.fleet.replace(registry.scan(&sources), cx);
            assert_eq!(s.fleet.table.selected().len(), 1);
            assert!(s.fleet.investigation().unwrap().busy());
        });
        demo.wait();
        let check = |tab: &Investigation| {
            assert!(!tab.stale);
            assert_eq!(tab.rows, rows);
            let db = tab.run.as_ref().unwrap().databases();
            assert_eq!(db.len(), 2);
            assert_eq!(db[0].row.path, *docs);
            assert_eq!(db[0].row.context_name(), "Docs");
            assert!(matches!(&db[0].state, State::Failed(reason) if !reason.is_empty()));
            assert!(db[0].report.is_none());
            let hit = &db[1].report.as_ref().unwrap().hits[0];
            assert_eq!(hit.origin.path(), rows[1].path);
            assert_eq!(hit.context, rows[1].context_name());
            assert!(hit.passage.contains("Remove export API"));
        };
        demo.read(check);
        demo.click("fleet-search-local");
        demo.wait();
        demo.read(check);
        demo.click("fleet-jump-1");
        demo.click("fleet-select-1-0");
        demo.read(|tab| assert!(tab.selected[0].reference(tab).is_ok()));
        demo.click("fleet-inspect-1-0");
        demo.wait();
        demo.shell.read_with(demo.ui, |s, _| {
            assert_eq!(s.route.tab(), DatabaseTab::Explore);
            assert_eq!(
                s.workspace().active().unwrap().database().path(),
                rows[1].path
            );
        });
    }
}

#[gpui::test]
fn delayed_writer_update_does_not_withdraw_a_fresh_search(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        let rows = demo.read(|tab| tab.rows.clone());
        let writer = relate::Database::open(rows[1].path.to_str().unwrap()).unwrap();
        let delayed = demo.registry.scan(&demo.sources);
        assert_eq!(delayed.rows[1].status, Status::WriterActive);
        drop(writer);

        // A second writer is first observed after launch. Deliver both
        // snapshots before GPUI polls either reader's reply.
        let _writer = relate::Database::open(rows[0].path.to_str().unwrap()).unwrap();
        demo.shell.update(demo.ui, |s, cx| {
            let targets = rows.into_iter().map(Target::from).collect();
            s.fleet.investigation_mut().unwrap().start(
                Run::start(targets, None, AGENT_QUERY),
                AGENT_QUERY.into(),
                cx,
            );
            s.fleet.replace(delayed, cx);
            let current = demo.registry.scan(&demo.sources);
            assert_eq!(current.rows[0].status, Status::WriterActive);
            assert_eq!(current.rows[1].status, Status::Idle);
            s.fleet.replace(current, cx);
            let run = s.fleet.investigation().unwrap().run.as_ref().unwrap();
            assert_eq!(run.databases()[0].state, State::Busy);
            assert_eq!(run.databases()[1].state, State::Waiting);
        });
        demo.wait();
        demo.read(|tab| {
            let db = tab.run.as_ref().unwrap().databases();
            let hit = &db[1].report.as_ref().unwrap().hits[0];
            assert!(hit.passage.contains("Remove export API"));
        });
    }
}

#[gpui::test]
fn watcher_rejects_a_late_read_only_for_the_removed_store(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.click("fleet-search");
        // The files remain readable. Deliver the snapshot after starting
        // both readers but before the first GPUI poll of their replies.
        let settings = demo.settings.store_path();
        demo.shell.update(demo.ui, |s, cx| {
            let mut snapshot = s.fleet.table.snapshot().clone();
            let tab = s.fleet.investigation_mut().unwrap();
            let targets = tab.rows.iter().cloned().map(Target::from).collect();
            tab.start(
                Run::start(targets, Some(&settings), AGENT_QUERY),
                AGENT_QUERY.into(),
                cx,
            );
            assert_eq!(tab.run.as_ref().unwrap().pending(), 2);
            snapshot.rows.retain(|row| row.path != tab.rows[0].path);
            s.fleet.replace(snapshot, cx);
            let run = s.fleet.investigation().unwrap().run.as_ref().unwrap();
            assert_eq!(run.pending(), 1);
            assert!(matches!(run.databases()[0].state, State::Failed(_)));
        });
        demo.wait();
        demo.read(|tab| {
            let db = tab.run.as_ref().unwrap().databases();
            assert!(matches!(db[0].state, State::Failed(_)));
            assert!(db[0].report.is_none());
            let hit = &db[1].report.as_ref().unwrap().hits[0];
            assert_eq!(hit.origin.path(), tab.rows[1].path);
        });
    }
}

#[gpui::test]
fn watcher_withdraws_a_pending_send_without_losing_completed_hits(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-review");
        demo.wait();
        let docs = demo.read(|tab| tab.rows[0].path.clone());
        let mut snapshot = demo
            .shell
            .read_with(demo.ui, |s, _| s.fleet.table.snapshot().clone());
        snapshot.rows.retain(|row| row.path != docs);
        demo.shell.update(demo.ui, |s, cx| {
            s.approve_meaning(cx);
            assert!(s.fleet.investigation().unwrap().pending_send.is_some());
            s.fleet.replace(snapshot, cx);
        });
        demo.wait();
        assert!(recorded.take_requests().is_empty());
        demo.read(|tab| {
            assert!(!tab.stale);
            assert!(tab.pending_send.is_none());
            assert!(matches!(tab.page, Page::Results));
            assert!(tab.selected[0].reference(tab).is_ok());
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
        });
    }
}

#[gpui::test]
fn a_debounced_writer_withdraws_consent_and_pending_send_until_reviewed(cx: &mut TestAppContext) {
    enum Stage {
        Checking,
        Consent,
        Sending,
    }

    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        demo.click("fleet-select-1-0");
        let recorded = demo.record();
        let original = demo.read(|tab| tab.run.as_ref().unwrap().databases()[0].row.clone());
        for stage in [Stage::Consent, Stage::Sending, Stage::Checking] {
            if !matches!(stage, Stage::Checking) {
                demo.click("fleet-search-review");
                demo.wait();
                assert!(demo.ui.debug_bounds("fleet-search-disclosure").is_some());
            }

            // The watcher sees the writer but publishes only the idle snapshot.
            let writer = relate::Database::open(original.path.to_str().unwrap()).unwrap();
            let busy = demo.registry.scan(&demo.sources);
            assert_eq!(busy.rows[0].status, Status::WriterActive);
            drop(writer);
            let idle = demo.registry.scan(&demo.sources);
            assert_eq!(idle.rows[0].status, Status::Idle);
            assert_eq!(idle.rows[0].metadata, original.metadata);
            demo.shell.update(demo.ui, |s, cx| {
                match stage {
                    Stage::Checking => s.check_search(SearchRequest::Review, cx),
                    Stage::Consent => {}
                    Stage::Sending => {
                        s.approve_meaning(cx);
                        assert!(s.fleet.investigation().unwrap().pending_send.is_some());
                    }
                }
                s.fleet.replace(idle, cx);
                assert!(s.fleet.investigation().unwrap().pending_send.is_none());
            });
            demo.wait();
            assert!(recorded.take_requests().is_empty());
            demo.read(|tab| {
                assert!(matches!(tab.page, Page::Results));
                assert!(tab.notice.as_deref().unwrap().contains("changed"));
                assert_eq!(tab.run.as_ref().unwrap().databases()[0].row, original);
                assert!(tab.selected[0].reference(tab).is_ok());
            });
        }

        demo.click("fleet-search-review");
        demo.wait();
        let repeat = demo.registry.scan(&demo.sources);
        demo.shell.update(demo.ui, |s, cx| {
            s.fleet.replace(repeat, cx);
            let Page::Consent(p) = &s.fleet.investigation().unwrap().page else {
                panic!("an unchanged idle snapshot withdrew fresh consent")
            };
            assert_eq!(p.targets()[0].row.context_name(), "Docs");
            assert!(!p.targets()[0].row.same_observation(&original));
        });
        demo.ui.run_until_parked();
        demo.click("fleet-search-send");
        demo.wait();
        assert!(
            recorded.take_requests()
                == [RecordedRequest::Embedding {
                    model: "text-embedding-3-small".into(),
                    text: AGENT_QUERY.into(),
                }]
        );
    }
}

#[gpui::test]
fn unrelated_watcher_addition_keeps_a_new_stores_approval(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        let dir = demo._dir.0.join("new");
        fs::create_dir(&dir).unwrap();
        let sources = Sources {
            watched_folders: vec![dir.clone()],
            ..Default::default()
        };
        let mut registry = Registry::default();
        assert!(registry.scan(&sources).rows.is_empty());
        let docs = dir.join("docs.rl");
        fs::copy(demo._dir.0.join("agents/docs.rl"), &docs).unwrap();
        demo.shell.update(demo.ui, |s, cx| {
            s.fleet.replace(registry.scan(&sources), cx)
        });
        demo.ui.run_until_parked();
        demo.click("fleet-check-1");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        fs::copy(
            demo._dir.0.join("agents/exporter.rl"),
            dir.join("another.rl"),
        )
        .unwrap();
        demo.shell.update(demo.ui, |s, cx| {
            let snapshot = registry.scan(&sources);
            assert_eq!(snapshot.rows.len(), 2);
            s.fleet.replace(snapshot, cx);
            let Page::Consent(p) = &s.fleet.investigation().unwrap().page else {
                panic!("unrelated database withdrew consent")
            };
            assert!(p.matches(&s.fleet.selected_contexts()));
        });
        demo.ui.run_until_parked();
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-search-send");
        demo.wait();
        assert!(
            recorded.take_requests()
                == [RecordedRequest::Embedding {
                    model: "text-embedding-3-small".into(),
                    text: AGENT_QUERY.into(),
                }]
        );
    }
}

#[gpui::test]
fn missing_context_preserves_other_hits_and_withdraws_send(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut demo = example(theme, &mut app);
        demo.click("fleet-check-1");
        demo.click("fleet-check-2");
        demo.search();
        let recorded = demo.record();
        demo.click("fleet-search-review");
        demo.wait();
        let path = demo.read(|tab| tab.rows[0].path.clone());
        let moved = path.with_extension("moved");
        fs::rename(&path, &moved).unwrap();
        demo.click("fleet-search-send");
        demo.wait();
        assert!(recorded.take_requests().is_empty());
        demo.read(|tab| {
            assert!(tab.notice.as_ref().unwrap().contains("changed"));
            assert_eq!(tab.run.as_ref().unwrap().databases()[0].state, State::Empty);
        });
        demo.click("fleet-search-local");
        demo.wait();
        demo.read(|tab| {
            let db = tab.run.as_ref().unwrap().databases();
            assert_eq!(db.len(), 2);
            assert_eq!(db[0].row.context_name(), "Docs");
            assert!(matches!(&db[0].state, State::Failed(reason) if !reason.is_empty()));
            assert!(db[0].report.is_none());
            let task = &db[1].report.as_ref().unwrap().hits[0];
            assert_eq!(task.origin.path(), db[1].row.path);
            assert!(task.passage.contains("Remove export API"));
            assert_eq!(task.trace.neighbours[0].relationship.rel_type, "ABOUT");
        });
        demo.click("fleet-select-1-0");
        demo.click("fleet-search-review");
        demo.wait();
        demo.read(|tab| {
            let Page::Consent(p) = &tab.page else {
                panic!()
            };
            assert!(p.plan().databases()[0].result.is_err());
            assert!(p.targets()[0].mapping.is_none());
            assert!(tab.selected[0].reference(tab).is_ok());
        });
        assert!(recorded.take_requests().is_empty());
        demo.click("fleet-results-back");
        fs::rename(moved, path).unwrap();
        demo.click("fleet-search-review");
        demo.wait();
        demo.click("fleet-search-send");
        demo.wait();
        assert_eq!(recorded.take_requests().len(), 1);
    }
}
