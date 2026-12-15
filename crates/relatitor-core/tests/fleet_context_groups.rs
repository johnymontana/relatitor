//! AF1 and AF22. Every store is disposable, including settings aliases.
mod support;

use std::fs;
use std::path::Path;
use std::time::Duration;

use relate::Database;
use relatitor_core::{
    engine::RelateEngine,
    fleet::{
        Registry, Row, Sources,
        context::{Context, OntologyStatus, State},
        table::{Entry, GroupBy, GroupKey, Table},
    },
    ontology::{self, ConfirmedEdit, Document},
    session::{CancelToken, Location, RunOptions, Session, SessionError},
};
use support::builder::agent_context;

const DOCS: &str = include_str!("../../../fixtures/src/agent-context/docs.yaml");

fn watched(folder: &Path) -> Sources {
    Sources {
        watched_folders: vec![folder.to_owned()],
        ..Default::default()
    }
}

fn list(sources: &Sources) -> Table {
    let mut table = Table::default();
    table.replace(Registry::default().scan(sources));
    table
}

fn row<'a>(table: &'a Table, name: &str) -> &'a Row {
    table
        .snapshot()
        .rows
        .iter()
        .find(|row| row.name() == name)
        .unwrap()
}

fn select_all(table: &mut Table) {
    table.clear_selection();
    for i in 0..table.entries().len() {
        if matches!(table.entries()[i], Entry::Store(_)) {
            table.click(i, true, false);
        }
    }
}

fn check(table: &mut Table) {
    let scope = table.ontology_check();
    let n = scope.targets().len();
    let results = scope.run(None, &CancelToken::new()).unwrap();
    assert_eq!(results.len(), n);
    for result in &results {
        assert!(
            result.result.is_ok(),
            "{:?}: {:?}",
            result.identity,
            result.result
        );
    }
    table.apply_checks(results);
}

fn group(table: &Table, name: &str, size: usize) -> usize {
    table
        .entries()
        .iter()
        .position(|entry| {
            matches!(entry,
                Entry::Group { key, members, .. } if key.heading() == name && members.len() == size
            )
        })
        .unwrap_or_else(|| panic!("missing {name} ({size})"))
}

fn make(path: &Path, name: Option<&str>) {
    Database::open(path.to_str().unwrap())
        .unwrap()
        .checkpoint()
        .unwrap();
    if let Some(name) = name {
        let doc = Document::parse(DOCS.replace("Agent Memory", &format!("{name:?}"))).unwrap();
        ontology::commit(
            path,
            None,
            ConfirmedEdit::Save(&doc),
            RunOptions::background(),
        )
        .unwrap();
    }
}

fn stored(path: &Path) -> String {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    ontology::get(&session, RunOptions::background())
        .wait()
        .unwrap()
        .unwrap()
}

// Count actual Session::open calls on this test's thread. Registry::scan
// and all Table operations are synchronous. Verify the probe with a read.
thread_local! { static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
struct Opens;
impl log::Log for Opens {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        if record.target() == "relatitor_core::session::open" {
            OPENS.set(OPENS.get() + 1);
        }
    }
    fn flush(&self) {}
}

