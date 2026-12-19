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
    let end = |path: &Path, text: &str| MatchEnd {
        path: path.to_owned(),
        text: text.into(),
    };
    let plan = Plan {
        sources: rows
            .into_iter()
            .map(|row| Source {
                row,
                labels: BTreeSet::new(),
            })
            .collect(),
        matches: vec![AcceptedMatch {
            label: "Concept".into(),
            left: end(&a, "export API"),
            right: end(&b, "legacy download endpoint"),
        }],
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
