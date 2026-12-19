//! Drive the real Fleet controls against disposable destinations. All
//! searches run locally. A second handle simulates a competing writer.
#[path = "../../tests/fleet_agent_journey.rs"]
mod fleet_agent_journey;

use super::*;
use crate::shell::fleet_test as fleet;
use crate::shell::{
    home::tests::{Temp, click, window},
    store,
};
use gpui::{TestAppContext, VisualTestContext, size};
use relatitor_core::{
    fleet::{Registry, Sources, evidence::Field},
    result::Map,
    session::{Params, RunOptions},
    settings::{SettingsStore, ThemeChoice},
    shell::{Scope, Selected},
};
use std::{fs, path::PathBuf};

const WORDING: &str = "Keep this API through 2.4.";
const EXCERPT: &str = "legacy download endpoint";
const EXISTING: &str = "Check the migration guide before closing this task.";
const COUNT: &str = "MATCH (n:Note) RETURN count(n)";

struct Demo<'a> {
    _dir: Temp,
    docs: PathBuf,
    dest: PathBuf,
    shell: Entity<Shell>,
    ui: &'a mut VisualTestContext,
}

fn demo<'a>(theme: ThemeChoice, app: &'a mut TestAppContext, script: &str) -> Demo<'a> {
    let temp = Temp(std::env::temp_dir().join(format!(
        "fleet-review-{theme:?}-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    let dir = temp.0.join("agents");
    fs::create_dir_all(&dir).unwrap();
    let src = store::repository_root().join("fixtures/src/agent-context");
    let docs = dir.join("docs.rl");
    let dest = dir.join("exporter");
    store::build_store(&src, "docs.cypher", Some("docs.yaml"), &docs).unwrap();
    store::build_store(&src, "coding.cypher", Some("coding.yaml"), &dest).unwrap();
    if !script.is_empty() {
        let writer = relate::Database::open(dest.to_str().unwrap()).unwrap();
        store::run_script(&mut writer.connect().unwrap(), script).unwrap();
        writer.checkpoint().unwrap();
    }
    let settings = SettingsStore::at(temp.0.join("settings"));
    settings.update_app(|s| {
        s.watch_folder(&dir);
    });
    let (shell, ui) = window(theme, Some(settings), app);
    ui.simulate_resize(size(px(1320.), px(1260.)));
    let snapshot = Registry::default().scan(&Sources {
        watched_folders: vec![dir],
        ..Default::default()
    });
    assert_eq!(snapshot.rows.len(), 2);
    shell.update(ui, |s, cx| {
        s.fleet.replace(snapshot, cx);
        for i in 0..s.fleet.table.entries().len() {
            s.fleet.table.click(i, true, false);
        }
        s.fleet.search_contexts(cx);
        let tab = s.fleet.investigation_mut().unwrap();
        let targets = tab
            .rows
            .iter()
            .cloned()
            .zip([Field::new("Decision", "text"), Field::new("Task", "title")])
            .map(|(row, field)| Target {
                row,
                fields: vec![field],
                mapping: None,
            })
            .collect();
        tab.start(Run::start(targets, None, "2.4"), "2.4".into(), cx);
    });
    let mut demo = Demo {
        _dir: temp,
        docs,
        dest,
        shell,
        ui,
    };
    demo.wait("fleet-select-0-0");
    demo.click("fleet-select-0-0");
    demo.click("fleet-jump-1");
    demo.wait("fleet-select-1-0");
    for selector in [
        "fleet-select-1-0",
        "fleet-search-compare",
        "fleet-cite-0",
        "fleet-task-1",
        "fleet-clarify",
    ] {
        demo.click(selector);
    }
    demo.wait("clarification-wording");
    demo
}

impl Demo<'_> {
    fn click(&mut self, selector: &'static str) {
        click(self.ui, selector, false);
    }
    fn wait(&mut self, selector: &'static str) {
        for _ in 0..400 {
            self.ui.executor().advance_clock(Duration::from_millis(60));
            self.ui.run_until_parked();
            if self.ui.debug_bounds(selector).is_some()
                && !self.shell.read_with(self.ui, |s, _| {
                    s.fleet.investigation().is_some_and(Investigation::busy)
                })
            {
                return;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        self.shell.read_with(self.ui, |s, _| {
            panic!(
                "Missing {selector}, scope {:?}, notice {:?}, status {:?}",
                s.route.scope(),
                s.fleet.investigation().and_then(|t| t.notice.as_ref()),
                s.status.message(s.route()).map(|m| &m.text)
            )
        });
    }
    fn enter(&mut self, selector: &'static str, text: &str) {
        self.click(selector);
        self.ui.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        self.ui.simulate_input(text);
        self.ui.run_until_parked();
    }
    fn map(&mut self, wording: &str) {
        self.enter("clarification-wording", wording);
        self.enter("clarification-excerpt", EXCERPT);
        self.click("clarification-map");
        self.wait("clarification-preview");
    }
    fn preview(&mut self) {
        self.click("clarification-preview");
        self.wait("clarification-stage");
        for selector in [
            "clarification-destination",
            "clarification-task",
            "clarification-link",
            "clarification-share-wording",
            "clarification-share-reference",
            "clarification-share-excerpt",
            "clarification-note-0",
        ] {
            assert!(self.ui.debug_bounds(selector).is_some(), "{selector}");
        }
    }
    fn count(&mut self) -> Value {
        self.shell.read_with(self.ui, |s, _| {
            fleet::one(s.workspace().active().unwrap().session().unwrap(), COUNT)
        })
    }
    fn committed(&mut self, task: Value, reference: String) -> (i64, i64, i64) {
        self.shell.read_with(self.ui, |s, _| {
            let session = s.workspace().active().unwrap().session().unwrap();
            let result = session
                .run(
                    "MATCH (n:Note)-[r:ABOUT]->(t:Task) WHERE n.citation IS NOT NULL RETURN n,r,t LIMIT 2",
                    Params::new(),
                    RunOptions::background(),
                )
                .wait()
                .unwrap();
            assert_eq!(result.rows.len(), 1);
            // The fixture began with one link to the original note.
            assert_eq!(fleet::one(session, "MATCH ()-[r]->() RETURN count(r)"), Value::Integer(2));
            let [Value::Node(n), Value::Relationship(r), t] = &result.rows[0][..] else {
                panic!()
            };
            assert_eq!(t, &task);
            assert_eq!(
                n.properties,
                Map::from([
                    ("text".into(), Value::String(WORDING.into())),
                    ("excerpt".into(), Value::String(EXCERPT.into())),
                    ("citation".into(), Value::String(reference))
                ])
            );
            let Value::Node(t) = t else { panic!() };
            (n.id, r.id, t.id)
        })
    }
}

#[gpui::test]
fn exact_excerpt_keeps_the_chosen_source_and_focus(cx: &mut TestAppContext) {
    use crate::shell::tests::press;
    use gpui::Focusable;

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut d = demo(theme, &mut app, "");
        d.ui.simulate_accessibility_activation();
        d.ui.simulate_resize(size(px(1280.), px(800.)));
        d.ui.run_until_parked();
        for selector in [
            "clarification-source",
            "clarification-use-selection",
            "clarification-restore",
            "clarification-selection",
            "clarification-excerpt",
            "clarification-counter",
            "clarification-map",
        ] {
            let bounds = d.ui.debug_bounds(selector).unwrap();
            assert!(
                bounds.top() > px(0.) && bounds.bottom() < px(800.),
                "{selector}"
            );
            assert!(
                bounds.left() > px(0.) && bounds.right() < px(1280.),
                "{selector}"
            );
        }
        d.enter("clarification-wording", WORDING);
        // Tab back through Restore and Use selection to the read-only D-17 field.
        press("shift-tab shift-tab shift-tab", d.ui);
        press("end shift-left shift-left shift-left backspace", d.ui);
        d.ui.simulate_input("x");
        press("tab enter", d.ui);
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert_eq!(form.source_text.read(cx).text(), form.original());
            assert_eq!(form.draft(cx).unwrap().citation.excerpt(), "2.4");
        });

        let before = d.ui.debug_bounds("clarification-excerpt").unwrap();
        d.enter("clarification-excerpt", "2.5");
        press("tab enter", d.ui);
        assert!(d.ui.debug_bounds("fleet-search-notice").is_none());
        assert_eq!(d.ui.debug_bounds("clarification-excerpt").unwrap(), before);
        assert!(
            d.ui.debug_bounds("clarification-excerpt-error")
                .unwrap()
                .top()
                >= before.bottom()
        );
        let focus = d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert!(matches!(form.step, Step::Draft));
            assert!(form.draft(cx).is_err());
            form.excerpt.focus_handle(cx)
        });
        assert!(d.ui.update(|window, _| focus.is_focused(window)));
        press("shift-tab shift-tab shift-tab enter", d.ui);
        assert!(d.ui.debug_bounds("clarification-excerpt-error").is_none());
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert_eq!(form.excerpt.read(cx).text(), form.original());
        });

        // Replace only the in-memory example with a repeated multibyte phrase.
        let text = format!("é🍎\r\n{}é🍎", "a".repeat(507));
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            let Value::Node(mut node) = form.source.value().clone() else {
                panic!()
            };
            node.properties
                .insert("text".into(), Value::String(text.clone()));
            form.source = form
                .source
                .origin()
                .record(form.source.owner().clone(), Value::Node(node), &[])
                .unwrap();
            form.restore_source(cx);
            assert_eq!(
                form.draft(cx).unwrap().citation.excerpt(),
                text.trim_end_matches('🍎')
            );
            // A byte inside é cannot be treated as a character boundary.
            assert!(selection_position(&text, 1..2).is_none());
            let reviewed = form.chosen.clone();
            form.chosen = 1..2;
            assert!(!form.excerpt_status(cx).1);
            assert!(form.draft(cx).is_err());
            form.chosen = reviewed;
        });
        d.ui.run_until_parked();
        d.click("clarification-source");
        press(
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            d.ui,
        );
        d.click("clarification-use-selection");
        let status = d.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(status.contains("513/512 selected"));
        assert!(status.contains("512/512 characters"));
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert!(form.selection(cx).is_err());
            assert_eq!(form.excerpt.read(cx).text().chars().count(), 512);
        });
        d.click("clarification-source");
        press("end shift-left shift-left tab enter", d.ui);
        let status = d.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(status.contains("2/512 characters · Source characters 512–513"));
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert_eq!(
                form.excerpt_bytes(cx).unwrap(),
                text.len() - "é🍎".len()..text.len()
            );
            assert_eq!(form.draft(cx).unwrap().citation.excerpt(), "é🍎");
        });
        d.click("clarification-field-1"); // id
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert_eq!(form.wording.read(cx).text(), WORDING);
            assert_eq!(form.source_text.read(cx).selection(), 0..4);
            assert_eq!(form.draft(cx).unwrap().citation.excerpt(), "D-17");
        });
    }
}

