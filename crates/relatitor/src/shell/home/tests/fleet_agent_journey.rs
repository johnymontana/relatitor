//! Follow the release decision across three independent agent stores. The
//! only injected service is a recorded client, installed before any search.
use super::*;
use crate::shell::registry::registry;
use relatitor_core::{
    fleet::context::State as NameState,
    model::{Embedding, RecordedClient, RecordedReply, RecordedRequest, Usage},
    settings::{SecretKey, SecretValue},
    shell::DatabaseTab,
};
use store::{AGENT_QUERY, AGENT_VECTOR};

const CODING: &str = "Coding agent · Exporter";

fn contexts(choice: ThemeChoice, app: &mut TestAppContext) -> Demo<'_> {
    let root = Temp(std::env::temp_dir().join(format!(
        "fleet-release-{choice:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    fs::create_dir(&root.0).unwrap();
    let watched = root.0.join("agents");
    let stores = store::agent_context(&watched).unwrap();
    let settings = SettingsStore::at(root.0.join("settings"));
    settings.update_app(|s| {
        s.watch_folder(&watched);
    });
    let secrets = AppSecrets::memory();
    secrets
        .secrets
        .set(
            SecretKey::ApiKey(ModelProvider::OpenAi),
            &SecretValue::new("recorded only"),
        )
        .unwrap();
    app.update(|cx| cx.set_global(secrets));
    let (shell, ui) = window(choice, Some(settings), app);
    ui.simulate_resize(size(px(1440.), px(2320.)));
    let mut d = Demo {
        _dir: root,
        docs: stores.docs,
        dest: stores.coding,
        shell,
        ui,
    };
    d.wait("fleet-check-2");
    d.action("fleet.group_ontology");
    d.click("fleet-check-0");
    d.action("fleet.check_names");
    d.wait("fleet-target-2");
    d.shell.read_with(d.ui, |s, _| {
        assert!(s.workspace().is_empty());
        let targets = s.fleet.selected_contexts();
        assert_eq!(targets.len(), 3);
        assert!(
            targets
                .iter()
                .all(|r| r.context.state == NameState::NotChecked)
        );
    });
    d.click("fleet-review-start");
    d.wait("fleet-check-4");
    // Clear the original scope, then choose the named group and add one run.
    d.click("fleet-check-0");
    d.click("fleet-check-4");
    d.click("fleet-cell-2-1");
    d.enter("fleet-name", CODING);
    d.click("fleet-use-name");
    d.click("fleet-check-0");
    d.shell.read_with(d.ui, |s, _| {
        let rows = s.fleet.selected_contexts();
        assert_eq!(rows.len(), 2);
        for (row, version) in rows.iter().zip(["1.2.0", "1.3.0"]) {
            assert_eq!(row.context.group_name(), Some("Agent Memory"));
            assert_eq!(
                row.context.last.as_ref().unwrap().version.as_deref(),
                Some(version)
            );
        }
        assert_eq!(rows[1].context_name(), CODING);
    });
    d.click("fleet-check-4");
    d
}

impl Demo<'_> {
    fn action(&mut self, id: &str) {
        let action = registry().get(id).unwrap().action();
        let focus = self.shell.read_with(self.ui, |s, _| s.focus_handle.clone());
        self.ui.update(|window, cx| {
            window.focus(&focus, cx);
            window.dispatch_action(action, cx);
        });
        self.ui.run_until_parked();
    }

    fn search(&mut self) -> Arc<RecordedClient> {
        self.action("fleet.search_contexts");
        self.wait("fleet-target-2");
        let client = Arc::new(RecordedClient::new([RecordedReply::Embedding(Embedding {
            vector: AGENT_VECTOR.to_vec(),
            usage: Usage::default(),
        })]));
        self.shell.update(self.ui, |s, _| {
            let tab = s.fleet.investigation_mut().unwrap();
            tab.client = client.clone();
            assert!(tab.overrides.is_empty() && tab.run.is_none());
            assert_eq!(tab.rows.len(), 3);
            assert_eq!(tab.rows[0].path, self.docs.canonicalize().unwrap());
            assert_eq!(tab.rows[1].path, self.dest.canonicalize().unwrap());
            assert_eq!(tab.rows[2].context.group_name(), Some("Test Results"));
        });
        self.enter("fleet-search-text", AGENT_QUERY);
        client
    }

    fn results(&mut self, check: impl FnOnce(&[Database])) {
        self.wait("fleet-hit-1-0");
        self.shell.read_with(self.ui, |s, _| {
            let tab = s.fleet.investigation().unwrap();
            assert_eq!(tab.text, AGENT_QUERY);
            check(tab.run.as_ref().unwrap().databases());
        });
    }

    fn map_evidence(&mut self) {
        let client = self.search();
        self.action("fleet.search_local");
        self.results(|db| {
            assert!(db[0].report.as_ref().unwrap().hits.is_empty());
            let test = &db[2].report.as_ref().unwrap().hits[0].trace;
            assert_eq!(test.hit.reference.as_deref(), Some("R-81"));
            assert!(test.hit.field.is_none());
            assert_eq!(test.paths[0].outcome, Outcome::UnknownRoles);
        });
        assert!(client.take_requests().is_empty());
        self.click("fleet-coverage-toggle-0");
        self.click("fleet-search-map-0");
        self.wait("fleet-reason-0-0");
        self.click("fleet-suggestion-0");
        self.click("fleet-mapping-save");
        self.wait("fleet-coverage-toggle-2");
        self.click("fleet-coverage-toggle-2");
        // Correct a saved choice of TestResult.id to TestResult.result.
        self.click("fleet-search-map-2");
        self.wait("fleet-claim-0");
        self.click("fleet-claim-0");
        self.click("fleet-mapping-save");
        self.wait("fleet-search-map-2");
        self.click("fleet-search-map-2");
        self.wait("fleet-mapping-reuse");
        self.shell.read_with(self.ui, |s, _| {
            let tab = s.fleet.investigation().unwrap();
            let custom = &tab.overrides[&tab.rows[2].identity()];
            assert_eq!(
                custom.as_ref().unwrap().claim,
                Field::new("TestResult", "id")
            );
        });
        self.click("fleet-claim-3");
        assert!(self.ui.debug_bounds("fleet-source-0").is_none());
        self.click("fleet-mapping-save");
        self.wait("fleet-search-back");
        self.click("fleet-search-back");
    }

    fn search_by_meaning(&mut self, check: impl FnOnce(&[Database])) {
        // Re-enter from Fleet so the two mappings must come from settings.
        let client = self.search();
        self.action("fleet.review_meaning");
        self.wait("fleet-search-disclosure");
        self.shell.read_with(self.ui, |s, _| {
            let Page::Consent(p) = &s.fleet.investigation().unwrap().page else {
                panic!()
            };
            assert_eq!(p.text(), AGENT_QUERY);
            assert_eq!(p.plan().models(), ["text-embedding-3-small"]);
            let custom = p.targets()[2].mapping.as_ref().unwrap();
            assert_eq!(custom.claim, Field::new("TestResult", "result"));
            assert!(custom.steps.is_empty());
        });
        assert!(client.take_requests().is_empty());
        self.click("fleet-search-send");
        self.results(check);
        assert!(
            client.take_requests()
                == [RecordedRequest::Embedding {
                    model: "text-embedding-3-small".into(),
                    text: AGENT_QUERY.into()
                }]
        );
    }

    fn prepare_draft(&mut self) {
        self.map_evidence();
        self.search_by_meaning(|db| {
            let docs = &db[0].report.as_ref().unwrap().hits[0];
            assert!(matches!(
                &docs.reasons[..],
                [Reason::Meaning { rank: 1, .. }]
            ));
            assert!(docs.passage.contains(EXCERPT));
            let path = &docs.trace.paths[0];
            assert_eq!(path.outcome, Outcome::Source);
            assert_eq!(path.steps.len(), 2);
            let links = [("EXTRACTED_FROM", "M-8"), ("CITES", "D-17")];
            for (step, (kind, id)) in path.steps.iter().zip(links) {
                assert!(step.forward);
                assert_eq!(step.relationship.rel_type, kind);
                assert_eq!(step.record.reference.as_deref(), Some(id));
            }
            let task = &db[1].report.as_ref().unwrap().hits[0];
            assert_eq!(task.context, CODING);
            assert!(matches!(
                &task.reasons[..],
                [Reason::Text { field, .. }] if *field == Field::new("Task", "title")
            ));
            assert_eq!(task.trace.hit.reference.as_deref(), Some("T-42"));
            let test = db[2].report.as_ref().unwrap();
            assert_eq!(db[2].state, State::Partial);
            assert!(matches!(test.meaning, Err(meaning::Issue::NoIndex)));
            let hit = &test.hits[0];
            assert!(matches!(
                &hit.reasons[..],
                [Reason::Text { field, .. }] if *field == Field::new("TestResult", "result")
            ));
            assert!(hit.passage.contains("compatibility test passed"));
            assert_eq!(
                hit.trace.mapping_issue.as_deref(),
                Some("No source role selected.")
            );
            assert_eq!(hit.trace.paths[0].outcome, Outcome::UnknownRoles);
        });
        self.click("fleet-coverage-toggle-2");
        self.click("fleet-search-setup-2");
        self.wait("fleet-meaning-issue");
        self.click("fleet-setup-close");
        self.click("fleet-search-map-2");
        self.wait("fleet-mapping-reuse");
        self.click("fleet-mapping-reuse");
        self.compare_and_cite();
    }

    fn compare_and_cite(&mut self) {
        self.click("fleet-select-0-0-path-0-1");
        self.click("fleet-select-1-0");
        self.click("fleet-select-2-0");
        self.click("fleet-search-compare");
        self.wait("fleet-comparison-2");
        self.click("fleet-cite-0");
        self.click("fleet-task-1");
        self.click("fleet-compare-inspect-0");
        self.wait("fleet-graph-back");
        self.shell.read_with(self.ui, |s, _| {
            let (source, record) = s.fleet.investigation().unwrap().citation_record().unwrap();
            assert_eq!(record.reference.as_deref(), Some("D-17"));
            assert_eq!(record.project.as_deref(), Some("Exporter"));
            assert_eq!(record.release.as_deref(), Some("2.4"));
            assert!(record.date.is_some());
            assert_eq!(s.route.tab(), DatabaseTab::Explore);
            assert_eq!(
                s.route.selection(),
                Some(&Selected::Node(record.node.id.to_string().into()))
            );
            assert_eq!(
                s.workspace().active().unwrap().database().path(),
                source.origin().path()
            );
        });
        self.click("fleet-graph-back");
        self.wait("fleet-comparison-2");
        self.shell.read_with(self.ui, |s, cx| {
            let tab = s.fleet.investigation().unwrap();
            assert_eq!(tab.query.read(cx).text(), AGENT_QUERY);
            assert_eq!(tab.selected.len(), 3);
            assert!(tab.citation_record().is_some() && tab.task_record().is_some());
        });
        self.action("fleet.clarify");
        self.wait("clarification-wording");
        self.map(WORDING);
    }
}

#[gpui::test]
fn commit_and_read_after_source_deletion(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = contexts(theme, &mut app);
        let original = fs::read(&d.docs).unwrap();
        let task = fleet::one(&fleet::open(&d.dest), fleet::TASK);
        d.prepare_draft();
        d.preview();
        let citation = d.shell.read_with(d.ui, |s, _| {
            let Page::Clarification(form) = &s.fleet.investigation().unwrap().page else {
                panic!()
            };
            assert_eq!(form.task.value(), &task);
            let Step::Preview(review) = &form.step else {
                panic!()
            };
            let cite = &review.draft().citation;
            assert_eq!(cite.excerpt(), EXCERPT);
            assert!(cite.reference().ends_with("Decision D-17"));
            assert_eq!(review.mapping().link.rel_type, "ABOUT");
            assert!(!review.mapping().link.forward);
            cite.reference().to_owned()
        });
        d.click("clarification-stage");
        d.wait("edit-checks");
        d.shell.read_with(d.ui, |s, _| {
            let id = s.workspace().active_id().unwrap();
            let stage = s.edits.stage(id).unwrap();
            assert_eq!(stage.len(), 2);
            assert_eq!(stage.group(0), stage.group(1));
            assert!(s.edits.validation(id).unwrap().problems().is_empty());
        });
        assert_eq!(d.count(), Value::Integer(1));
        d.action("edit.commit");
        d.wait("clarification-receipt");
        assert_eq!(fs::read(&d.docs).unwrap(), original);
        fs::remove_file(&d.docs).unwrap();
        d.click("clarification-check-source");
        d.wait("clarification-source-unavailable");
        d.wait("clarification-retained");
        assert_eq!(d.count(), Value::Integer(2));
        let (note, _, _) = d.committed(task, citation);
        d.click("clarification-inspect-note");
        d.wait("inspector-node");
        d.shell.read_with(d.ui, |s, _| {
            assert_eq!(
                s.route.selection(),
                Some(&Selected::Node(note.to_string().into()))
            );
        });
    }
}

