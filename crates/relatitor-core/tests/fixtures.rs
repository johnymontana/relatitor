//! The fixture databases match `fixtures/README.md` (issues #4 and #107).
//!
//! Every fixture, as a directory store and as a `.rl` file, must report the
//! counts the README lists: read by the engine from the store's checkpoint, and
//! by `relate info` when the CLI is installed. When the fixtures have not been
//! built the checks skip with a message, and fail under
//! `RELATITOR_REQUIRE_FIXTURES=1`, as in CI. The CLI check also skips when the
//! `relate` CLI is missing; see `support` and `fixtures/README.md`.

mod support;

use std::path::Path;

use relatitor_core::catalog::reads_as_date;
use relatitor_core::engine::RelateEngine;
use relatitor_core::result::{Point, ResultSet, Value};
use relatitor_core::session::{Location, Params, RunOptions, Session};
use support::builder::{FIXTURES, engine_counts};
use support::{Counts, fixture, fixture_rl, fixtures_dir, info_counts, readme_counts, relate_cli};

fn readme() -> String {
    std::fs::read_to_string(fixtures_dir().join("README.md")).expect("read fixtures/README.md")
}

#[test]
fn readme_lists_every_fixture() {
    let names: Vec<String> = readme_counts(&readme())
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, FIXTURES);
}

#[test]
fn every_fixture_has_a_source() {
    let src = fixtures_dir().join("src");
    for file in [
        "basic.cypher",
        "typed.cypher",
        "vectors.cypher",
        "document.cypher",
        "ontology.yaml",
        "findings.cypher",
        "lens.cypher",
    ] {
        assert!(src.join(file).is_file(), "fixtures/src/{file} is missing");
    }
}

/// The built fixtures in `fixtures/out`, read through the engine. Needs no CLI,
/// so it runs in CI, which builds the fixtures first.
#[test]
fn engine_info_matches_readme_counts() {
    let expected = readme_counts(&readme());
    for row in &expected {
        for store in [fixture(&row.name), fixture_rl(&row.name)]
            .into_iter()
            .flatten()
        {
            let counts = engine_counts(&row.name, &store)
                .unwrap_or_else(|e| panic!("reading {}: {e}", store.display()));
            assert_eq!(
                counts,
                *row,
                "the engine's counts for {} do not match fixtures/README.md",
                store.display()
            );
        }
    }
}

/// Give only the child a short PATH and a home with the stub CLI (#468).
#[test]
fn comparisons_use_the_installed_cli_off_path() {
    const EXPECTED: &str = "RELATITOR_EXPECTED_TEST_CLI";
    if let Some(program) = std::env::var_os(EXPECTED) {
        assert_eq!(relate_cli().expect("installed CLI").get_program(), program);
        return;
    }

    let home = tempfile::tempdir().unwrap();
    let dir = if cfg!(windows) {
        home.path().join("Programs").join("relate")
    } else {
        home.path().join(".local").join("bin")
    };
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join(relatitor_core::cli::executable_name());
    std::fs::copy(env!("CARGO_BIN_EXE_relatitor-relate-stub"), &program).unwrap();

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "comparisons_use_the_installed_cli_off_path"])
        .env("PATH", home.path())
        .env("HOME", home.path())
        .env("LOCALAPPDATA", home.path())
        .env(EXPECTED, program)
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{stdout}"
    );
}

#[test]
fn relate_info_matches_readme_counts() {
    let expected = readme_counts(&readme());
    for row in &expected {
        let stores = [fixture(&row.name), fixture_rl(&row.name)];
        for store in stores.into_iter().flatten() {
            let Some(mut relate) = relate_cli() else {
                return;
            };
            let output = relate
                .args(["info", "--json", "--database"])
                .arg(&store)
                .output()
                .expect("run relate info");
            assert!(
                output.status.success(),
                "relate info failed on {}: {}",
                store.display(),
                String::from_utf8_lossy(&output.stderr)
            );
            let json = String::from_utf8(output.stdout).expect("relate info output is UTF-8");
            assert_eq!(
                info_counts(&row.name, &json),
                *row,
                "relate info on {} does not match fixtures/README.md",
                store.display()
            );
        }
    }
}

