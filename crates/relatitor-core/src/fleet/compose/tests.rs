use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{AcceptedMatch, MatchEnd, Plan, Source, compose};
use crate::engine::RelateEngine;
use crate::fleet::read::OPENED;
use crate::fleet::{Registry, Sources};
use crate::session::{CancelToken, Params, RunOptions, Session};

fn store(dir: &Path, name: &str, script: &str) -> PathBuf {
    let path = dir.join(name);
    let writer = Session::create_writer(&RelateEngine, &path, false).unwrap();
    writer
        .run(script, Params::new(), RunOptions::background())
        .wait()
        .unwrap();
    writer
        .submit(|engine, _| engine.checkpoint_now())
        .wait()
        .unwrap();
    path.canonicalize().unwrap()
}

fn opened(path: &Path) -> usize {
    OPENED.lock().unwrap().iter().filter(|p| *p == path).count()
}

#[test]
fn two_paths_to_one_file_do_not_make_two_votes() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a.rl", "CREATE (:Concept {name: 'export API'})");
    let b = a.with_file_name("b.rl");
    std::fs::hard_link(&a, &b).unwrap();
    let c = store(dir.path(), "c.rl", "CREATE (:Concept {name: 'other'})");
    let plan = Plan {
        sources: [&a, &b, &c]
            .into_iter()
            .map(|path| Source {
                row: Registry::default()
                    .scan(&Sources {
                        recents: vec![path.clone()],
                        ..Default::default()
                    })
                    .rows
                    .pop()
                    .unwrap(),
                labels: BTreeSet::new(),
            })
            .collect(),
        ..Default::default()
    };
    let cancel = CancelToken::new();
    let preview = super::preview(&plan, None, &cancel).unwrap();
    assert_eq!(
        preview[1].exclusion(),
        Some(&super::Exclusion::SameFile { first: "A".into() })
    );
    let candidates = super::candidates(&plan, None, &cancel).unwrap();
    assert_eq!(
        candidates
            .iter()
            .map(|s| s.letter.as_str())
            .collect::<Vec<_>>(),
        ["A", "C"]
    );
    let composed = compose(&plan, None, &cancel).unwrap();
    assert_eq!(composed.quorum[0].stores, 2);
    let rows = composed
        .open()
        .unwrap()
        .run(
            "MATCH (n) RETURN n.rt_status, n.rt_sources LIMIT 3",
            Params::new(),
            RunOptions::background(),
        )
        .wait()
        .unwrap()
        .rows;
    use crate::result::Value;
    let added = |letter: &str| {
        vec![
            Value::String("added".into()),
            Value::List(vec![Value::String(letter.into())]),
        ]
    };
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&added("A")));
    assert!(rows.contains(&added("C")));
    assert_eq!(opened(&b), 0);
}

#[test]
fn a_compose_with_accepted_matches_reads_each_store_once() {
    let dir = tempfile::tempdir().unwrap();
    let a = store(dir.path(), "a", "CREATE (:Concept {name: 'export API'})");
    let b = store(
        dir.path(),
        "b",
        "CREATE (:Concept {name: 'legacy download endpoint'})",
    );
    let rows = Registry::default()
        .scan(&Sources {
            recents: vec![a.clone(), b.clone()],
            ..Default::default()
        })
        .rows;
    let accepted = AcceptedMatch {
        label: "Concept".into(),
        left: MatchEnd::reviewed(&rows[0], "export API"),
        right: MatchEnd::reviewed(&rows[1], "legacy download endpoint"),
    };
    let plan = Plan {
        sources: rows
            .into_iter()
            .map(|row| Source {
                row,
                labels: BTreeSet::new(),
            })
            .collect(),
        matches: vec![accepted],
        quorum: None,
    };
    let before = [opened(&a), opened(&b)];
    let composed = compose(&plan, None, &CancelToken::new()).unwrap();
    assert_eq!(
        [opened(&a) - before[0], opened(&b) - before[1]],
        [1, 1],
        "one snapshot read per source"
    );
    assert!(composed.missing.is_empty());
}