#[test]
fn listing_correcting_and_regrouping_never_open_a_database() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let stores = agent_context(&root.join("initial")).unwrap();
    let mut sources = Sources::default();
    for (folder, source) in [
        ("Docs", stores.docs),
        ("Exporter", stores.coding),
        ("run-81", stores.compatibility),
    ] {
        let dir = root.join(folder);
        fs::create_dir(&dir).unwrap();
        let path = dir.join("memory.rl");
        fs::rename(source, &path).unwrap();
        sources.recents.push(path);
    }
    #[cfg(unix)]
    {
        let alias = root.join("alias.rl");
        std::os::unix::fs::symlink(&sources.recents[0], &alias).unwrap();
        sources.recents.push(alias);
    }
    log::set_logger(&Opens).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let mut table = list(&sources);
    assert_eq!(
        table
            .snapshot()
            .rows
            .iter()
            .map(Row::context_name)
            .collect::<Vec<_>>(),
        ["Docs", "Exporter", "run-81"]
    );
    let id = table.snapshot().rows[1].identity();
    table.correct_context(&id, "  Coding agent · Exporter ");
    let index = group(&table, "memory", 3);
    table.click(index, true, false);
    table.group_by(GroupBy::Ontology);
    table.collapse(group(&table, "Not checked", 3));
    table.filter("coding");
    assert_eq!(table.targets().len(), 1);
    let plan = table.ontology_check();
    let target = &plan.targets()[0];
    assert_eq!(target.context_name(), "Coding agent · Exporter");
    assert_eq!(target.name(), "memory.rl");
    assert_eq!(target.path, sources.recents[1].canonicalize().unwrap());
    let cancelled = CancelToken::new();
    cancelled.cancel();
    assert!(plan.run(None, &cancelled).unwrap().is_empty());
    table.replace(Registry::default().scan(&sources));
    table.correct_context(&id, " ");
    table.filter("");
    assert_eq!(table.snapshot().rows[1].context_name(), "Exporter");
    table.group_by(GroupBy::Filename);
    group(&table, "memory", 3);
    assert_eq!(OPENS.get(), 0);
    stored(&id.path);
    assert_eq!(OPENS.get(), 1);
}

#[test]
fn explicit_checks_are_frozen_read_only_and_group_versions_across_a_restart() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("stores");
    let stores = agent_context(&dir).unwrap();
    let paths = [stores.docs, stores.coding, stores.compatibility];
    let bytes = || paths.each_ref().map(|path| fs::read(path).unwrap());
    let before = bytes();
    let sources = watched(&dir);
    let mut table = list(&sources);
    table.filter("memory-not-in-path");
    assert!(table.entries().is_empty());
    table.filter("");
    table.click(0, true, false);
    table.click(1, true, false);
    let scope = table.ontology_check();
    assert_eq!(scope.targets().len(), 2);
    table.filter("run-81");
    table.click(0, true, false);
    let results = scope.run(None, &CancelToken::new()).unwrap();
    assert_eq!(results.len(), 2);
    table.apply_checks(results);
    assert_eq!(row(&table, "run-81.rl").context.state, State::NotChecked);
    check(&mut table);
    assert_eq!(before, bytes());
    let mut fresh = Registry::default().scan(&sources);
    for current in &mut fresh.rows {
        let saved = &row(&table, &current.name()).context;
        let cache: Context = serde_json::from_slice(&serde_json::to_vec(saved).unwrap()).unwrap();
        assert!(current.restore_context(&current.identity(), &cache));
        assert!(current.context.checked_at.is_some());
        assert_eq!(current.context.checked_at, saved.checked_at);
    }
    let mut reopened = Table::default();
    reopened.replace(fresh);
    reopened.group_by(GroupBy::Ontology);
    let index = group(&reopened, "Agent Memory", 2);
    group(&reopened, "Test Results", 1);
    let docs = row(&reopened, "docs.rl").context.last.as_ref().unwrap();
    assert_eq!(docs.id.as_deref(), Some("docs-memory"));
    assert_eq!(docs.version.as_deref(), Some("1.2.0"));
    assert_eq!(
        row(&reopened, "exporter.rl")
            .context
            .last
            .as_ref()
            .unwrap()
            .version
            .as_deref(),
        Some("1.3.0")
    );

    let earlier = reopened.revision();
    reopened.filter("exporter");
    reopened.click_at(earlier, index, true, false);
    assert!(reopened.targets().is_empty());
    reopened.click(group(&reopened, "Agent Memory", 1), true, false);
    reopened.filter("");
    assert_eq!(reopened.targets().len(), 1);
    assert_eq!(reopened.targets()[0].name(), "exporter.rl");
    let old = reopened.revision();
    fs::rename(&paths[1], temp.path().join("removed.rl")).unwrap();
    reopened.replace(Registry::default().scan(&sources));
    reopened.click_at(old, 0, true, false);
    assert!(reopened.targets().is_empty());
}

