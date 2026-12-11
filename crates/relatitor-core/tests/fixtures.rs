//! The fixture databases match `fixtures/README.md` (issue #4).
//!
//! `relate info` on every fixture, as a directory store and as a `.rl` file,
//! must report the counts the README lists. When the fixtures have not been
//! built, or the `relate` CLI is missing, the check is skipped with a message;
//! see `support` and `fixtures/README.md`.

mod support;

use support::{Counts, fixture, fixture_rl, fixtures_dir, info_counts, readme_counts, relate_cli};

const FIXTURES: [&str; 5] = ["basic", "typed", "vectors", "document", "ontology"];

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
    ] {
        assert!(src.join(file).is_file(), "fixtures/src/{file} is missing");
    }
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