#[gpui::test]
fn busy_test_run_keeps_decision_and_task_usable(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = contexts(theme, &mut app);
        d.map_evidence();
        let test = d.docs.with_file_name("run-81.rl");
        let writer = relate::Database::open(test.to_str().unwrap()).unwrap();
        d.search_by_meaning(|db| {
            assert_eq!(db[2].state, State::Busy);
            assert!(db[2].report.is_none());
            assert_eq!(
                db[1].report.as_ref().unwrap().hits[0]
                    .trace
                    .hit
                    .reference
                    .as_deref(),
                Some("T-42")
            );
        });
        d.click("fleet-select-0-0-path-0-1");
        d.click("fleet-select-1-0");
        d.click("fleet-search-compare");
        d.wait("fleet-comparison-1");
        d.click("fleet-results-back");
        drop(writer);
        d.action("fleet.search_local");
        d.results(|db| {
            assert_eq!(db[2].row.path, test.canonicalize().unwrap());
            let hit = &db[2].report.as_ref().unwrap().hits[0];
            assert_eq!(hit.trace.hit.reference.as_deref(), Some("R-81"));
            assert_eq!(hit.trace.hit.field.as_ref().unwrap().property, "result");
        });
    }
}

#[gpui::test]
fn replaced_target_refuses_the_reviewed_edit(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = contexts(theme, &mut app);
        d.prepare_draft();
        d.preview();
        let old = d.dest.with_extension("original");
        fs::rename(&d.dest, &old).unwrap();
        fs::copy(&old, &d.dest).unwrap();
        d.click("clarification-stage");
        d.wait("fleet-graph-back");
        d.shell.read_with(d.ui, |s, _| {
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
            assert!(
                s.status
                    .message(s.route())
                    .unwrap()
                    .text
                    .contains("could not be verified")
            );
            assert!(s.edits.stage(s.workspace().active_id().unwrap()).is_none());
        });
        assert_eq!(fs::read(old).unwrap(), fs::read(&d.dest).unwrap());
    }
}

