//! Fleet → Compose on the worked example's three temporary stores
//! (docs/design/graph-composition).
mod agreement;
mod conflicts;
mod read_only;

use super::*;
use crate::services::AppSecrets;
use crate::shell::composed::HeaderMode;
use crate::shell::home::compose::Panel;
use relatitor_core::fleet::compose::{Example, compose};
use relatitor_core::fleet::context::{OntologyName, State};
use relatitor_core::model::{Embedding, ModelClient, ModelError, Prompt, Usage};
use relatitor_core::query::{QueryOutput, RunKind};
use relatitor_core::result::Value;
use relatitor_core::session::{CancelToken, Params};
use relatitor_core::shell::{DatabaseTab, OpenState, ResultSlot, Selected};
use std::sync::Arc;

use crate::shell::tabs::query::views::graph::show_selection;

/// The example's rows, named as Fleet's cached ontology check would.
fn named(example: &Example, names: [&str; 3]) -> Snapshot {
    let rows = example
        .plan
        .sources
        .iter()
        .zip(names)
        .map(|(source, name)| {
            let mut row = source.row.clone();
            row.context.state = State::Named;
            row.context.last = Some(OntologyName {
                name: Some(name.into()),
                id: None,
                version: None,
            });
            row
        })
        .collect();
    Snapshot {
        rows,
        ..Default::default()
    }
}

fn check_all(shell: &Entity<Shell>, cx: &mut VisualTestContext, snapshot: Snapshot) {
    shell.update(cx, |s, cx| {
        cx.set_global(AppSecrets::memory());
        s.fleet.replace(snapshot, cx);
        s.fleet.table.clear_selection();
        for i in 0..s.fleet.table.entries().len() {
            s.fleet.table.click(i, true, false);
        }
        cx.notify();
    });
    cx.run_until_parked();
}

