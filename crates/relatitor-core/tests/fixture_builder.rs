//! The fixture builder (issue #107): builds every fixture with the embedded
//! engine, with no `relate` CLI, so these tests run on every CI runner.
//!
//! Every build here goes into a temporary folder, never into `fixtures/out`.

mod support;

use std::path::Path;

use relate::{Database, OpenMode, OpenOptions, PreviewFeature, PreviewFeatures, Value};
use support::builder::{BuildError, FIXTURES, build_all, engine_counts, rebuild, run_script};
use support::{fixtures_dir, readme_counts};

fn readme() -> String {
    std::fs::read_to_string(fixtures_dir().join("README.md")).expect("read fixtures/README.md")
}

fn memory() -> Database {
    Database::open(":memory:").expect("open :memory:")
}

fn count(conn: &mut relate::Connection, statement: &str) -> i64 {
    let result = conn.query(statement).expect("count");
    match result.rows.as_slice() {
        [row] => match row.as_slice() {
            [Value::Int(n)] => *n,
            other => panic!("expected one integer, got {other:?}"),
        },
        other => panic!("expected one row, got {other:?}"),
    }
}

/// A copy of the top-level sources used by `build_all` that a test may change.
fn copy_sources(to: &Path) {
    std::fs::create_dir_all(to).expect("create the source copy");
    for entry in std::fs::read_dir(fixtures_dir().join("src")).expect("list fixtures/src") {
        let entry = entry.expect("read fixtures/src");
        if entry.path().is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name())).expect("copy a source");
        }
    }
}

#[test]
fn the_builder_builds_every_fixture_in_the_readme() {
    let names: Vec<String> = readme_counts(&readme())
        .into_iter()
        .map(|row| row.name)
        .collect();
    assert_eq!(names, FIXTURES);
}

/// The end-to-end check: every fixture, built from `fixtures/src` into a
/// temporary folder, has the counts the README lists, in both forms.
#[test]
fn builds_every_fixture_with_the_readme_counts() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let out = dir.path().join("out");
    let built = build_all(&fixtures_dir().join("src"), &out).expect("build the fixtures");
    assert_eq!(
        built.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
        FIXTURES
    );

    let expected = readme_counts(&readme());
    for fixture in &built {
        let row = expected
            .iter()
            .find(|row| row.name == fixture.name)
            .expect("the README lists the fixture");
        assert!(fixture.dir.is_dir(), "{}", fixture.dir.display());
        assert!(fixture.rl.is_file(), "{}", fixture.rl.display());
        for store in [&fixture.dir, &fixture.rl] {
            let counts = engine_counts(&fixture.name, store).expect("read the counts");
            assert_eq!(counts, *row, "{}", store.display());
        }
    }

    // The ontology document survives the copy into the bundle.
    let ontology = built
        .iter()
        .find(|b| b.name == "ontology")
        .expect("the ontology fixture");
    let options = OpenOptions {
        preview: PreviewFeatures::none().with_feature(PreviewFeature::Ontology),
        ..OpenOptions::with_mode(OpenMode::ReadOnly)
    };
    let db = Database::open_with(support::builder::uri(&ontology.rl).expect("UTF-8"), options)
        .expect("open the bundle with the ontology preview");
    let mut conn = db.connect().expect("connect");
    let stored = conn
        .query("CALL db.ontology.get()")
        .expect("read the ontology");
    assert!(
        matches!(stored.rows.as_slice(), [row] if matches!(row.as_slice(), [Value::String(s)] if s.contains("relatitor-basic"))),
        "unexpected ontology rows: {:?}",
        stored.rows
    );
}

#[test]
fn two_fresh_browser_catalogue_builds_have_the_same_graphs() {
    use relatitor_core::engine::RelateEngine;
    use relatitor_core::session::{Location, Params, RunOptions, Session};

    let build = || {
        let out = tempfile::tempdir().unwrap();
        support::builder::build_browser_catalogues(&fixtures_dir().join("src"), out.path())
            .unwrap();
        ["browser-a.rl", "browser-b.rl", "browser-c.rl"].map(|file| {
            let location = Location::path(out.path().join(file));
            let session = Session::open_snapshot(&RelateEngine, &location).unwrap();
            [
                "MATCH (n) RETURN n ORDER BY id(n) LIMIT 25",
                "MATCH ()-[r]->() RETURN r ORDER BY id(r) LIMIT 25",
            ]
            .map(|statement| {
                let result = session
                    .run(statement, Params::new(), RunOptions::default())
                    .wait()
                    .unwrap();
                assert!(!result.rows.is_empty(), "{file}: {statement}");
                result.rows
            })
        })
    };
    assert_eq!(build(), build());
}

