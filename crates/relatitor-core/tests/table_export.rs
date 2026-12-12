//! Issue #25: the Table view's CSV export writes what `relate query --csv`
//! writes.
//!
//! One statement returns a value of most types (a node, a relationship, a
//! path, a list, a map, points, dates and times, a duration, vectors, a UUID,
//! floats and text the CSV writer has to quote or guard). The embedded engine
//! runs it on a store this test makes in a temporary folder, and
//! `result::table::to_csv` writes the result; the `relate` CLI runs it on
//! another fresh store with `--csv`. The two must be the same, byte for byte.
//!
//! The CLI is not installed in CI, so there the comparison is skipped with a
//! message, unless `RELATITOR_REQUIRE_RELATE_CLI=1`. The part that needs no
//! CLI (the statement runs and every column has a cell) runs everywhere.

mod support;

use relate::Database;
use relatitor_core::engine::convert;
use relatitor_core::result::table::to_csv;

/// Values of most types, in one row. Byte arrays cannot be written from
/// Cypher, so they are left to the unit tests.
const STATEMENT: &str = "CREATE p = (a:Person {name: 'Ada', born: date('1815-12-10')})-[r:KNOWS {since: 1833}]->(b:City:Capital {name: 'Lisbon', q: 'a\"b'}) \
RETURN a, r, p, b, \
[1, 2.5, 'x', null, ['-x', -1]] AS list, \
{k: 'v', n: 1, s: 'a,b', nested: {b: [1.0]}} AS map, \
point({longitude: -9.1393, latitude: 38.7223}) AS wgs, \
point({x: 3, y: 4.5}) AS cartesian, \
point({longitude: 1.5, latitude: 2.5, height: 40}) AS wgs3d, \
point({x: 1, y: 2, z: 3}) AS cartesian3d, \
date('2026-12-11') AS day, \
localtime('09:30') AS lt, localtime('09:30:05.25') AS lt2, \
time('14:03:05+01:00') AS t, time('14:03Z') AS t2, \
localdatetime('2026-12-11T14:03') AS ldt, \
datetime('2026-12-11T14:03:00[Europe/Lisbon]') AS dt, \
datetime('2026-07-11T14:03:00.123+02:00') AS dt2, \
duration('P14M3DT4H5M6.5S') AS dur, duration('PT0S') AS dur0, \
vector([0.12, -0.5, 0.33], 3, FLOAT32) AS v32, vector([1.0, 2.0], 2, FLOAT64) AS v64, \
vector([1, 2], 2, INTEGER8) AS v8, \
uuid('123e4567-e89b-12d3-a456-426614174000') AS id, \
null AS nothing, true AS yes, 1.0 AS one, 0.1 + 0.2 AS sum, 1e-7 AS small, \
-0.0 AS negzero, 1.0 / 0.0 AS inf, -1.0 / 0.0 AS neginf, 0.0 / 0.0 AS nan, \
9007199254740993 AS big, -5 AS negative, \
'a\"b,c' AS quoted, 'line1\nline2' AS lines, 'tab\there' AS tab, \
'=SUM(1)' AS formula, '+x' AS plus, '@x' AS at, ' lead' AS lead, '' AS empty";

fn engine_csv() -> String {
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("engine");
    let db = Database::open(store.to_str().expect("UTF-8 path")).expect("create the store");
    let mut conn = db.connect().expect("connect");
    let result = conn
        .query(STATEMENT)
        .unwrap_or_else(|e| panic!("the statement fails: {e}"));
    let set = convert::result_set(&result, None);
    assert_eq!(set.rows.len(), 1);
    assert_eq!(set.rows[0].len(), set.columns.len());
    let order: Vec<usize> = (0..set.rows.len()).collect();
    to_csv(&set, &order)
}

#[test]
fn csv_export_matches_the_cli() {
    let ours = engine_csv();
    assert!(ours.ends_with('\n'));
    let Some(mut relate) = support::relate_cli() else {
        return;
    };
    let dir = tempfile::tempdir().expect("temporary directory");
    let store = dir.path().join("cli");
    let output = relate
        .arg("query")
        .arg("--csv")
        .arg("--database")
        .arg(&store)
        .arg(STATEMENT)
        .output()
        .expect("run relate query --csv");
    assert!(
        output.status.success(),
        "relate query --csv failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let theirs = String::from_utf8(output.stdout).expect("the CLI writes UTF-8");
    let (ours_lines, theirs_lines) = (split(&ours), split(&theirs));
    for (i, (a, b)) in ours_lines.iter().zip(&theirs_lines).enumerate() {
        assert_eq!(a, b, "field {i} differs");
    }
    assert_eq!(ours, theirs);
}

/// The fields of the header and the row, roughly, for a readable failure.
fn split(csv: &str) -> Vec<String> {
    csv.split(',').map(str::to_owned).collect()
}