fn wait(
    shell: &Entity<Shell>,
    cx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(&Shell) -> bool,
) {
    for _ in 0..600 {
        cx.executor().advance_clock(Duration::from_millis(50));
        cx.run_until_parked();
        if shell.read_with(cx, |s, _| done(s)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    shell.read_with(cx, |s, _| {
        let busy = panel(s).map(|p| (p.busy, p.preview.is_some()));
        panic!(
            "{what} did not happen: panel {busy:?}, tool {}",
            s.fleet.tool.is_some()
        );
    });
}

fn panel(s: &Shell) -> Option<&Panel> {
    match &s.fleet.tool {
        Some(Tool::Compose(panel)) => Some(panel),
        _ => None,
    }
}

#[gpui::test]
fn compose_is_disabled_for_a_mixed_selection(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        check_all(
            &shell,
            cx,
            named(&example, ["Agent Memory", "Agent Memory", "Test Results"]),
        );
        assert_eq!(
            shell.read_with(cx, |s, _| s.fleet.table.selected().len()),
            3
        );
        assert_eq!(shell.read_with(cx, |s, _| s.fleet.composable()), None);
        click(cx, "fleet-compose", false);
        assert!(shell.read_with(cx, |s, _| s.fleet.tool.is_none()));
    }
}

#[gpui::test]
fn without_the_secret_store_compose_says_semantic_matches_cannot_be_sent(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    let (shell, cx) = window(ThemeChoice::Dark, None, cx);
    check_all(&shell, cx, named(&example, ["Agent Memory"; 3]));
    shell.update(cx, |_, cx| {
        cx.remove_global::<AppSecrets>();
    });
    click(cx, "fleet-compose", false);
    wait(&shell, cx, "the preview", |s| {
        panel(s).is_some_and(|p| p.preview.is_some() && p.busy.is_none())
    });
    assert!(shell.read_with(cx, |s, _| panel(s).unwrap().client.is_none()));
    assert!(cx.debug_bounds("compose-no-secrets").is_some());
    assert!(cx.debug_bounds("compose-review").is_none());
    assert!(
        cx.debug_bounds("compose-run").is_some(),
        "composing needs no key"
    );
}

#[gpui::test]
fn a_composed_graph_opens_as_a_database_and_answers_a_query(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut app = cx.clone();
        let (shell, cx) = window(choice, None, &mut app);
        cx.simulate_accessibility_activation();
        check_all(&shell, cx, named(&example, ["Agent Memory"; 3]));
        click(cx, "fleet-compose", false);
        wait(&shell, cx, "the preview", |s| {
            panel(s).is_some_and(|p| p.preview.is_some() && p.busy.is_none())
        });
        shell.read_with(cx, |s, _| {
            let Some(stores) = &panel(s).unwrap().preview else {
                panic!("the preview failed");
            };
            let versions: Vec<_> = stores
                .iter()
                .map(|s| {
                    s.survey()
                        .and_then(|s| s.ontology.as_ref())
                        .and_then(|o| o.version.clone())
                })
                .collect();
            assert_eq!(
                versions,
                ["1.3.0", "1.2.0", "1.2.0"].map(|v| Some(v.to_owned()))
            );
            assert!(stores.iter().all(|s| s.exclusion().is_none()));
        });
        for store in ["compose-store-0", "compose-store-1", "compose-store-2"] {
            assert!(cx.debug_bounds(store).is_some());
        }
        assert!(cx.debug_bounds("compose-review").is_some());

        click(cx, "compose-run", false);
        wait(&shell, cx, "the composed database", |s| {
            s.workspace().active().is_some_and(|db| {
                db.state() == &OpenState::Open && s.composed.get(db.id()).is_some()
            })
        });
        let id = shell.read_with(cx, |s, _| {
            assert!(s.fleet.tool.is_none());
            assert_eq!(HeaderMode::of(s), HeaderMode::Composed { stores: 3 });
            assert_eq!(HeaderMode::of(s).label(), "Composed · 3 stores");
            assert!(s.recents().is_empty(), "a composed graph is not a recent");
            s.workspace().active_id().unwrap()
        });
        shell.update(cx, |s, cx| s.select_tab(DatabaseTab::Query, cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("compose-bar").is_some());
        assert!(cx.debug_bounds("mode-pill").is_some());

        // A Query statement runs on the composed graph.
        let statement = "MATCH (n) RETURN n LIMIT 25";
        shell.update(cx, |s, cx| {
            s.open_in_query(id, statement.into(), Params::new(), cx);
            s.run_query(id, RunKind::Run, cx);
        });
        wait(&shell, cx, "the query result", |s| {
            s.workspace()
                .get(id)
                .is_some_and(|db| matches!(db.result(), ResultSlot::Ready(_)))
        });
        let decision = shell.read_with(cx, |s, _| {
            let db = s.workspace().get(id).unwrap();
            let ResultSlot::Ready(result) = db.result() else {
                unreachable!()
            };
            let QueryOutput::Rows(rows) = &result.output else {
                panic!("rows")
            };
            assert_eq!(rows.rows.len(), 7);
            rows.rows
                .iter()
                .find_map(|row| match &row[0] {
                    Value::Node(n) if n.labels == ["Decision"] => Some(n.id),
                    _ => None,
                })
                .expect("the contradicted decision")
        });
        let shown = |s: &Shell| {
            s.workspace()
                .get(id)
                .and_then(|db| db.graph(DatabaseTab::Query))
                .map_or(0, |g| g.nodes().len())
        };
        assert_eq!(shell.read_with(cx, |s, _| shown(s)), 7);

        // The store filter shows what the researcher (B) contributed.
        click(cx, "compose-filter-2", false);
        assert_eq!(shell.read_with(cx, |s, _| shown(s)), 4);
        // B has neither decision nor assignment. Both disputes are still
        // available in the whole snapshot, including the coder's dissent.
        click(cx, "compose-conflicts", false);
        let labels = fleet_accessibility::tree(cx).to_string();
        assert!(labels.contains("Conflicts · 2"));
        assert!(labels.contains("C · coder = superseded"));
        assert!(labels.contains("Task · T-42"));
        assert_eq!(shell.read_with(cx, |s, _| shown(s)), 4);
        click(cx, "compose-conflicts", false);
        click(cx, "compose-filter-0", false);
        assert_eq!(shell.read_with(cx, |s, _| shown(s)), 7);

        // The inspector lists the decision's sources and both statuses.
        shell.update(cx, |s, cx| {
            show_selection(s, id, Some(Selected::Node(decision.to_string().into())), cx)
        });
        for _ in 0..200 {
            if cx.debug_bounds("inspector-sources").is_some() {
                break;
            }
            cx.executor().advance_clock(Duration::from_millis(50));
            shell.update(cx, |_, cx| cx.notify());
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(cx.debug_bounds("inspector-sources").is_some());
        assert!(cx.debug_bounds("inspector-conflict-0").is_some());

        shell.update(cx, |s, cx| s.close_database(id, cx));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn the_compose_demo_opens_its_three_stores(cx: &mut TestAppContext) {
    let (shell, cx) = window(ThemeChoice::Dark, None, cx);
    let example = Example::create().unwrap();
    let composed = compose(&example.plan, None, &CancelToken::new()).unwrap();
    let path = composed.path().to_owned();
    let id = shell.update(cx, |s, cx| s.open_example(example, composed, cx));
    wait(&shell, cx, "the example opens", |s| {
        s.workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
    });
    assert_eq!(
        shell.read_with(cx, |s, _| HeaderMode::of(s).label()),
        "Composed · 3 stores"
    );
    shell.update(cx, |s, cx| s.close_database(id, cx));
    wait(&shell, cx, "the temporary store goes", |_| !path.exists());
}

/// Embeds Ada to one vector and anyone else to another, whatever order the
/// requests arrive in, and counts them.
#[derive(Default)]
struct ByName {
    sent: std::sync::atomic::AtomicUsize,
}

impl ModelClient for ByName {
    fn stream(
        &self,
        _: &Prompt,
        _: &CancelToken,
        _: &mut dyn FnMut(&str),
    ) -> Result<Usage, ModelError> {
        Err(ModelError::InvalidResponse)
    }

    fn embed(&self, _: &str, text: &str, _: &CancelToken) -> Result<Embedding, ModelError> {
        self.sent.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(Embedding {
            vector: if text == "Ada" {
                vec![1., 0.]
            } else {
                vec![0., 1.]
            },
            usage: Usage::default(),
        })
    }
}

#[gpui::test]
fn a_fresh_approval_replaces_the_same_pair_on_an_old_file(cx: &mut TestAppContext) {
    use relatitor_core::fleet::Registry;
    use relatitor_core::fleet::compose::{AcceptedMatch, MatchEnd};
    use relatitor_core::settings::Composition;

    let mut example = Example::create().unwrap();
    let pair = |example: &Example| AcceptedMatch {
        label: "Person".into(),
        left: MatchEnd::reviewed(&example.plan.sources[0].row, "Ada"),
        right: MatchEnd::reviewed(&example.plan.sources[1].row, "Ada"),
    };
    let old = pair(&example);
    // Another project's reviews under the same ontology stay private and
    // survive when the current project's approvals are saved.
    let other = Example::create().unwrap();
    let unrelated = pair(&other);
    let planner = old.left.path.clone();
    let settings = SettingsStore::at(planner.with_file_name("settings"));
    settings
        .save_composition(&Composition {
            ontology_name: "Agent Memory".into(),
            matches: vec![old.clone(), unrelated.clone()],
        })
        .unwrap();

    // Replace the planner with a different file carrying the same words.
    fs::rename(&planner, planner.with_file_name("old-planner")).unwrap();
    fs::rename(&other.plan.sources[0].row.path, &planner).unwrap();
    example.plan.sources[0].row = Registry::default()
        .scan(&Sources {
            recents: vec![planner],
            ..Default::default()
        })
        .rows
        .pop()
        .unwrap();
    let fresh = pair(&example);
    assert_ne!(fresh, old);
    let (shell, cx) = window(ThemeChoice::Dark, Some(settings.clone()), cx);
    wait(&shell, cx, "Fleet settings", |s| s.fleet.ready);
    check_all(&shell, cx, named(&example, ["Agent Memory"; 3]));
    click(cx, "fleet-compose", false);
    wait(&shell, cx, "the preview and saved matches", |s| {
        panel(s).is_some_and(|p| p.preview.is_some() && p.busy.is_none())
    });
    shell.update(cx, |s, _| {
        let panel = s.fleet.compose_panel().unwrap();
        assert_eq!(panel.plan.matches.as_slice(), std::slice::from_ref(&old));
        panel.client = Some(Arc::new(ByName::default()));
    });
    click(cx, "compose-review", false);
    wait(&shell, cx, "the disclosure", |s| {
        panel(s).unwrap().busy.is_none()
    });
    click(cx, "compose-send", false);
    wait(&shell, cx, "the fresh suggestions", |s| {
        panel(s).unwrap().busy.is_none()
    });
    assert!(shell.read_with(cx, |s, _| panel(s).unwrap().plan.matches.contains(&old)));
    click(cx, "compose-accept-above", false);
    shell.read_with(cx, |s, _| {
        let matches = &panel(s).unwrap().plan.matches;
        assert!(matches.contains(&fresh));
        assert!(!matches.contains(&old));
        assert_eq!(matches.len(), 3);
    });
    click(cx, "compose-run", false);
    wait(&shell, cx, "the saved replacement approval", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open)
            && settings
                .composition("Agent Memory")
                .ok()
                .flatten()
                .is_some_and(|c| {
                    c.matches.contains(&fresh)
                        && !c.matches.contains(&old)
                        && c.matches.contains(&unrelated)
                })
    });
    assert!(cx.debug_bounds("compose-missing").is_none());
}

#[gpui::test]
fn semantic_review_discloses_first_and_recompose_keeps_the_matches(cx: &mut TestAppContext) {
    let example = Example::create().unwrap();
    let (shell, cx) = window(ThemeChoice::Light, None, cx);
    cx.simulate_accessibility_activation();
    check_all(&shell, cx, named(&example, ["Agent Memory"; 3]));
    click(cx, "fleet-compose", false);
    wait(&shell, cx, "the preview", |s| {
        panel(s).is_some_and(|p| p.preview.is_some() && p.busy.is_none())
    });
    // Ada in A, B and C, and Bob in C: four names to embed.
    click(cx, "compose-quorum-0", false);
    let client = Arc::new(ByName::default());
    let sent = |client: &ByName| client.sent.load(std::sync::atomic::Ordering::SeqCst);
    shell.update(cx, |s, _| {
        s.fleet.compose_panel().unwrap().client = Some(client.clone())
    });

    click(cx, "compose-review", false);
    wait(&shell, cx, "the disclosure", |s| {
        panel(s).is_some_and(|p| p.busy.is_none())
    });
    assert!(cx.debug_bounds("compose-disclosure").is_some());
    assert!(sent(&client) == 0, "nothing is sent before Send");

    click(cx, "compose-send", false);
    wait(&shell, cx, "the suggestions", |s| {
        panel(s).is_some_and(|p| p.busy.is_none())
    });
    assert_eq!(sent(&client), 4);
    assert!(cx.debug_bounds("compose-suggestion-0").is_some());
    let accepted = |s: &Shell| panel(s).unwrap().plan.matches.len();
    // A callback already queued when a job starts cannot revise its matches.
    shell.update(cx, |s, cx| {
        s.fleet.compose_panel().unwrap().busy = Some("Composing…");
        s.accept_match(0, cx);
        assert_eq!(accepted(s), 0);
        s.fleet.compose_panel().unwrap().busy = None;
    });
    shell.update(cx, |s, cx| s.accept_match(0, cx));
    assert_eq!(shell.read_with(cx, |s, _| accepted(s)), 1);
    // Every Ada pair scores 1 and Ada with Bob 0: the threshold takes three.
    click(cx, "compose-accept-above", false);
    assert_eq!(shell.read_with(cx, |s, _| accepted(s)), 3);

    click(cx, "compose-run", false);
    wait(&shell, cx, "the composed database", |s| {
        s.workspace()
            .active()
            .is_some_and(|db| db.state() == &OpenState::Open && s.composed.get(db.id()).is_some())
    });
    let first = shell.read_with(cx, |s, _| s.workspace().active_id().unwrap());

    // Save as .rl copies the composed graph.
    let out =
        Temp(std::env::temp_dir().join(format!("relatitor-compose-save-{}", std::process::id())));
    fs::create_dir_all(&out.0).unwrap();
    let saved = out.0.join("agent-memory.rl");
    click(cx, "compose-save", false);
    let target = saved.clone();
    cx.simulate_new_path_selection(move |_| Some(target));
    wait(&shell, cx, "the save", |_| saved.exists());

    assert!(
        cx.debug_bounds("compose-missing").is_none(),
        "every match found"
    );

    // A source checkpoint marks the graph stale; Recompose reuses the matches.
    // Ada renamed in A: her two matches with A are no longer found.
    let planner = example.plan.sources[0].row.path.clone();
    let db = relate::Database::open(planner.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("CREATE (:Person {id: 9, name: 'Cy'})")
        .unwrap();
    db.connect()
        .unwrap()
        .query("MATCH (p:Person {name: 'Ada'}) SET p.name = 'Ada L.'")
        .unwrap();
    db.checkpoint().unwrap();
    drop(db);
    wait(&shell, cx, "the stale banner", |s| {
        s.composed.get(first).is_some_and(|o| o.is_stale())
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("compose-stale").is_some());
    click(cx, "compose-recompose", false);
    wait(&shell, cx, "the recomposed database", |s| {
        s.workspace().active().is_some_and(|db| {
            db.id() != first && db.state() == &OpenState::Open && s.composed.get(db.id()).is_some()
        })
    });
    shell.read_with(cx, |s, _| {
        assert!(s.workspace().get(first).is_none());
        let id = s.workspace().active_id().unwrap();
        assert_eq!(s.composed.get(id).unwrap().accepted().len(), 3);
        assert!(!s.composed.get(id).unwrap().is_stale());
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("compose-missing").is_some());
    assert!(
        fleet_accessibility::tree(cx)
            .to_string()
            .contains("Agreement · 2 of 3")
    );
}