#[gpui::test]
fn decline_then_save_types_and_discard_the_note(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = contexts(theme, &mut app);
        d.prepare_draft();
        let before = fs::read(&d.dest).unwrap();
        d.click("clarification-propose");
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.click("ontology-dismiss");
        d.wait("clarification-types-review");
        assert_eq!(fs::read(&d.dest).unwrap(), before);
        d.shell.read_with(d.ui, |s, cx| {
            let Page::Clarification(form) = &s.fleet.investigation().unwrap().page else {
                panic!()
            };
            assert_eq!(form.wording.read(cx).text(), WORDING);
            assert_eq!(form.excerpt.read(cx).text(), EXCERPT);
            assert!(s.edits.stage(form.id).is_none());
        });
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.confirm_types_and_discard();
        assert_eq!(d.count(), Value::Integer(1));
    }
}

#[gpui::test]
fn close_destination_keeps_clarification_draft(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = contexts(theme, &mut app);
        d.prepare_draft();
        let path = fs::canonicalize(&d.dest).unwrap();
        let before = fs::read(&path).unwrap();
        let (destination, other, reference) = d.shell.read_with(d.ui, |s, cx| {
            let Page::Clarification(form) = &s.fleet.investigation().unwrap().page else {
                panic!("expected the clarification draft");
            };
            (
                form.id,
                s.workspace()
                    .iter()
                    .map(|db| db.id())
                    .find(|id| *id != form.id)
                    .unwrap(),
                form.reference.read(cx).text().to_owned(),
            )
        });

        d.click("clarification-propose");
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.shell.update(d.ui, |s, cx| s.close_database(other, cx));
        d.wait("clarification-types");

        // Close during the diff, then during loading on the next attempt.
        for loading in [false, true] {
            d.shell.update(d.ui, |s, cx| {
                if loading {
                    s.advance_clarification(cx);
                }
                let id = s.workspace().active_id().unwrap();
                s.close_database(id, cx);
                assert!(s.edits.stage(id).is_none());
            });
            d.wait("clarification-reselect");
            for _ in 0..400 {
                d.ui.executor().advance_clock(Duration::from_millis(60));
                d.ui.run_until_parked();
                if d.shell
                    .read_with(d.ui, |s, _| s.workspace().find(&path).is_none())
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            d.shell.read_with(d.ui, |s, cx| {
                let tab = s.fleet.investigation().unwrap();
                let Page::Clarification(form) = &tab.page else {
                    panic!("expected the retained draft");
                };
                assert!(
                    tab.notice
                        .as_deref()
                        .unwrap()
                        .contains("Select the destination")
                );
                assert!(matches!(form.step, Step::Destination));
                assert_eq!(form.wording.read(cx).text(), WORDING);
                assert_eq!(form.reference.read(cx).text(), reference);
                assert_eq!(form.excerpt.read(cx).text(), EXCERPT);
                assert!(s.workspace().find(&path).is_none());
            });
            assert_eq!(fs::read(&d.dest).unwrap(), before);

            d.click("clarification-reselect");
            d.wait("clarification-map");
            d.shell.read_with(d.ui, |s, _| {
                assert_ne!(s.workspace().find(&path), Some(destination));
            });
            d.click("clarification-map");
            d.wait("clarification-propose");
            d.click("clarification-propose");
            d.wait("clarification-types-review");
        }
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.click("ontology-dismiss");
        d.wait("clarification-types-review");
        assert_eq!(fs::read(&d.dest).unwrap(), before);
    }
}
