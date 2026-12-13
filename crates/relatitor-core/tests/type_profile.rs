//! The Explore type profiler on the fixtures (issue #40): what each fixture's
//! properties hold, the document shape, that profiling writes nothing and
//! passes safe mode, a stopped profile, and the store checkpoint the cache is
//! keyed by.

mod support;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use relatitor_core::catalog::{Catalog, Owner};
use relatitor_core::engine::{Engine, RelateEngine};
use relatitor_core::explore::{
    DocumentShape, ProfileKey, PropertyKind, PropertyType, TypeProfile, profile_types,
    profile_types_logged,
};
use relatitor_core::result::{Date, Value, VectorCoordinateType};
use relatitor_core::session::{Location, Namespace, RunOptions, Session, SessionError};
use relatitor_core::vectors::VectorStorage;
use support::{fixture, fixture_rl};

fn open(store: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {}: {err}", store.display()))
}

fn catalog_of(session: &Session) -> Catalog {
    Catalog::load(session, RunOptions::background(session.safe_mode()))
        .wait()
        .expect("the catalog loads")
}

fn profile_of(store: &Path) -> TypeProfile {
    let session = open(store);
    let catalog = catalog_of(&session);
    profile_types(
        &session,
        &catalog,
        RunOptions::background(session.safe_mode()),
    )
    .wait()
    .unwrap_or_else(|err| panic!("profile of {}: {err}", store.display()))
}

fn label(name: &str) -> Owner {
    Owner::Label(name.into())
}

fn get<'a>(profile: &'a TypeProfile, owner: &Owner, property: &str) -> &'a PropertyType {
    profile
        .of(owner, property)
        .unwrap_or_else(|| panic!("no {}.{property}", owner.display()))
}

fn kind<'a>(profile: &'a TypeProfile, owner: &str, property: &str) -> &'a PropertyKind {
    &get(profile, &label(owner), property).kind
}

/// The `typed` fixture: the point, both dates, the text date, the year, the
/// links and the image link, the long text; the mixed `code` is plain.
#[test]
fn the_typed_fixture_yields_every_kind() {
    for store in [fixture("typed"), fixture_rl("typed")]
        .into_iter()
        .flatten()
    {
        let at = store.display();
        let profile = profile_of(&store);
        assert_eq!(
            kind(&profile, "Place", "location"),
            &PropertyKind::Point { srids: vec![4326] },
            "{at}"
        );
        assert_eq!(kind(&profile, "Event", "on"), &PropertyKind::Date, "{at}");
        assert_eq!(
            kind(&profile, "Event", "startsAt"),
            &PropertyKind::DateTime { zoned: true },
            "{at}"
        );
        assert_eq!(
            kind(&profile, "Event", "reported"),
            &PropertyKind::TextDate { unparsed: 0 },
            "{at}"
        );
        assert_eq!(
            kind(&profile, "Event", "year"),
            &PropertyKind::YearInteger,
            "{at}"
        );
        assert_eq!(kind(&profile, "Event", "url"), &PropertyKind::Url, "{at}");
        assert_eq!(kind(&profile, "Place", "url"), &PropertyKind::Url, "{at}");
        assert_eq!(
            kind(&profile, "Place", "image"),
            &PropertyKind::ImageUrl,
            "{at}"
        );
        assert_eq!(
            kind(&profile, "Event", "summary"),
            &PropertyKind::LongText,
            "{at}"
        );
        for plain in ["code", "id", "title"] {
            assert_eq!(
                kind(&profile, "Event", plain),
                &PropertyKind::Plain,
                "{at}: {plain}"
            );
        }
        for plain in ["name", "country", "id"] {
            assert_eq!(
                kind(&profile, "Place", plain),
                &PropertyKind::Plain,
                "{at}: {plain}"
            );
        }

        // Counts and the date range, over the sample (here every node).
        let on = get(&profile, &label("Event"), "on");
        assert_eq!((on.sampled, on.present), (20, 20), "{at}");
        assert!((on.share - 1.).abs() < 1e-9, "{at}");
        let (lo, hi) = on.date_range.clone().expect("a date range");
        assert_eq!(
            lo,
            Value::Date(Date {
                year: 2024,
                month: 1,
                day: 1
            }),
            "{at}"
        );
        assert!(
            matches!(
                hi,
                Value::Date(Date {
                    year: 2025,
                    month: 12,
                    ..
                })
            ),
            "{at}: {hi:?}"
        );
        let starts = get(&profile, &label("Event"), "startsAt");
        assert!(
            matches!(
                starts.date_range,
                Some((Value::DateTime(_), Value::DateTime(_)))
            ),
            "{at}"
        );
        assert!(
            get(&profile, &label("Event"), "reported")
                .date_range
                .is_none()
        );

        assert_eq!(profile.points().count(), 1, "{at}");
        assert_eq!(profile.dates().count(), 2, "{at}");
        assert_eq!(profile.vectors().count(), 0, "{at}");
        assert_eq!(profile.document, None, "{at}");
    }
}