#[gpui::test]
fn destination_fields_search_clear_and_change_direction(cx: &mut TestAppContext) {
    use crate::shell::tests::press;

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut d = demo(
            theme,
            &mut app,
            "MATCH (t:Task) CREATE (t)-[:HAS]->(:Memo {body:'memo', rank:1});",
        );
        let ontology = |d: &mut Demo<'_>| {
            d.shell.read_with(d.ui, |s, _| {
                let db = s.workspace().active().unwrap();
                assert_eq!(db.mode(), Mode::ReadOnlySnapshot);
                assert!(s.edits.stage(db.id()).is_none());
                relatitor_core::ontology::get(db.session().unwrap(), RunOptions::background())
                    .wait()
                    .unwrap()
            })
        };
        let before = ontology(&mut d);
        d.ui.simulate_resize(size(px(1280.), px(800.)));
        d.ui.run_until_parked();
        d.map(WORDING);
        for selector in [
            "clarification-sample-Wording",
            "clarification-sample-Reference",
            "clarification-sample-Excerpt",
            "clarification-preview",
        ] {
            let bounds = d.ui.debug_bounds(selector).unwrap();
            assert!(bounds.top() > px(0.) && bounds.bottom() < px(800.));
            assert!(bounds.left() > px(0.) && bounds.right() < px(1280.));
        }
        assert!(d.ui.debug_bounds("clarification-text-key").is_none());
        d.shell.update(d.ui, |s, _| {
            let Step::Mapping {
                vocabulary,
                destination: Destination::Existing { mapping, .. },
            } = &s.form().unwrap().step
            else {
                panic!()
            };
            assert_eq!(vocabulary.preferred_link(), Some(&mapping.link));
            assert!(Vocabulary::field_count_suffices(
                vocabulary.links[&mapping.link].len()
            ));
        });
        d.click("clarification-link-1");
        assert!(d.ui.debug_bounds("clarification-missing-fields").is_some());
        d.click("clarification-preview");
        d.shell.update(d.ui, |s, cx| {
            s.advance_clarification(cx);
            let form = s.form().unwrap();
            assert!(form.step.next_action().is_none());
            let Step::Mapping {
                vocabulary,
                destination: Destination::Existing { mapping, .. },
            } = &form.step
            else {
                panic!()
            };
            assert!(mapping.link.forward);
            assert_eq!(vocabulary.links[&mapping.link], ["body".to_owned()].into());
            assert!(Role::ALL.iter().all(|&role| mapping.field(role).is_empty()));
        });
        d.click("clarification-propose");
        assert!(d.ui.debug_bounds("clarification-text-key").is_some());
        d.click("clarification-link-0");
        d.click("clarification-back");
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert_eq!(form.wording.read(cx).text(), WORDING);
            assert_eq!(form.excerpt.read(cx).text(), EXCERPT);
            assert!(form.reference.read(cx).text().ends_with("Decision D-17"));
        });
        d.click("clarification-map");
        d.wait("clarification-preview");
        d.click("clarification-pick-Wording");
        let bounds = d.ui.debug_bounds("clarification-field-picker").unwrap();
        assert!(bounds.top() > px(0.) && bounds.bottom() < px(800.));
        assert!(bounds.left() > px(0.) && bounds.right() < px(1280.));
        // Citation belongs to Reference. It is visible but cannot be picked.
        d.click("clarification-option-0");
        assert!(d.ui.debug_bounds("clarification-field-picker").is_some());
        press("tab tab enter", d.ui); // Search, then Clear selection.
        assert!(d.ui.debug_bounds("clarification-field-picker").is_none());
        d.shell.update(d.ui, |s, _| {
            assert!(s.form().unwrap().step.next_action().is_none())
        });
        press("enter", d.ui);
        press("escape", d.ui);
        assert!(d.ui.debug_bounds("clarification-field-picker").is_none());
        // Give Reference the released text property, then use citation for Wording.
        press("tab enter", d.ui);
        press("tab", d.ui);
        d.ui.simulate_input("TeX");
        d.ui.run_until_parked();
        assert!(d.ui.debug_bounds("clarification-option-0").is_none());
        assert!(d.ui.debug_bounds("clarification-option-2").is_some());
        press("tab enter", d.ui);
        assert!(d.ui.debug_bounds("clarification-field-picker").is_none());
        press("shift-tab enter", d.ui);
        press("tab tab enter", d.ui);
        d.shell.update(d.ui, |s, _| {
            assert!(matches!(
                s.form().unwrap().step.next_action(),
                Some(NextAction::Preview(_))
            ))
        });
        d.preview();
        d.shell.update(d.ui, |s, _| {
            let Step::Preview(preview) = &s.form().unwrap().step else {
                panic!()
            };
            let mapping = preview.mapping();
            assert_eq!(mapping.field(Role::Wording), "citation");
            assert_eq!(mapping.field(Role::Reference), "text");
            assert_eq!(mapping.field(Role::Excerpt), "excerpt");
        });
        assert_eq!(ontology(&mut d), before);
    }
}