/// A broken source stops the build, and the error names the file and the
/// statement.
#[test]
fn a_broken_source_fails_the_build() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let src = dir.path().join("src");
    copy_sources(&src);
    let typed = src.join("typed.cypher");
    let mut text = std::fs::read_to_string(&typed).expect("read typed.cypher");
    text.push_str("\nCREATE (:Broken {name: 'unclosed});\n");
    std::fs::write(&typed, text).expect("break typed.cypher");

    let BuildError(message) =
        build_all(&src, &dir.path().join("out")).expect_err("the build must fail");
    assert!(
        message.starts_with("fixtures/src/typed.cypher: statement "),
        "{message}"
    );
}

#[test]
fn an_empty_source_fails_the_build() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let src = dir.path().join("src");
    copy_sources(&src);
    std::fs::write(src.join("document.cypher"), "// nothing here\n").expect("empty the source");
    let BuildError(message) =
        build_all(&src, &dir.path().join("out")).expect_err("the build must fail");
    assert_eq!(message, "fixtures/src/document.cypher: no statements");
}

/// The builder never writes into a store it did not create.
#[test]
fn the_builder_refuses_an_existing_store() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let out = dir.path().join("out");
    std::fs::create_dir_all(out.join("basic")).expect("a store in the way");
    let BuildError(message) =
        build_all(&fixtures_dir().join("src"), &out).expect_err("the build must stop");
    assert!(message.contains("already exists"), "{message}");
}

/// Clearing the output folder is guarded: only a folder `fixtures/out` is
/// removed.
#[test]
fn rebuild_clears_only_a_fixtures_out_folder() {
    let dir = tempfile::tempdir().expect("temporary directory");
    for wrong in [
        dir.path().join("out"),
        dir.path().join("fixtures"),
        dir.path().join("other").join("out"),
    ] {
        std::fs::create_dir_all(&wrong).expect("create the folder");
        let marker = wrong.join("keep");
        std::fs::write(&marker, "keep").expect("write a marker");
        let BuildError(message) =
            rebuild(&fixtures_dir().join("src"), &wrong).expect_err("refused");
        assert!(message.starts_with("refusing to clear"), "{message}");
        assert!(marker.is_file(), "{} was touched", wrong.display());
    }

    // A real fixtures/out layout in the temporary folder is cleared and rebuilt.
    let out = dir.path().join("fixtures").join("out");
    std::fs::create_dir_all(&out).expect("create fixtures/out");
    std::fs::write(out.join("stale"), "old").expect("a stale file");
    let built = rebuild(&fixtures_dir().join("src"), &out).expect("rebuild");
    assert_eq!(built.len(), FIXTURES.len());
    assert!(!out.join("stale").exists());
}

/// The engine's script runner splits on `;` only between statements: not in
/// strings, identifiers or comments, and it keeps a last statement with no `;`.
#[test]
fn scripts_split_on_semicolons_between_statements_only() {
    let db = memory();
    let mut conn = db.connect().expect("connect");
    let script = "CREATE (:A {t: 'a;b', u: \"c;d\", `x;y`: 1}); // a note; with a semicolon\n\
                  /* a block; comment */ CREATE (:A {t: 'e'});\n\
                  CREATE (:A {t: 'f'})";
    assert_eq!(run_script(&mut conn, script), Ok(3));
    assert_eq!(count(&mut conn, "MATCH (a:A) RETURN count(a) AS n"), 3);
    assert_eq!(
        count(
            &mut conn,
            "MATCH (a:A) WHERE a.t = 'a;b' AND a.u = 'c;d' AND a.`x;y` = 1 RETURN count(a) AS n"
        ),
        1
    );
}

#[test]
fn an_empty_script_runs_nothing() {
    let db = memory();
    let mut conn = db.connect().expect("connect");
    assert_eq!(run_script(&mut conn, ""), Ok(0));
    assert_eq!(run_script(&mut conn, "  // only a comment\n"), Ok(0));
}

/// The first failing statement stops the script; those before it stay applied.
#[test]
fn a_failing_statement_is_named_and_stops_the_script() {
    let db = memory();
    let mut conn = db.connect().expect("connect");
    let BuildError(message) = run_script(
        &mut conn,
        "CREATE (:A); CREATE (:A {t: 'unclosed}); CREATE (:A);",
    )
    .expect_err("the script must fail");
    assert!(message.starts_with("statement 2 failed: "), "{message}");
    assert_eq!(count(&mut conn, "MATCH (a:A) RETURN count(a) AS n"), 1);
}