#[test]
fn top_level_names_are_trimmed_case_sensitive_and_distinct_from_absence() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cases = [
        ("a.rl", Some("  Agent Memory   ")),
        ("b.rl", Some("Agent memory")),
        ("c.rl", Some("   ")),
        ("d.rl", None),
        ("included-plain.rl", Some("  No ontology  ")),
        ("included-quoted.rl", Some("“No ontology”")),
    ];
    for (file, name) in cases {
        make(&root.join(file), name);
    }
    let sources = watched(root);
    let mut registry = Registry::default();
    let mut table = Table::default();
    table.replace(registry.scan(&sources));
    select_all(&mut table);
    check(&mut table);
    table.group_by(GroupBy::Ontology);
    group(&table, "Agent Memory", 1);
    group(&table, "Agent memory", 1);
    group(&table, "Unnamed ontology", 1);
    assert_eq!(row(&table, "c.rl").context.state, State::Unnamed);
    assert_eq!(row(&table, "d.rl").context.state, State::NoOntology);

    let keys = [
        GroupKey::OntologyStatus(OntologyStatus::NoOntology),
        GroupKey::NamedOntology("No ontology".into()),
        GroupKey::NamedOntology("“No ontology”".into()),
    ];
    assert_eq!(
        keys.each_ref().map(GroupKey::heading),
        ["No ontology", "“No ontology”", "““No ontology””"]
    );
    let bucket = |table: &Table, key: &GroupKey| {
        table
            .entries()
            .iter()
            .enumerate()
            .find_map(|(index, entry)| {
                if let Entry::Group {
                    key: candidate,
                    members,
                    collapsed,
                } = entry
                    && candidate == key
                {
                    assert_eq!(members.len(), 1);
                    Some((index, *collapsed))
                } else {
                    None
                }
            })
    };
    let index = |table: &Table, which: usize| bucket(table, &keys[which]).unwrap().0;
    let folds = |table: &Table| {
        keys.each_ref()
            .map(|key| bucket(table, key).map(|(_, fold)| fold))
    };

    for (which, (file, _)) in cases[3..].iter().enumerate() {
        table.clear_selection();
        table.collapse(index(&table, which));
        assert_eq!(folds(&table), std::array::from_fn(|i| Some(i == which)));
        table.click(index(&table, which), true, false);
        assert_eq!(
            table.targets().iter().map(Row::name).collect::<Vec<_>>(),
            [*file]
        );
        table.collapse(index(&table, which));
        assert_eq!(folds(&table), [Some(false); 3]);
    }

    table.collapse(index(&table, 0));
    table.collapse(index(&table, 2));
    table.filter("included");
    assert_eq!(folds(&table), [None, Some(false), Some(true)]);
    table.filter("");
    assert_eq!(folds(&table), [Some(true), Some(false), Some(true)]);

    // The watcher can debounce the active snapshot while still remembering
    // that a writer invalidated the previous ontology name.
    let writer_path = root.join(cases[4].0);
    let writer = Database::open(writer_path.to_str().unwrap()).unwrap();
    registry.scan(&sources);
    drop(writer);
    table.replace(registry.scan(&sources));
    assert_eq!(folds(&table), [Some(true), None, Some(true)]);
    group(&table, "Needs fresh check", 1);
    let stale = &row(&table, cases[4].0).context;
    assert_eq!(stale.state, State::NeedsCheck);
    assert_eq!(
        stale.last.as_ref().unwrap().name.as_deref(),
        Some("No ontology")
    );
}