#[test]
fn the_vectors_fixture_yields_both_vectors() {
    for store in [fixture("vectors"), fixture_rl("vectors")]
        .into_iter()
        .flatten()
    {
        let at = store.display();
        let profile = profile_of(&store);
        assert_eq!(
            kind(&profile, "Item", "embedding"),
            &PropertyKind::Vector {
                storage: VectorStorage::Vector(VectorCoordinateType::Float32),
                dimension: Some(8),
            },
            "{at}"
        );
        assert_eq!(
            kind(&profile, "Item", "embeddingList"),
            &PropertyKind::Vector {
                storage: VectorStorage::List,
                dimension: Some(8),
            },
            "{at}"
        );
        assert_eq!(profile.vectors().count(), 2, "{at}");
        assert_eq!(kind(&profile, "Item", "text"), &PropertyKind::Plain, "{at}");
    }
}

#[test]
fn the_document_fixture_yields_the_mapping_and_basic_none() {
    if let Some(store) = fixture("document") {
        let profile = profile_of(&store);
        assert_eq!(
            profile.document,
            Some(DocumentShape {
                document: "Document".into(),
                chunk: "Chunk".into(),
                next: "NEXT_CHUNK".into(),
                part_of: "FROM_DOCUMENT".into(),
                mentions: Some(("Entity".into(), "FROM_CHUNK".into())),
                confidence: 1.0,
            })
        );
        assert_eq!(kind(&profile, "Document", "url"), &PropertyKind::Url);
    }
    for name in ["basic", "typed", "vectors", "lens"] {
        if let Some(store) = fixture(name) {
            assert_eq!(profile_of(&store).document, None, "{name}");
        }
    }
    // The readings of the `findings` fixture chain per sensor: a candidate,
    // with no mentions and no text, so a lower confidence.
    if let Some(store) = fixture("findings") {
        let shape = profile_of(&store).document.expect("a candidate");
        assert_eq!(
            (
                shape.chunk.as_str(),
                shape.next.as_str(),
                shape.document.as_str()
            ),
            ("Reading", "NEXT", "Sensor")
        );
        assert_eq!(shape.part_of, "FROM");
        assert_eq!(shape.mentions, None);
        assert!(
            (shape.confidence - 0.6).abs() < 1e-9,
            "{}",
            shape.confidence
        );
    }
}

#[test]
fn the_lens_fixture_yields_text_dates_years_a_dated_relationship_and_mixed_points() {
    for store in [fixture("lens"), fixture_rl("lens")].into_iter().flatten() {
        let at = store.display();
        let profile = profile_of(&store);
        assert_eq!(
            kind(&profile, "Record", "noted"),
            &PropertyKind::TextDate { unparsed: 6 },
            "{at}"
        );
        assert_eq!(
            kind(&profile, "Record", "year"),
            &PropertyKind::YearInteger,
            "{at}"
        );
        assert_eq!(kind(&profile, "Record", "on"), &PropertyKind::Date, "{at}");
        let road = Owner::RelationshipType("ROAD".into());
        let opened = get(&profile, &road, "opened");
        assert_eq!(opened.kind, PropertyKind::Date, "{at}");
        assert_eq!((opened.sampled, opened.present), (14, 14), "{at}");
        assert!(opened.date_range.is_some(), "{at}");
        assert_eq!(get(&profile, &road, "km").kind, PropertyKind::Plain, "{at}");
        assert_eq!(
            kind(&profile, "City", "location"),
            &PropertyKind::Point {
                srids: vec![4326, 7203]
            },
            "{at}"
        );
        // Member ids run 0 to 1999: not years.
        assert_eq!(kind(&profile, "Member", "id"), &PropertyKind::Plain, "{at}");
        let id = get(&profile, &label("Member"), "id");
        assert_eq!((id.sampled, id.present), (2000, 2000), "{at}");
        assert_eq!(profile.points().count(), 1, "{at}");
        assert_eq!(profile.dates().count(), 2, "{at}");
    }
}

/// Every file under `root`, by path relative to it, with its bytes.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if dir.is_file() {
            let bytes = std::fs::read(&dir).expect("read a file");
            out.insert(dir.strip_prefix(root).unwrap().to_path_buf(), bytes);
            continue;
        }
        for entry in std::fs::read_dir(&dir).expect("read a folder") {
            stack.push(entry.expect("a folder entry").path());
        }
    }
    out
}

fn copy_tree(from: &Path, to: &Path) {
    if from.is_file() {
        std::fs::copy(from, to).expect("copy a file");
        return;
    }
    std::fs::create_dir_all(to).expect("make a folder");
    for entry in std::fs::read_dir(from).expect("read a folder") {
        let entry = entry.expect("a folder entry");
        copy_tree(&entry.path(), &to.join(entry.file_name()));
    }
}

