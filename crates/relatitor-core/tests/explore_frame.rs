//! The Explore frame on the fixtures (issue #42): which lenses each fixture's
//! type profile offers, and Show Cypher against the filter compiler and the
//! engine.

mod support;

use std::path::Path;

use relatitor_core::catalog::Catalog;
use relatitor_core::engine::RelateEngine;
use relatitor_core::explore::filter::{TextMatch, compile};
use relatitor_core::explore::frame::{
    Availability, ExploreFrame, lens_availability, lens_output, show_cypher,
};
use relatitor_core::explore::{TypeProfile, profile_types};
use relatitor_core::session::{Location, RunOptions, Session};
use relatitor_core::settings::Lens;
use support::{fixture, fixture_rl};

fn open(store: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()))
}

fn profile_of(session: &Session) -> TypeProfile {
    let catalog = Catalog::load(session, RunOptions::background(session.safe_mode()))
        .wait()
        .expect("the catalog loads");
    profile_types(
        session,
        &catalog,
        RunOptions::background(session.safe_mode()),
    )
    .wait()
    .expect("the profile is read")
}

fn offered(profile: &TypeProfile) -> Vec<Lens> {
    lens_availability(Some(profile))
        .into_iter()
        .filter(|(_, a)| *a == Availability::Offered)
        .map(|(lens, _)| lens)
        .collect()
}

/// Both forms of fixture `name`, as many as are built.
fn stores(name: &str) -> Vec<std::path::PathBuf> {
    [fixture(name), fixture_rl(name)]
        .into_iter()
        .flatten()
        .collect()
}

/// Acceptance 1: with `basic` only Graph and Table are offered, and Time
/// for `Company.founded`, integer years read as inferred dates (issue #336).
#[test]
fn basic_offers_only_graph_and_table() {
    for store in stores("basic") {
        let profile = profile_of(&open(&store));
        assert_eq!(
            offered(&profile),
            [Lens::Graph, Lens::Table, Lens::Time],
            "{}",
            store.display()
        );
    }
}

/// Acceptance 1: with `typed`, Map and Time are offered too.
#[test]
fn typed_adds_map_and_time() {
    for store in stores("typed") {
        let profile = profile_of(&open(&store));
        assert_eq!(
            offered(&profile),
            [Lens::Graph, Lens::Table, Lens::Map, Lens::Time],
            "{}",
            store.display()
        );
    }
}

/// The sensor readings of `findings` chain, but score under the Reader's
/// threshold; `document` scores over it.
#[test]
fn reader_is_offered_for_document_and_not_for_findings() {
    for store in stores("findings") {
        let profile = profile_of(&open(&store));
        assert!(profile.document.is_some(), "a candidate is found");
        assert!(!offered(&profile).contains(&Lens::Reader));
    }
    for store in stores("document") {
        let profile = profile_of(&open(&store));
        assert!(offered(&profile).contains(&Lens::Reader));
    }
}

#[test]
fn vectors_is_offered_for_the_vectors_fixture() {
    for store in stores("vectors") {
        let profile = profile_of(&open(&store));
        assert!(offered(&profile).contains(&Lens::Vectors));
    }
}

/// Acceptance 2: what Show Cypher shows is the compiler's statement, and it
/// runs on the store, read-only, under safe mode.
#[test]
fn show_cypher_matches_the_compiler_and_runs() {
    for store in stores("basic") {
        let session = open(&store);
        let mut frame = ExploreFrame::new();
        frame.set_label("Person");
        frame.filter.as_mut().unwrap().text = Some(TextMatch {
            text: "PERSON 0".into(),
            property: Some("name".into()),
            index: None,
        });
        let shown = show_cypher(&frame).unwrap().expect("it compiles");
        let compiled = compile(frame.filter.as_ref().unwrap(), &lens_output(frame.lens)).unwrap();
        assert_eq!(shown, compiled);
        let rows = session
            .run(
                &shown.statement,
                shown.params.clone(),
                RunOptions::background(true),
            )
            .wait()
            .expect("the statement runs under safe mode");
        // Person 00 to Person 09, ignoring case.
        assert_eq!(rows.rows.len(), 10, "{}", store.display());
    }
}
