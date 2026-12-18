//! Exercise Fleet's separate confirmation with disposable destination stores.
use crate::shell::fleet_test as fleet;
use crate::shell::store;

use std::{cell::Cell, fs, rc::Rc};

use super::*;
use crate::shell::tabs::ontology::tests::settle;
use fleet::{DECISION, TASK, node, open};
use relatitor_core::{
    catalog::Catalog,
    explore::lines::PathStep,
    fleet::clarification::{Draft, Mapping},
    ontology::{self, ConfirmedEdit},
    shell::Scope,
};

fn exercise_types(choice: ThemeChoice, cx: &mut TestAppContext) {
    let temp = Temp(std::env::temp_dir().join(format!(
        "relatitor-types-{choice:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    fs::create_dir(&temp.0).unwrap();
    let stores = store::agent_context(&temp.0.join("stores")).unwrap();
    let source = fs::read(&stores.docs).unwrap();
    let citation = node(&open(&stores.docs), DECISION, "Decision")
        .citation("Docs · D-17", "text", 0..15)
        .unwrap();
    let src = store::repository_root().join("fixtures/src/agent-context");
    let first = temp.0.join("first.rl");
    store::build_store(&src, "coding.cypher", None, &first).unwrap();
    // A directory allows another writer while our snapshot stays open.
    let stale = temp.0.join("stale");
    let close_saved = temp.0.join("close-saved");
    let close_stale = temp.0.join("close-stale");
    for path in [&stale, &close_saved, &close_stale] {
        store::build_store(&src, "coding.cypher", Some("coding.yaml"), path).unwrap();
    }

    let settings = SettingsStore::at(&temp.0);
    let (shell, cx) = window(choice, &settings, cx);
    let options = RunOptions::background();
    for path in [&stores.coding, &first, &stale, &close_saved, &close_stale] {
        let identity = StoreIdentity::from_path(path, None);
        let id = shell.update(cx, |s, cx| {
            let id = s.open_database(DatabaseRef::from_path(path), cx);
            s.select_tab(TAB, cx);
            id
        });
        wait(
            &shell,
            cx,
            id,
            if path == &first {
                "ontology-empty"
            } else {
                "ontology-document"
            },
        );
        let (task, original, before) = shell.read_with(cx, |s, _| {
            let session = s.workspace().get(id).unwrap().session().unwrap();
            (
                node(session, TASK, "Task"),
                ontology::get(session, options).wait().unwrap(),
                Catalog::load(session, options).wait().unwrap(),
            )
        });
        let draft = Draft {
            task,
            citation: citation.clone(),
            wording: "Keep the API through 2.4.".into(),
        };
        let mapping = Mapping::new(
            PathStep {
                rel_type: "CLARIFIES".into(),
                forward: path == &first,
                to: "Clarification".into(),
            },
            "wording".into(),
            "reference".into(),
            "quote".into(),
        );
        let outcome = Rc::new(Cell::new(None));
        let offer = |cx: &mut VisualTestContext| {
            let done = outcome.clone();
            shell.update(cx, |s, cx| {
                s.route.show_fleet();
                let reader = s.workspace().get(id).unwrap().session().unwrap();
                let read = draft.inspect(reader);
                s.review_clarification_types(
                    (id, read),
                    &draft,
                    &mapping,
                    move |_, target, event, _| {
                        assert_eq!(target, id);
                        assert!(done.replace(Some(event)).is_none());
                    },
                    cx,
                );
            });
        };
        if path == &stores.coding {
            let editor = shell.read_with(cx, |s, _| s.ontology.get(id).unwrap().editor.clone());
            let stored = original.as_deref().unwrap();
            let unsaved = format!("{stored}# private work\n");
            editor.update(cx, |e, cx| e.set_text(&unsaved, cx));
            offer(cx);
            assert!(
                matches!(outcome.take(), Some(TypeReview::Conflict(msg)) if msg.contains("draft"))
            );
            editor.read_with(cx, |e, _| assert_eq!(e.text(), unsaved));
            editor.update(cx, |e, cx| e.set_text(stored, cx));
            settle(&shell, cx, |s| s.ontology.get(id).unwrap().valid());
        }
        offer(cx);
        wait(&shell, cx, id, "clarification-types");
        assert_eq!(
            cx.debug_bounds("clarification-first-ontology").is_some(),
            path == &first
        );
        shell.read_with(cx, |s, _| {
            let Some(Slot::Panel(panel)) = s.ontology.0.get(&id) else {
                panic!()
            };
            let Page::Compare { review, .. } = &panel.page else {
                panic!()
            };
            assert_eq!(review.original(), original.as_deref());
            assert!(review.text_diff().contains("CLARIFIES"));
            let summary = panel.proposal.as_ref().unwrap().summary();
            assert!(summary.contains(if mapping.link.forward {
                "Task -CLARIFIES-> Clarification"
            } else {
                "Task <-CLARIFIES- Clarification"
            }));
            for field in ["wording", "reference", "quote"] {
                assert!(
                    review
                        .changes()
                        .contains(&format!("Added node Clarification.{field} · STRING"))
                );
            }
        });
        click(cx, "ontology-dismiss");
        assert!(matches!(outcome.take(), Some(TypeReview::Declined)));
        shell.read_with(cx, |s, _| {
            assert_eq!(s.route.scope(), Scope::Fleet);
            let session = s.workspace().get(id).unwrap().session().unwrap();
            assert_eq!(ontology::get(session, options).wait().unwrap(), original);
            assert!(s.edits.stage(id).is_none());
        });
        assert!(settings.ontology_versions(&identity).unwrap().is_empty());
        offer(cx);
        wait(&shell, cx, id, "clarification-types");
        if path == &stores.coding {
            // Inject the archive failure at the worker boundary. The previous
            // YAML must stay available until the user leaves Recovery.
            shell.update(cx, |s, cx| {
                let Some(Slot::Panel(panel)) = s.ontology.0.get_mut(&id) else {
                    panic!()
                };
                let proposal = panel.proposal.take().unwrap();
                let error = SaveError::SavedWithoutHistory(
                    relatitor_core::settings::SettingsError::NoConfigDir,
                );
                s.apply_save(
                    id,
                    SaveOutcome::Clarification(proposal, Err(error)),
                    original.clone().unwrap(),
                    cx,
                );
                cx.notify();
            });
            settle(&shell, cx, |s| {
                matches!(
                    s.ontology.0.get(&id),
                    Some(Slot::Panel(Panel {
                        page: Page::Recovery { original: previous, .. },
                        ..
                    })) if Some(previous) == original.as_ref()
                )
            });
            click(cx, "ontology-dismiss");
            assert!(
                matches!(outcome.take(), Some(TypeReview::Saved(Err(message))) if message.contains("previous version"))
            );
            offer(cx);
            wait(&shell, cx, id, "clarification-types");
        }
        let changed = path == &stale || path == &close_stale;
        if changed {
            let document = Document::parse(
                original
                    .as_ref()
                    .unwrap()
                    .replace("A proposed project change.", "Another writer."),
            )
            .unwrap();
            ontology::commit(
                path,
                original.as_deref(),
                ConfirmedEdit::Save(&document),
                options,
            )
            .unwrap();
        }
        if path == &close_saved || path == &close_stale {
            shell.update(cx, |s, cx| {
                s.confirm_ontology(id, cx);
                s.close_database(id, cx);
            });
            settle(&shell, cx, |_| {
                let event = outcome.take();
                let completed = event.is_some();
                outcome.set(event);
                completed
            });
            let event = outcome.take();
            if changed {
                assert!(matches!(event, Some(TypeReview::DestinationClosed)));
            } else {
                assert!(
                    matches!(event, Some(TypeReview::Saved(Err(msg))) if msg.contains("Select the destination"))
                );
            }
            let saved = ontology::get(&open(path), options).wait().unwrap().unwrap();
            assert_eq!(saved.contains("CLARIFIES"), !changed);
            continue;
        }
        click(cx, "ontology-confirm");
        if changed {
            settle(&shell, cx, |s| {
                matches!(
                    s.ontology.0.get(&id),
                    Some(Slot::Panel(Panel {
                        page: Page::Error(_),
                        ..
                    }))
                )
            });
            click(cx, "ontology-dismiss");
            assert!(
                matches!(outcome.take(), Some(TypeReview::Conflict(msg)) if msg.contains("changed"))
            );
        } else {
            settle(&shell, cx, |s| s.route.scope() == Scope::Fleet);
            let Some(TypeReview::Saved(refreshed)) = outcome.take() else {
                panic!("No save event")
            };
            let preview = refreshed.unwrap();
            assert_eq!(preview.mapping(), &mapping);
            assert_eq!(preview.draft().wording, draft.wording);
            assert_eq!(preview.draft().citation, draft.citation);
            assert_eq!(preview.target().record().value(), draft.task.value());
            assert!(preview.target().notes().is_empty());
            // Abandon the note. The ontology and its history stay saved.
        }
        shell.read_with(cx, |s, _| {
            let session = s.workspace().get(id).unwrap().session().unwrap();
            assert!(s.edits.stage(id).is_none());
            assert!(!session.is_editor());
            let saved = ontology::get(session, options).wait().unwrap().unwrap();
            assert_eq!(saved.contains("CLARIFIES"), !changed);
            assert_eq!(saved.contains("Another writer."), changed);
            assert_eq!(Catalog::load(session, options).wait().unwrap(), before);
            assert_eq!(before.nodes.known(), Some(2));
            assert_eq!(before.relationships.known(), Some(1));
        });
        let versions = settings.ontology_versions(&identity).unwrap();
        assert_eq!(versions.len(), usize::from(original.is_some() && !changed));
        if let Some(previous) = versions.first() {
            assert_eq!(Some(&previous.document), original.as_ref());
        }
        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
    }
    assert_eq!(fs::read(&stores.docs).unwrap(), source);
}

#[gpui::test]
fn fleet_clarification_types_dark(cx: &mut TestAppContext) {
    exercise_types(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn fleet_clarification_types_light(cx: &mut TestAppContext) {
    exercise_types(ThemeChoice::Light, cx);
}