#[gpui::test]
fn unavailable_mapping_waits_for_an_explicit_proposal(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut d = demo(theme, &mut app, "");
        d.map(WORDING);
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            let Step::Mapping { vocabulary, .. } = &form.step else {
                panic!()
            };
            let mut empty = vocabulary.as_ref().clone();
            empty.links.clear();
            form.show_mapping(empty);
            cx.notify();
        });
        d.ui.run_until_parked();
        d.click("clarification-preview");
        d.shell.update(d.ui, |s, cx| {
            assert!(s.form().unwrap().step.next_action().is_none());
            s.advance_clarification(cx);
            assert!(matches!(
                s.form().unwrap().step,
                Step::Mapping {
                    destination: Destination::Unavailable,
                    ..
                }
            ));
        });
        d.click("clarification-propose");
        d.shell.update(d.ui, |s, _| {
            assert!(matches!(
                s.form().unwrap().step.next_action(),
                Some(NextAction::ReviewTypes)
            ));
        });
        d.click("clarification-back");
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            assert!(matches!(form.step.next_action(), Some(NextAction::Inspect)));
            assert_eq!(form.draft(cx).unwrap().citation.excerpt(), EXCERPT);
        });
    }
}

#[gpui::test]
fn review_list_atomic_clarification_shows_and_removes_the_pair(cx: &mut TestAppContext) {
    use crate::shell::tests::{focused_label, press};

    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.new_app();
        let mut d = demo(theme, &mut app, "");
        d.map(WORDING);
        d.preview();
        d.click("clarification-stage");
        d.wait("review-commit");
        d.ui.simulate_accessibility_activation();
        d.ui.simulate_resize(size(px(1280.), px(800.)));
        d.ui.run_until_parked();
        d.click("tab-Ontology");
        d.wait("ontology-document");
        d.click("review-close");
        press("enter", d.ui);
        d.ui.run_until_parked();

        let list = d.ui.debug_bounds("review-list").unwrap();
        let footer = d.ui.debug_bounds("review-commit").unwrap();
        let group = d.ui.debug_bounds("review-clarification").unwrap();
        let remove = d.ui.debug_bounds("review-remove-clarification").unwrap();
        assert!(group.bottom() <= list.top());
        assert!(remove.top() >= group.top() && remove.bottom() <= group.bottom());
        assert!(remove.left() >= px(0.) && remove.right() <= px(1280.));
        let tree = d.ui.update(|w, _| w.debug_a11y_tree_json().unwrap());
        assert!(tree.contains("Note citing") && tree.contains("Decision D-17"));
        assert!(tree.contains("Task T-42") && tree.contains("link in change 2 needs the note"));
        assert_eq!(tree.matches("Remove note and link").count(), 1);
        for selector in ["review-group-0", "review-remove-0", "review-remove-1"] {
            assert!(d.ui.debug_bounds(selector).is_none(), "{selector}");
        }
        assert!(footer.top() >= list.bottom() && footer.bottom() < px(800.));
        assert!(d.ui.debug_bounds("ontology-document").unwrap().top() >= footer.bottom());
        for selector in ["review-description-0", "review-description-1"] {
            let bounds = d.ui.debug_bounds(selector).unwrap();
            assert!(bounds.top() >= list.top() && bounds.bottom() <= list.bottom());
            assert!(bounds.left() >= list.left() && bounds.right() <= list.right());
        }
        assert!(d.ui.debug_bounds("review-statement-0").is_none());
        for (keys, statement) in [
            ("enter", "review-statement-0"),
            ("down enter", "review-statement-1"),
        ] {
            press(keys, d.ui);
            let block = d.ui.debug_bounds(statement).unwrap();
            assert!(
                block.top() >= list.top() && block.bottom() <= list.bottom(),
                "{block:?} in {list:?}"
            );
            assert_eq!(d.ui.debug_bounds("review-commit").unwrap(), footer);
        }
        let before = d.shell.read_with(d.ui, |s, _| {
            let stage = s.edits.stage(s.workspace().active_id().unwrap()).unwrap();
            let note = stage.at(0).unwrap();
            let link = stage.at(1).unwrap();
            assert!(note.description().contains("Note"));
            assert!(link.description().contains("ABOUT"));
            assert!(link.description().contains("new #1"));
            assert!(note.review_text().contains("STRING"));
            assert!(
                link.review_text()
                    .contains("Bind $start to the id returned for new #1")
            );
            stage.script()
        });
        press("shift-tab", d.ui);
        assert_eq!(focused_label(d.ui), "Remove note and link");
        press("enter", d.ui);
        assert!(d.ui.debug_bounds("review-list").is_none());
        assert!(d.ui.debug_bounds("review-clarification").is_none());
        assert_eq!(focused_label(d.ui), "Undo");
        press("enter", d.ui);
        d.wait("review-remove-clarification");
        d.shell.read_with(d.ui, |s, _| {
            let stage = s.edits.stage(s.workspace().active_id().unwrap()).unwrap();
            assert_eq!(stage.script(), before);
        });
        assert!(d.ui.debug_bounds("review-remove-1").is_none());
        assert_eq!(d.count(), Value::Integer(1));
        d.click("review-discard");
        d.click("review-discard-confirm");
        assert!(d.ui.debug_bounds("review-panel").is_none());
        assert_eq!(d.count(), Value::Integer(1));
    }
}