#[test]
fn locked_and_failed_refreshes_leave_only_dated_hints_and_others_continue() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("stores");
    let stores = agent_context(&dir).unwrap();
    let sources = watched(&dir);
    let mut table = list(&sources);
    select_all(&mut table);
    check(&mut table);
    let checked = row(&table, "docs.rl").context.checked_at;
    let check_again = table.ontology_check();
    let writer = Database::open(stores.docs.to_str().unwrap()).unwrap();
    let alias = temp.path().join("settings.rl");
    fs::hard_link(&stores.coding, &alias).unwrap();
    let results = check_again.run(Some(&alias), &CancelToken::new()).unwrap();
    assert_eq!(results.len(), 3);
    assert!(
        results
            .iter()
            .any(|c| matches!(c.result, Err(SessionError::Locked { .. })))
    );
    table.apply_checks(results);
    let docs = &row(&table, "docs.rl").context;
    assert_eq!(docs.state, State::Busy);
    assert_eq!(docs.checked_at, checked);
    assert_eq!(
        docs.last.as_ref().unwrap().name.as_deref(),
        Some("Agent Memory")
    );
    let coding = &row(&table, "exporter.rl").context;
    assert!(matches!(coding.state, State::Failed(_)));
    assert!(coding.group_name().is_none() && coding.last.is_some());
    table.group_by(GroupBy::Ontology);
    group(&table, "Busy", 1);
    group(&table, "Check failed", 1);
    group(&table, "Test Results", 1);
    drop(writer);
    table.replace(Registry::default().scan(&sources));
    assert_eq!(row(&table, "docs.rl").context.state, State::NeedsCheck);
    check(&mut table);
    group(&table, "Agent Memory", 2);
}

#[test]
fn same_facts_still_invalidate_a_changed_stamp_or_an_observed_writer() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("store.rl");
    make(&path, Some("Old name"));
    let sources = watched(temp.path());
    let mut registry = Registry::default();
    let mut table = Table::default();
    table.replace(registry.scan(&sources));
    select_all(&mut table);
    check(&mut table);
    let prior = table.snapshot().clone();
    let late = table
        .ontology_check()
        .run(None, &CancelToken::new())
        .unwrap();
    let changed = path.metadata().unwrap().modified().unwrap() + Duration::from_secs(10);
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(changed)
        .unwrap();
    let fresh = registry.scan(&sources);
    assert_eq!(prior.rows[0].metadata, fresh.rows[0].metadata);
    assert_ne!(prior.rows[0].context, fresh.rows[0].context);
    table.replace(fresh);
    table.apply_checks(late);
    assert_eq!(table.snapshot().rows[0].context.state, State::NeedsCheck);
    check(&mut table);
    let writer = Database::open(path.to_str().unwrap()).unwrap();
    registry.scan(&sources); // the watcher can debounce the active snapshot
    drop(writer);
    table.replace(registry.scan(&sources));
    assert_eq!(table.snapshot().rows[0].context.state, State::NeedsCheck);
}

#[test]
fn a_review_keeps_writer_history_across_single_store_refreshes() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("store.rl");
    make(&path, Some("Agent Memory"));
    let sources = watched(temp.path());
    let mut registry = Registry::default();
    let mut table = Table::default();
    table.replace(registry.scan(&sources));
    select_all(&mut table);
    let key = table.targets()[0].identity();
    table.correct_context(&key, "Docs");
    check(&mut table);
    let before = table.targets()[0].refreshed(None).unwrap();
    let writer = Database::open(path.to_str().unwrap()).unwrap();
    assert_eq!(
        registry.scan(&sources).rows[0].status,
        relatitor_core::fleet::Status::WriterActive
    );
    drop(writer);
    table.replace(registry.scan(&sources));
    let after = &table.targets()[0];
    assert_eq!(after.metadata, before.metadata);
    assert_eq!(after.status, before.status);
    assert!(!after.same_observation(&before));
    let reviewed = after.refreshed(None).unwrap();
    assert_eq!(reviewed.context_name(), "Docs");
    assert_eq!(reviewed.context.state, State::NeedsCheck);
    assert!(!reviewed.same_observation(&before));
    assert!(registry.scan(&sources).rows[0].same_observation(&reviewed));
    assert!(
        reviewed
            .refreshed(None)
            .unwrap()
            .same_observation(&reviewed)
    );
}