/// Place-to-place paths of three roads.
const ROAD_PATHS: &str = "MATCH p = (:City)-[:ROAD*3]->(:City) RETURN count(p) AS n";
const CITY_LOCATIONS: &str =
    "MATCH (c:City) RETURN c.name AS name, c.location AS location LIMIT 100";
const RECORD_NOTED: &str = "MATCH (r:Record) RETURN r.noted AS noted, r.year AS year LIMIT 100";
/// The engine's own reading of a text date. A text that does not parse fails
/// the statement or gives null.
const PARSE_DATE: &str = "RETURN date($text) AS d";
const ROAD_OPENED: &str = "MATCH ()-[r:ROAD]->() RETURN r.opened AS opened LIMIT 100";
const HUB_NEIGHBOURS: &str = "MATCH (:Hub)--(m) RETURN count(DISTINCT m) AS n";
const MEMBERS: &str = "MATCH (m:Member) RETURN count(m) AS n";
/// The ring that joins every member: each one links to the next, round to 0,
/// so all of them form one connected graph.
const MEMBER_RING: &str = "MATCH (m:Member) WITH count(m) AS total \
     MATCH (a:Member)-[:LINKS]->(b:Member) WHERE b.id = (a.id + 1) % total \
     RETURN count(DISTINCT a) AS n";
const MEMBER_SELF_LOOPS: &str = "MATCH (m:Member)-[:LINKS]->(m) RETURN count(m) AS n";
const MEMBER_REPEATED_PAIRS: &str = "MATCH (a:Member)-[r:LINKS]->(b:Member) \
     WITH a, b, count(r) AS links WHERE links > 1 RETURN count(*) AS n";

fn run(session: &Session, statement: &str, params: Params) -> ResultSet {
    session
        .run(statement, params, RunOptions::default())
        .wait()
        .unwrap_or_else(|err| panic!("{statement}: {err}"))
}

fn single_integer(session: &Session, statement: &str) -> i64 {
    match run(session, statement, Params::new()).rows.as_slice() {
        [row] => match row.as_slice() {
            [Value::Integer(n)] => *n,
            other => panic!("{statement}: expected one integer, got {other:?}"),
        },
        other => panic!("{statement}: expected one row, got {other:?}"),
    }
}

/// Whether the engine's `date()` reads `text` as a date.
fn engine_parses_date(session: &Session, text: &str) -> bool {
    let params = Params::from([("text".to_owned(), Value::String(text.to_owned()))]);
    match session
        .run(PARSE_DATE, params, RunOptions::default())
        .wait()
    {
        Ok(result) => {
            matches!(result.rows.as_slice(), [row] if matches!(row.as_slice(), [Value::Date(_)]))
        }
        Err(_) => false,
    }
}