#[gpui::test]
fn remap_review_and_inspect_with_a_missing_source(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = demo(theme, &mut app, "");
        let original = fs::read(&d.docs).unwrap();
        d.enter("clarification-wording", WORDING);
        d.enter("clarification-excerpt", "This was never said");
        d.click("clarification-map");
        d.wait("clarification-excerpt-error");
        d.map(WORDING);
        d.click("clarification-propose");
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.click("ontology-dismiss");
        d.wait("clarification-types-review");
        d.click("clarification-link-0");
        d.preview();
        let (task, reference) = d.shell.read_with(d.ui, |s, _| {
            let Page::Clarification(form) = &s.fleet.investigation().unwrap().page else {
                panic!()
            };
            assert_eq!(s.route.scope(), Scope::Fleet);
            assert_eq!(form.task.origin().path(), d.dest.canonicalize().unwrap());
            let Step::Preview(preview) = &form.step else {
                panic!()
            };
            let map = preview.mapping();
            assert_eq!(map.link.to, "Note");
            assert_eq!(map.link.rel_type, "ABOUT");
            assert!(!map.link.forward);
            assert_eq!(preview.draft().wording, WORDING);
            let cite = &preview.draft().citation;
            assert!(cite.reference().ends_with("Decision D-17"));
            assert_eq!(cite.excerpt(), EXCERPT);
            assert_eq!(
                preview.target().notes()[0].node.properties["text"],
                Value::String(EXISTING.into())
            );
            assert!(s.edits.stage(form.id).is_none());
            (form.task.value().clone(), cite.reference().to_owned())
        });
        d.click("clarification-stage");
        d.wait("review-commit");
        d.wait("edit-checks");
        assert_eq!(d.count(), Value::Integer(1));
        d.shell.read_with(d.ui, |s, _| {
            let id = s.workspace().active_id().unwrap();
            let stage = s.edits.stage(id).unwrap();
            assert_eq!(stage.len(), 2);
            assert_eq!(stage.group(0), stage.group(1));
            assert_eq!(stage.compile()[0].params.len(), 3);
            assert!(
                s.edits
                    .validation(id)
                    .is_some_and(|v| v.problems().is_empty())
            );
        });
        assert_eq!(fs::read(&d.docs).unwrap(), original);
        fs::rename(&d.docs, d.docs.with_extension("moved")).unwrap();
        d.click("review-commit");
        d.wait("clarification-receipt");
        d.wait("clarification-retained");
        d.wait("clarification-source-unavailable");
        assert_eq!(d.count(), Value::Integer(2));
        let (note, link, task) = d.committed(task, reference);
        for (button, selector, expected) in [
            (
                "clarification-inspect-note",
                "inspector-node",
                Selected::Node(note.to_string().into()),
            ),
            (
                "clarification-inspect-link",
                "inspector-relationship",
                Selected::Relationship(link.to_string().into()),
            ),
            (
                "clarification-inspect-task",
                "inspector-node",
                Selected::Node(task.to_string().into()),
            ),
        ] {
            d.click(button);
            d.wait(selector);
            d.shell.read_with(d.ui, |s, _| {
                assert_eq!(s.route.selection(), Some(&expected))
            });
        }
        // A byte-identical copy at the old path is not the source.
        fs::write(&d.docs, original).unwrap();
        d.click("clarification-check-source");
        d.wait("clarification-source-unavailable");
    }
}

