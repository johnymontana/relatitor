//! #711. Real Fleet selection and file prompt, with a private batch per theme.
use super::*;
use crate::shell::{
    home::tests::{Temp, click, window},
    store,
    tests::{focused_label, press},
};
use gpui::{TestAppContext, VisualTestContext};
use relatitor_core::{
    fleet::{Registry, Sources},
    settings::{SettingsStore, ThemeChoice},
};
use std::fs;

fn tree(cx: &mut VisualTestContext) -> serde_json::Value {
    cx.update(|w, _| serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap())
}

fn preview(cx: &mut VisualTestContext) {
    click(cx, "fleet-actions", false);
    press("tab tab tab enter", cx);
    assert!(cx.did_prompt_for_paths());
    cx.simulate_path_prompt_response(|options| {
        assert!(options.files && !options.directories && !options.multiple);
        Some(vec![
            store::repository_root().join("fixtures/src/ontology.yaml"),
        ])
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("ontology-source").is_some());
    assert_eq!(focused_label(cx), "Ontology destinations");
}

#[gpui::test]
fn ontology_targets_keep_paths_and_each_scroll_position_until_back(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        let root = Temp(std::env::temp_dir().join(format!(
            "relatitor-ontology-targets-{theme:?}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        )));
        let stores = store::agent_context(&root.0).unwrap();
        let paths = [stores.docs, stores.coding, stores.compatibility];
        let originals = paths.each_ref().map(|p| fs::read(p).unwrap());
        let settings = SettingsStore::at(root.0.join("settings"));
        let mut app = cx.new_app();
        let (shell, cx) = window(theme, Some(settings.clone()), &mut app);
        cx.simulate_accessibility_activation();
        let mut snapshot = Registry::default().scan(&Sources {
            recents: paths.to_vec(),
            ..Default::default()
        });
        let name = "A long duplicate destination ".repeat(14);
        for row in &mut snapshot.rows {
            row.context.correction = Some(name.clone());
        }
        shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
        cx.run_until_parked();
        click(cx, "fleet-check-0", false);
        click(cx, "fleet-check-2", true);
        preview(cx);

        // Fleet can rescan to a smaller, reordered set during review.
        let refreshed = Registry::default().scan(&Sources {
            recents: vec![paths[2].clone(), paths[0].clone()],
            ..Default::default()
        });
        assert_eq!(refreshed.rows.len(), 2);
        shell.update(cx, |s, cx| s.fleet.replace(refreshed, cx));
        cx.run_until_parked();

        let labels = tree(cx);
        for (i, path) in paths.iter().enumerate() {
            let prefix = format!(
                "{}\n{}\nSave · ",
                source_label(i, &name),
                path.canonicalize().unwrap().display()
            );
            assert!(
                labels["nodes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .any(|node| node["aria"]["label"]
                        .as_str()
                        .is_some_and(|text| text.starts_with(&prefix))),
                "{prefix}"
            );
        }
        let pinned = |cx: &mut VisualTestContext| {
            [
                "ontology-source",
                "ontology-destination-0",
                "ontology-path",
                "ontology-counts",
            ]
            .map(|id| {
                let b = cx.debug_bounds(id).unwrap();
                assert!(
                    b.left() >= px(0.) && b.right() <= px(1280.) && b.size.width > px(80.),
                    "{id} {b:?}"
                );
                assert!(
                    b.top() > px(0.)
                        && b.bottom() < cx.debug_bounds("ontology-changes").unwrap().top()
                );
                b
            })
        };
        let before = pinned(cx);
        let body = cx.debug_bounds("ontology-changes").unwrap();
        assert!(
            body.bottom() <= px(776.) && body.size.height > px(280.),
            "{body:?}"
        );
        press("tab enter", cx);
        press("pagedown pagedown", cx);
        let scrolled = cx.debug_bounds("ontology-yaml").unwrap();
        assert!(
            scrolled.top() < body.top() - body.size.height && scrolled.bottom() > body.bottom()
        );
        assert_eq!(pinned(cx), before);
        press("down", cx);
        assert!(cx.debug_bounds("ontology-destination-1").is_some());
        assert!(cx.debug_bounds("ontology-yaml").is_none());
        press("tab enter", cx);
        let removal = cx.debug_bounds("ontology-current-removal").unwrap();
        assert!(
            removal.top() >= body.top() && removal.bottom() <= body.bottom(),
            "{removal:?}"
        );
        press("enter", cx);
        let second = cx.debug_bounds("ontology-current-removal").unwrap();
        assert!(second.top() >= body.top() && second.bottom() <= body.bottom());
        shell.update(cx, |s, _| {
            let targets = current(s).unwrap();
            let target = &targets.rows[1];
            let active = target.position.removal.unwrap();
            assert!(target.diff[active].group == Group::Removed);
            assert_eq!(target.diff[active].rank, 1);
            assert!(
                targets
                    .rows
                    .iter()
                    .all(|target| target.diff.iter().any(|row| row.group == Group::Removed))
            );
        });
        press("end", cx);
        assert!(cx.debug_bounds("ontology-destination-2").is_some());
        press("home", cx);
        assert_eq!(pinned(cx), before);
        assert_eq!(cx.debug_bounds("ontology-yaml"), Some(scrolled));
        press("down", cx);
        assert_eq!(cx.debug_bounds("ontology-current-removal"), Some(second));
        press("shift-tab shift-tab shift-tab shift-tab enter", cx);
        assert!(cx.debug_bounds("fleet-confirm").is_none());
        for (path, before) in paths.into_iter().zip(originals) {
            assert_eq!(fs::read(&path).unwrap(), before);
            assert!(
                settings
                    .ontology_versions(&relatitor_core::settings::StoreIdentity::from_path(
                        &path, None
                    ))
                    .unwrap()
                    .is_empty()
            );
        }
    }
}

#[gpui::test]
fn ontology_targets_confirm_names_only_changes_and_rechecks_the_store(cx: &mut TestAppContext) {
    use crate::shell::home::maintenance::Outcome;
    use relatitor_core::{engine::store_metadata, settings::StoreIdentity};

    let root = Temp(std::env::temp_dir().join(format!(
        "relatitor-copy-ontology-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    )));
    let stores = store::agent_context(&root.0).unwrap();
    let same = root.0.join("unchanged.rl");
    store::build_store(
        &store::repository_root().join("fixtures/src"),
        "basic.cypher",
        Some("ontology.yaml"),
        &same,
    )
    .unwrap();
    let same_bytes = fs::read(&same).unwrap();
    let paths = [stores.docs, stores.coding, stores.compatibility, same]
        .map(|path| path.canonicalize().unwrap());
    let snapshot = Registry::default().scan(&Sources {
        recents: paths.to_vec(),
        ..Default::default()
    });
    let settings = SettingsStore::at(root.0.join("settings"));
    let (shell, cx) = window(ThemeChoice::Light, Some(settings.clone()), cx);
    cx.simulate_accessibility_activation();
    shell.update(cx, |s, cx| s.fleet.replace(snapshot, cx));
    cx.run_until_parked();
    click(cx, "fleet-check-0", false);
    click(cx, "fleet-check-3", true);
    let parked = root.0.join("parked.rl");
    fs::rename(&paths[2], &parked).unwrap();
    preview(cx);
    let labels = tree(cx);
    let confirm = labels["nodes"]
        .as_object()
        .unwrap()
        .values()
        .filter_map(|node| node["aria"]["label"].as_str())
        .find(|label| label.starts_with("Confirm copy ontology"))
        .unwrap();
    assert_eq!(
        confirm,
        format!(
            "Confirm copy ontology to A · {}, B · {} only",
            paths[0].display(),
            paths[1].display()
        )
    );
    press("tab enter", cx);
    press("end", cx);
    assert!(cx.debug_bounds("ontology-destination-3").is_some());
    assert!(cx.debug_bounds("ontology-changes").is_none());
    press("up", cx);
    assert!(cx.debug_bounds("ontology-destination-2").is_some());
    assert!(cx.debug_bounds("ontology-changes").is_none());
    shell.update(cx, |s, _| {
        let targets = current(s).unwrap();
        assert!(
            targets.rows[2]
                .entry
                .skip_reason()
                .unwrap()
                .contains("unavailable")
        );
        assert_eq!(
            targets.rows[3].entry.skip_reason(),
            Some("Already has this ontology.")
        );
    });
    let constraints = || {
        store_metadata(&paths[0])
            .unwrap()
            .catalog
            .unwrap()
            .constraints
    };
    let original_constraints = constraints();
    fs::copy(&parked, &paths[1]).unwrap();
    press("shift-tab enter", cx);
    shell.update(cx, |s, _| {
        let State::Finished(results) = &s.batch().unwrap().state else {
            panic!("batch incomplete")
        };
        let [
            Outcome::Completed(_),
            Outcome::Skipped(reason),
            Outcome::Skipped(_),
            Outcome::Skipped(_),
        ] = results.as_slice()
        else {
            panic!("{results:?}")
        };
        assert!(reason.contains("changed since review"));
    });
    assert_eq!(constraints(), original_constraints);
    assert_eq!(fs::read(&paths[1]).unwrap(), fs::read(parked).unwrap());
    assert!(!paths[2].exists());
    assert_eq!(fs::read(&paths[3]).unwrap(), same_bytes);
    for (i, path) in paths.iter().enumerate() {
        let history = settings
            .ontology_versions(&StoreIdentity::from_path(path, None))
            .unwrap();
        assert_eq!(history.len(), usize::from(i == 0));
    }
    drop(relate::Database::open(paths[0].to_str().unwrap()).unwrap());
}

#[test]
fn removal_navigation_follows_the_ordered_diff_rows() {
    let row = |group, index| DiffRow {
        group,
        index,
        rank: 0,
        count: 1,
    };
    // The second removal comes before the change in the underlying review.
    let rows = [
        row(Group::Removed, 0),
        row(Group::Added, 3),
        row(Group::Removed, 1),
        row(Group::Changed, 2),
    ];
    let mut position = Position {
        show_lines: true,
        ..Position::default()
    };
    for index in [0, 2, 0] {
        assert!(position.next_removal(&rows));
        assert_eq!(position.removal, Some(index));
        assert!(!position.show_lines);
    }
}
