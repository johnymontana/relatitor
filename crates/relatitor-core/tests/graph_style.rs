//! Label colours and graph style saved per database (issue #30): assigned
//! from a fixture's catalog, saved in a settings store in a temporary folder,
//! and read back.

mod support;

use std::path::Path;

use relatitor_core::catalog::Catalog;
use relatitor_core::engine::RelateEngine;
use relatitor_core::graph::style::assign_label_colours;
use relatitor_core::session::{Location, RunOptions, Session};
use relatitor_core::settings::{
    ColourSlot, DatabasePreferences, LabelColours, SettingsStore, StoreIdentity,
};

fn catalog_of(store: &Path) -> Catalog {
    let session = Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()));
    Catalog::load(&session, RunOptions::default())
        .wait()
        .unwrap_or_else(|err| panic!("catalog of {}: {err}", store.display()))
}

/// What one open of `store` does: read the saved colours, assign any label
/// without one from the catalog, and save when that changed something.
fn open_once(settings: &SettingsStore, store: &Path) -> LabelColours {
    let id = StoreIdentity::from_path(store, None);
    let mut prefs = settings.load_database(&id).expect("load the preferences");
    let colours = assign_label_colours(&prefs.label_colours, &catalog_of(store));
    if colours != prefs.label_colours {
        prefs.label_colours = colours.clone();
        settings.save_database(&id, &prefs);
        settings.flush().expect("save the preferences");
    }
    colours
}

#[test]
fn opening_a_fixture_twice_gives_the_same_colours() {
    let Some(basic) = support::fixture("basic") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let first = open_once(&SettingsStore::at(dir.path()), &basic);
    let slot = |label: &str| first.slot(label).map(ColourSlot::index);
    // Person has 30 nodes; City and Company 10 each, so by name.
    assert_eq!(
        (slot("Person"), slot("City"), slot("Company")),
        (Some(0), Some(1), Some(2))
    );
    // A new store object on the same folder, as a second run of the app.
    let second = open_once(&SettingsStore::at(dir.path()), &basic);
    assert_eq!(first, second);
}

#[test]
fn a_swap_and_a_style_round_trip_through_the_settings_store() {
    let dir = tempfile::tempdir().unwrap();
    let id = StoreIdentity::new("/data/news.rl", None);
    let mut prefs = DatabasePreferences::default();
    prefs
        .label_colours
        .assign("Person", ColourSlot::new(0).unwrap());
    prefs
        .label_colours
        .assign("City", ColourSlot::new(1).unwrap());
    // Swap Person into City's slot.
    prefs
        .label_colours
        .assign("Person", ColourSlot::new(1).unwrap());
    let person = prefs.graph_style.label_mut("Person");
    person.caption = Some("name".into());
    person.size = Some(32.5);
    person.size_by = Some("age".into());
    prefs.graph_style.label_mut("Topic").neutral = true;
    prefs
        .graph_style
        .set_colour_by("City", Some("country".into()));
    let knows = prefs.graph_style.relationship_mut("KNOWS");
    knows.width = Some(2.);
    knows.width_by = Some("weight".into());
    knows.caption = Some("since".into());

    let settings = SettingsStore::at(dir.path());
    settings.save_database(&id, &prefs);
    settings.flush().unwrap();
    let read = SettingsStore::at(dir.path()).load_database(&id).unwrap();
    assert_eq!(read, prefs);
    assert_eq!(read.label_colours.slot("City"), ColourSlot::new(0));
}