#[gpui::test]
fn writer_refusal_then_changed_task(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut d = demo(theme, &mut app, "");
        d.map(WORDING);
        d.preview();
        let writer = relate::Database::open(d.dest.to_str().unwrap()).unwrap();
        d.click("clarification-stage");
        d.wait("fleet-graph-back");
        d.shell.read_with(d.ui, |s, _| {
            assert!(
                s.status
                    .message(s.route())
                    .unwrap()
                    .text
                    .contains("writer lease")
            );
            assert_eq!(s.route.mode(), Mode::ReadOnlySnapshot);
        });
        writer
            .connect()
            .unwrap()
            .query("MATCH (n:Task) SET n.status='Done'")
            .unwrap();
        writer.checkpoint().unwrap();
        drop(writer);
        d.click("fleet-graph-back");
        d.click("clarification-stage");
        d.wait("review-error");
        assert_eq!(d.count(), Value::Integer(1));
        d.shell.read_with(d.ui, |s, _| {
            assert!(
                s.edits
                    .stage(s.workspace().active_id().unwrap())
                    .unwrap()
                    .is_empty()
            )
        });
    }
}

#[gpui::test]
fn duplicate_constraint_and_discard(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut d = demo(
            theme,
            &mut app,
            "CREATE CONSTRAINT one_text FOR (n:Note) REQUIRE n.text IS UNIQUE;",
        );
        d.ui.simulate_accessibility_activation();
        d.map(EXISTING);
        d.preview();
        d.click("clarification-stage");
        d.shell
            .read_with(d.ui, |s, _| assert_eq!(s.route.scope(), Scope::Fleet));
        assert!(
            d.ui.update(|w, _| w.debug_a11y_tree_json().unwrap())
                .contains("I reviewed the duplicate")
        );
        d.click("clarification-duplicate");
        assert!(
            d.ui.update(|w, _| w.debug_a11y_tree_json().unwrap())
                .contains("Duplicate reviewed")
        );
        d.shell.update(d.ui, |s, _| {
            let step = &s.form().unwrap().step;
            assert!(matches!(step, Step::Preview(preview) if preview.duplicates_reviewed()));
            assert!(matches!(step.next_action(), Some(NextAction::Stage(_))));
        });
        d.click("clarification-revise");
        d.wait("clarification-map");
        d.click("clarification-map");
        d.wait("clarification-preview");
        d.preview();
        d.click("clarification-stage");
        d.shell
            .read_with(d.ui, |s, _| assert_eq!(s.route.scope(), Scope::Fleet));
        d.click("clarification-duplicate");
        d.click("clarification-stage");
        d.wait("edit-problem");
        d.click("review-commit");
        d.shell.read_with(d.ui, |s, _| {
            let id = s.workspace().active_id().unwrap();
            assert!(s.edits.validation(id).unwrap().blocked());
            assert_eq!(s.edits.stage(id).unwrap().len(), 2);
        });
        d.click("review-discard");
        d.click("review-discard-confirm");
        assert!(d.ui.debug_bounds("review-panel").is_none());
        assert_eq!(d.count(), Value::Integer(1));
    }
}

