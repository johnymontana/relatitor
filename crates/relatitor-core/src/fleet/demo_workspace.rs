//! The 2.4 example (#682). No user paths, settings or model client enter this
//! workspace. Dropping it releases the snapshots before removing its directory.

use super::{
    Registry, Sources,
    clarification::{Draft, Mapping},
    context_search::{Hit, Run, Target},
};
use crate::{
    edit::Stage,
    engine::{RelateEngine, seed},
    explore::lines::PathStep,
    session::{Location, Session},
};
use std::path::Path;
use tempfile::TempDir;

pub const QUERY: &str = "export API";

pub struct DemoWorkspace {
    hits: [Hit; 3],
    draft: Draft,
    _folder: TempDir,
}

impl DemoWorkspace {
    /// Blocking. Build from text in a new private folder on each opt-in.
    pub fn create() -> Result<Self, String> {
        let folder = tempfile::Builder::new()
            .prefix("relatitor-demo-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        Self::from_sources(folder, &[DECISION, TASK, TEST_RESULT])
    }

    fn from_sources(folder: TempDir, sources: &[Source]) -> Result<Self, String> {
        let run = search_sources(folder.path(), sources)?;
        let decision = find_hit(&run, DECISION)?;
        let task = find_hit(&run, TASK)?;
        let test_result = find_hit(&run, TEST_RESULT)?;
        let draft = clarification_draft(&decision, &task)?;
        Ok(Self {
            hits: [decision, task, test_result],
            draft,
            _folder: folder,
        })
    }

    pub fn hits(&self) -> &[Hit] {
        &self.hits
    }

    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    /// Blocking. Acquire the example's edit lease only for staging. There
    /// is no commit in the walkthrough. The caller can review or discard.
    pub fn stage(&self) -> Result<Stage, String> {
        let path = self.draft.task.origin().path();
        let reader = Session::open_snapshot(&RelateEngine, &Location::path(path))
            .map_err(|e| e.to_string())?;
        let mapping = Mapping::new(
            PathStep {
                to: "Note".into(),
                rel_type: "ABOUT".into(),
                forward: false,
            },
            "text".into(),
            "citation".into(),
            "excerpt".into(),
        );
        let preview = self
            .draft
            .preview(&reader, mapping)
            .wait()
            .map_err(|e| e.to_string())?
            .map_err(|_| "The example task changed. Reset the example.")?;
        let writer = reader.enter_edit().map_err(|e| e.reason.to_string())?;
        preview
            .stage(&writer)
            .wait()
            .map_err(|e| e.to_string())?
            .map_err(|_| "The example changed. Reset the example.".into())
    }
}

#[derive(Clone, Copy)]
struct Source {
    file: &'static str,
    label: &'static str,
    reference: &'static str,
    script: &'static str,
    yaml: &'static str,
}

const DECISION: Source = Source {
    file: "docs.rl",
    label: "Docs",
    reference: "D-17",
    script: concat!(
        include_str!("../../../../fixtures/src/agent-context/docs.cypher"),
        "\n",
        include_str!("../../../../fixtures/src/agent-context/demo.cypher")
    ),
    yaml: include_str!("../../../../fixtures/src/agent-context/docs.yaml"),
};

const TASK: Source = Source {
    file: "exporter.rl",
    label: "Coding",
    reference: "T-42",
    script: include_str!("../../../../fixtures/src/agent-context/coding.cypher"),
    yaml: include_str!("../../../../fixtures/src/agent-context/coding.yaml"),
};

const TEST_RESULT: Source = Source {
    file: "run-81.rl",
    label: "Compatibility",
    reference: "R-81",
    script: include_str!("../../../../fixtures/src/agent-context/compatibility.cypher"),
    yaml: include_str!("../../../../fixtures/src/agent-context/compatibility.yaml"),
};

fn search_sources(folder: &Path, sources: &[Source]) -> Result<Run, String> {
    let mut targets = Vec::new();
    for source in sources {
        let path = folder.join(source.file);
        seed::build(
            &path,
            source.label,
            source.script,
            Some((source.label, source.yaml)),
        )
        .map_err(|e| e.to_string())?;
        // A single explicit candidate. Never register a recent or start a watcher.
        let mut row = Registry::default()
            .scan(&Sources {
                recents: vec![path],
                ..Default::default()
            })
            .rows
            .pop()
            .ok_or_else(|| format!("Could not read the {} example.", source.label))?;
        row.context.correct(source.label);
        targets.push(Target::from(row));
    }

    let mut run = Run::start(targets, None, QUERY)?;
    while run.pending() > 0 {
        if !run.poll() {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    Ok(run)
}

fn find_hit(run: &Run, source: Source) -> Result<Hit, String> {
    run.databases()
        .iter()
        .find(|db| db.row.context_name() == source.label)
        .and_then(|db| db.report.as_ref())
        .and_then(|report| {
            report
                .hits
                .iter()
                .find(|hit| hit.trace.hit.reference.as_deref() == Some(source.reference))
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "Could not find {} in the {} example.",
                source.reference, source.label
            )
        })
}

fn clarification_draft(decision: &Hit, task: &Hit) -> Result<Draft, String> {
    let citation = decision
        .trace
        .hit
        .text("text")
        .and_then(|text| {
            decision
                .reference()
                .ok()?
                .citation("Docs · Decision D-17", "text", 0..text.len())
        })
        .ok_or("Could not cite the decision.")?;
    Ok(Draft {
        task: task
            .reference()
            .map_err(|_| "Could not identify the task.")?,
        citation,
        wording: "Keep the export API through 2.4. Revisit removal after 2.4.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        result::Value,
        session::{Params, RunOptions},
    };

    #[test]
    fn demo_workspace_search_stage_discard_and_repeat_leave_other_stores_alone() {
        let personal = tempfile::tempdir().unwrap();
        let names = ["docs.rl", "exporter.rl", "run-81.rl"];
        for file in names {
            std::fs::write(personal.path().join(file), file).unwrap();
        }
        let mut folders = Vec::new();
        for sources in [[DECISION, TASK, TEST_RESULT], [TEST_RESULT, DECISION, TASK]] {
            let demo = DemoWorkspace::from_sources(tempfile::tempdir().unwrap(), &sources).unwrap();
            let folder = demo._folder.path().canonicalize().unwrap();
            assert!(!folders.contains(&folder));
            folders.push(folder.clone());
            let [decision, task, test] = &demo.hits;
            assert_eq!(demo.draft().task.origin().path(), task.origin.path());
            assert_eq!(decision.context, "Docs");
            assert_eq!(task.context, "Coding");
            assert_eq!(test.context, "Compatibility");
            for (hit, file) in demo.hits().iter().zip(names) {
                assert_eq!(hit.origin.path(), folder.join(file));
                assert!(hit.passage.to_lowercase().contains("export api"));
            }
            let mut stage = demo.stage().unwrap();
            assert_eq!(stage.len(), 2);
            assert!(stage.group(0).is_some());
            assert_eq!(stage.group(0), stage.group(1));
            assert!(stage.script().contains("D-17"));
            assert!(stage.script().contains("ABOUT"));
            stage.clear();
            assert!(stage.is_empty());
            let session =
                Session::open_snapshot(&RelateEngine, &Location::path(task.origin.path())).unwrap();
            let result = session
                .run(
                    "MATCH (n:Note) RETURN count(n)",
                    Params::new(),
                    RunOptions::background(),
                )
                .wait()
                .unwrap();
            assert_eq!(result.rows, [[Value::Integer(1)]]);
            drop(session);
            drop(demo);
            assert!(!folder.exists());
            for file in names {
                assert_eq!(
                    std::fs::read_to_string(personal.path().join(file)).unwrap(),
                    file
                );
            }
        }
    }

    #[test]
    fn missing_demo_source_names_its_expected_record_and_label() {
        let error = DemoWorkspace::from_sources(tempfile::tempdir().unwrap(), &[TASK, DECISION])
            .err()
            .expect("missing Compatibility source");
        assert_eq!(error, "Could not find R-81 in the Compatibility example.");
    }

    #[test]
    fn invalid_demo_script_and_ontology_name_their_source() {
        let cases = [
            (
                Source {
                    script: "INVALID STATEMENT",
                    ..DECISION
                },
                "Docs: statement 1 failed:",
            ),
            (Source { script: "", ..TASK }, "Coding: no statements"),
            (
                Source {
                    yaml: "[",
                    ..TEST_RESULT
                },
                "Compatibility: db.ontology.set failed:",
            ),
        ];
        for (source, expected) in cases {
            let error = DemoWorkspace::from_sources(tempfile::tempdir().unwrap(), &[source])
                .err()
                .expect("invalid source");
            assert!(error.starts_with(expected), "{error}");
        }
    }
}