#[test]
fn a_confirmed_change_beats_an_older_read_and_replacement_clears_attribution() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("store.rl");
    make(&path, Some("Agent Memory"));
    let sources = watched(temp.path());
    let mut table = list(&sources);
    select_all(&mut table);
    check(&mut table);
    let before = table.targets().remove(0);
    let key = before.identity();
    let earlier = table
        .ontology_check()
        .run(None, &CancelToken::new())
        .unwrap();
    let latest = table
        .ontology_check()
        .run(None, &CancelToken::new())
        .unwrap();
    let at = latest[0].at;
    assert_eq!(table.apply_checks(latest), std::slice::from_ref(&key));
    assert!(table.apply_checks(earlier).is_empty());
    assert_eq!(table.targets()[0].context.checked_at, Some(at));
    let late = table
        .ontology_check()
        .run(None, &CancelToken::new())
        .unwrap();
    let draft = Document::parse(DOCS.replace("Agent Memory", "New name")).unwrap();
    assert_eq!(
        table.targets()[0].context.group_name(),
        Some("Agent Memory")
    );
    ontology::commit(
        &path,
        Some(&stored(&path)),
        ConfirmedEdit::Save(&draft),
        RunOptions::background(),
    )
    .unwrap();
    table.replace(Registry::default().scan(&sources));
    table.confirmed_ontology(&before, Some(&draft));
    table.apply_checks(late);
    assert_eq!(table.targets()[0].context.group_name(), Some("New name"));
    table.invalidate_ontology(&key);
    assert_eq!(table.targets()[0].context.state, State::NeedsCheck);
    ontology::commit(
        &path,
        Some(&stored(&path)),
        ConfirmedEdit::Drop,
        RunOptions::background(),
    )
    .unwrap();
    table.replace(Registry::default().scan(&sources));
    table.confirmed_ontology(&before, None);
    assert_eq!(table.targets()[0].context.state, State::NoOntology);
    table.correct_context(&key, "Original");
    let pending = table.ontology_check();
    fs::rename(&path, temp.path().join("moved.rl")).unwrap();
    make(&path, Some("Other"));
    let results = pending.run(None, &CancelToken::new()).unwrap();
    assert!(results[0].result.is_err());
    table.replace(Registry::default().scan(&sources));
    table.apply_checks(results);
    table.confirmed_ontology(&before, Some(&draft));
    assert!(table.targets().is_empty());
    for row in &table.snapshot().rows {
        assert_eq!(row.context.state, State::NotChecked);
        assert!(row.context.correction.is_none());
    }
}

#[test]
fn a_fresh_read_keeps_the_arrival_time_of_a_newly_watched_store() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("store.rl");
    let sources = watched(temp.path());
    let mut registry = Registry::default();
    assert!(registry.scan(&sources).rows.is_empty());
    make(&path, Some("Agent Memory"));
    let selected = registry.scan(&sources).rows.remove(0);
    let reviewed = selected.refreshed(None).unwrap();
    make(&temp.path().join("other.rl"), None);
    let next = registry.scan(&sources);
    assert_eq!(next.rows.len(), 2);
    assert!(next.rows[1].same_observation(&reviewed));
    let away = temp.path().join("away");
    fs::rename(&path, &away).unwrap();
    assert_eq!(registry.scan(&sources).rows.len(), 1);
    fs::rename(&away, path).unwrap();
    assert!(!registry.scan(&sources).rows[1].same_observation(&reviewed));
}

#[test]
fn a_missing_path_that_returns_during_debounce_requires_fresh_selection() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("store.rl");
    let moved = temp.path().join("away");
    make(&path, Some("Old name"));
    let sources = watched(temp.path());
    let mut registry = Registry::default();
    let mut table = Table::default();
    table.replace(registry.scan(&sources));
    select_all(&mut table);
    check(&mut table);
    fs::rename(&path, &moved).unwrap();
    assert!(registry.scan(&sources).rows.is_empty());
    fs::rename(&moved, &path).unwrap();
    table.replace(registry.scan(&sources));
    assert!(table.targets().is_empty());
    assert_eq!(table.snapshot().rows[0].context.state, State::NotChecked);
}