fn check_lens(store: &Path) {
    let at = store.display();
    let session = Session::open_snapshot(&RelateEngine, &Location::path(store))
        .unwrap_or_else(|err| panic!("open {at}: {err}"));

    // Place-to-place paths of three roads and more (#51).
    assert!(
        single_integer(&session, ROAD_PATHS) > 0,
        "{at}: no ROAD*3 path"
    );

    // Exactly one Cartesian point among the WGS-84 ones (#49).
    let cities = run(&session, CITY_LOCATIONS, Params::new());
    let srids: Vec<i32> = cities
        .rows
        .iter()
        .map(|row| match row.as_slice() {
            [_, Value::Point(point)] => point.srid,
            other => panic!("{at}: City.location is not a point: {other:?}"),
        })
        .collect();
    assert_eq!(srids.len(), 12, "{at}");
    let count = |srid: i32| srids.iter().filter(|&&s| s == srid).count();
    assert_eq!(count(Point::SRID_WGS84), 11, "{at}: {srids:?}");
    assert_eq!(count(Point::SRID_CARTESIAN), 1, "{at}: {srids:?}");

    // Text dates of which some do not parse, and integer years (#336). The
    // engine's date() and the core's own check agree on every value.
    let records = run(&session, RECORD_NOTED, Params::new());
    assert_eq!(records.rows.len(), 24, "{at}");
    let mut unparsed = Vec::new();
    for row in &records.rows {
        let [Value::String(noted), Value::Integer(year)] = row.as_slice() else {
            panic!("{at}: unexpected Record row {row:?}");
        };
        assert!((2020..=2023).contains(year), "{at}: year {year}");
        let parses = engine_parses_date(&session, noted);
        assert_eq!(
            parses,
            reads_as_date(noted),
            "{at}: the engine and reads_as_date differ on {noted:?}"
        );
        if !parses {
            unparsed.push(noted.clone());
        }
    }
    unparsed.sort();
    assert_eq!(
        unparsed,
        [
            "",
            "2023-02-29",
            "2024-13-01",
            "31/02/2024",
            "n.d.",
            "spring 2024"
        ],
        "{at}"
    );

    // A relationship with a date property (#336).
    let roads = run(&session, ROAD_OPENED, Params::new());
    assert_eq!(roads.rows.len(), 14, "{at}");
    for row in &roads.rows {
        assert!(
            matches!(row.as_slice(), [Value::Date(_)]),
            "{at}: ROAD.opened is not a DATE: {row:?}"
        );
    }

    // Enough connected nodes for a slow force layout, and one node with over
    // 100 neighbours (#293).
    assert_eq!(single_integer(&session, MEMBERS), 2000, "{at}");
    assert_eq!(single_integer(&session, MEMBER_RING), 2000, "{at}");
    assert_eq!(single_integer(&session, MEMBER_SELF_LOOPS), 0, "{at}");
    assert_eq!(single_integer(&session, MEMBER_REPEATED_PAIRS), 0, "{at}");
    assert_eq!(single_integer(&session, HUB_NEIGHBOURS), 125, "{at}");
}

/// The `lens` fixture holds what the M2 lenses need and the other fixtures
/// lack (issue #335), as `fixtures/README.md` describes.
#[test]
fn lens_has_what_the_lenses_need() {
    for store in [fixture("lens"), fixture_rl("lens")].into_iter().flatten() {
        check_lens(&store);
    }
}

#[test]
fn parses_the_readme_table() {
    let text = "Some text.\n\
                \n\
                | fixture | nodes | relationships | indexes | constraints |\n\
                |---|---|---|---|---|\n\
                | basic | 50 | 120 | 2 | 1 |\n\
                | vectors | 20 | 0 | 2 | 0 |\n\
                \n\
                | other | table |\n\
                |---|---|\n\
                | not | counted |\n";
    assert_eq!(
        readme_counts(text),
        [
            Counts {
                name: "basic".into(),
                nodes: 50,
                relationships: 120,
                indexes: 2,
                constraints: 1,
            },
            Counts {
                name: "vectors".into(),
                nodes: 20,
                relationships: 0,
                indexes: 2,
                constraints: 0,
            },
        ]
    );
}

#[test]
fn parses_relate_info_json() {
    let json = r#"{"layout":"bundle","node_count":50,"rel_count":120,"indexes":[{"name":"company_name","label":"Company","property":"name"},{"name":"person_id_unique","label":"Person","property":"id#RANGE#person_id_unique"}],"constraints":[{"name":"person_id_unique","kind":"unique","label":"Person","relationship":false,"properties":["id"],"property_type":null,"enforced_label":null}]}"#;
    assert_eq!(
        info_counts("basic", json),
        Counts {
            name: "basic".into(),
            nodes: 50,
            relationships: 120,
            indexes: 2,
            constraints: 1,
        }
    );
    let empty = r#"{"node_count":17,"rel_count":33,"indexes":[],"constraints":[]}"#;
    let counts = info_counts("document", empty);
    assert_eq!((counts.indexes, counts.constraints), (0, 0));
}