#[gpui::test]
fn saved_types_survive_discard(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let mut d = demo(theme, &mut app, "");
        d.map(WORDING);
        d.click("clarification-propose");
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.confirm_types_and_discard();
    }
}

impl Demo<'_> {
    fn confirm_types_and_discard(&mut self) {
        self.click("ontology-confirm");
        self.wait("clarification-stage");
        self.shell.read_with(self.ui, |s, _| {
            let id = s.workspace().active_id().unwrap();
            assert!(s.edits.stage(id).is_none());
            assert_eq!(
                s.workspace().active().unwrap().mode(),
                Mode::ReadOnlySnapshot
            );
        });
        self.click("clarification-stage");
        self.wait("review-discard");
        self.click("review-discard");
        self.click("review-discard-confirm");
        self.shell.read_with(self.ui, |s, _| {
            let db = s.workspace().active().unwrap();
            let session = db.session().unwrap();
            assert!(s.edits.stage(db.id()).unwrap().is_empty());
            assert!(matches!(
                s.fleet.investigation().unwrap().page,
                Page::Compare
            ));
            let ontology = relatitor_core::ontology::get(session, RunOptions::background())
                .wait()
                .unwrap()
                .unwrap();
            assert!(ontology.contains("CLARIFIES"));
            assert_eq!(
                fleet::one(session, "MATCH (n:Clarification) RETURN count(n)"),
                Value::Integer(0)
            );
            assert_eq!(
                fleet::one(session, "MATCH ()-[r:CLARIFIES]->() RETURN count(r)"),
                Value::Integer(0)
            );
        });
    }
}

#[gpui::test]
fn late_review_cannot_replace_a_new_form(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.clone();
        let mut d = demo(theme, &mut app, "");
        d.map(WORDING);
        d.click("clarification-propose");
        d.click("clarification-types-review");
        d.wait("clarification-types");
        d.shell.update(d.ui, |s, cx| {
            let form = s.form().unwrap();
            let id = form.id;
            let Step::Pending(request) = &form.step else {
                panic!()
            };
            let request = request.clone();
            s.advance_clarification(cx);
            assert!(s.form().unwrap().owns(&request));
            let tab = s.fleet.investigation_mut().unwrap();
            tab.compose(id, cx);
            tab.notice = None;
        });
        d.click("ontology-dismiss");
        d.wait("clarification-wording");
        d.shell.read_with(d.ui, |s, cx| {
            let tab = s.fleet.investigation().unwrap();
            assert!(tab.notice.is_none());
            let Page::Clarification(form) = &tab.page else {
                panic!()
            };
            assert!(matches!(form.step, Step::Draft));
            assert!(form.wording.read(cx).text().is_empty());
        });
    }
}