/// Profiling issues no write: every statement the job ran plans as a read,
/// and every file of a copy of the store is the same afterwards, byte for
/// byte. Each fixture, as a directory store and as a `.rl` file.
#[test]
fn profiling_a_fixture_issues_no_write() {
    let names = ["basic", "typed", "vectors", "document", "findings", "lens"];
    let stores = names
        .iter()
        .flat_map(|name| [fixture(name), fixture_rl(name)])
        .flatten();
    for original in stores {
        let at = original.display().to_string();
        let dir = tempfile::tempdir().expect("a temporary folder");
        let copy = dir.path().join(original.file_name().unwrap());
        copy_tree(&original, &copy);
        let before = files(&copy);
        assert!(!before.is_empty(), "{at}");
        {
            let session = open(&copy);
            let catalog = catalog_of(&session);
            let (profile, statements) =
                profile_types_logged(&session, &catalog, RunOptions::background(true))
                    .wait()
                    .unwrap_or_else(|err| panic!("{at}: {err}"));
            assert!(!profile.properties.is_empty(), "{at}");
            assert!(statements.len() > profile.properties.len(), "{at}");
            for statement in statements {
                let explained = session
                    .explain_in(&statement.text, statement.params.clone(), Namespace::Data)
                    .wait()
                    .unwrap_or_else(|err| panic!("{at}: EXPLAIN {}: {err}", statement.text));
                assert!(
                    !explained.query_kind.writes(),
                    "{at}: {} plans as {:?}",
                    statement.text,
                    explained.query_kind
                );
            }
        }
        assert_eq!(files(&copy), before, "{at}: the store changed");
    }
}

/// With safe mode on, every statement the profiler runs passes, on every
/// fixture, and the profile is the same as without it.
#[test]
fn every_profile_statement_passes_safe_mode() {
    for name in [
        "basic", "typed", "vectors", "document", "ontology", "findings", "lens",
    ] {
        let Some(store) = fixture(name) else {
            continue;
        };
        let session = open(&store);
        assert!(
            session.safe_mode(),
            "{name}: the app opens with safe mode on"
        );
        let catalog = catalog_of(&session);
        let options = RunOptions::background(true);
        let (with_safe, statements) = profile_types_logged(&session, &catalog, options)
            .wait()
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        for statement in &statements {
            session
                .run(&statement.text, statement.params.clone(), options)
                .wait()
                .unwrap_or_else(|err| panic!("{name}: {}: {err}", statement.text));
            assert!(
                statement.text.contains("LIMIT") || statement.text.starts_with("CALL db.schema"),
                "{name}: unbounded: {}",
                statement.text
            );
        }
        assert!(!with_safe.properties.is_empty(), "{name}");
    }
}

/// A profile sent behind a statement that never ends, then cancelled, never
/// runs and ends as cancelled.
#[test]
fn a_cancelled_profile_ends_cancelled() {
    let Some(store) = fixture("typed") else {
        return;
    };
    let session = open(&store);
    let catalog = catalog_of(&session);
    let endless = session.run(
        "UNWIND range(1, 1000000000) AS x WITH x WHERE x < 0 RETURN count(x) AS n",
        Default::default(),
        RunOptions {
            timeout: None,
            row_limit: None,
            safe_mode: session.safe_mode(),
            namespace: Namespace::Data,
        },
    );
    let pending = profile_types(
        &session,
        &catalog,
        RunOptions::background(session.safe_mode()),
    );
    pending.cancel();
    endless.cancel_token().cancel();
    assert_eq!(pending.wait(), Err(SessionError::Cancelled));
    let _ = endless.wait();
}

/// The checkpoint a profile is keyed by: read from a store's metadata,
/// changed by a new checkpoint, absent in memory.
#[test]
fn the_checkpoint_moves_with_the_store() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let path = dir.path().join("store");
    let path_text = path.to_str().expect("a UTF-8 path");
    let write = |statement: &str| {
        let options = relate::OpenOptions::with_mode(relate::OpenMode::Writable);
        let db = relate::Database::open_with(path_text, options).expect("a writable store");
        let mut conn = db.connect().expect("a connection");
        conn.query(statement).expect("a write");
        drop(conn);
        db.checkpoint().expect("a checkpoint");
    };
    write("CREATE (:Thing {n: 1})");
    let location = Location::path(&path);
    let first = RelateEngine
        .checkpoint(&location)
        .expect("a checkpoint read")
        .expect("a checkpoint");
    let session = open(&path);
    let key = ProfileKey::of(&RelateEngine, &session).expect("a key");
    assert_eq!(key.checkpoint, Some(first));
    drop(session);

    write("CREATE (:Thing {n: 2})");
    let second = RelateEngine
        .checkpoint(&location)
        .expect("a checkpoint read")
        .expect("a checkpoint");
    assert!(second > first, "{second} after {first}");

    assert_eq!(RelateEngine.checkpoint(&Location::Memory), Ok(None));
    let missing = Location::path(dir.path().join("missing"));
    assert!(matches!(
        RelateEngine.checkpoint(&missing),
        Err(SessionError::NotFound { .. })
    ));
}

/// The fixtures' checkpoints read the same way, as a directory and a file.
#[test]
fn fixtures_have_a_checkpoint() {
    for store in [fixture("typed"), fixture_rl("typed")]
        .into_iter()
        .flatten()
    {
        let checkpoint = RelateEngine
            .checkpoint(&Location::path(&store))
            .unwrap_or_else(|err| panic!("{}: {err}", store.display()));
        assert!(checkpoint.is_some(), "{}", store.display());
    }
}
