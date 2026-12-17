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
        let sources = [
            (
                "docs.rl",
                "Docs",
                "D-17",
                concat!(
                    include_str!("../../../../fixtures/src/agent-context/docs.cypher"),
                    "\n",
                    include_str!("../../../../fixtures/src/agent-context/demo.cypher")
                ),
                include_str!("../../../../fixtures/src/agent-context/docs.yaml"),
            ),
            (
                "exporter.rl",
                "Coding",
                "T-42",
                include_str!("../../../../fixtures/src/agent-context/coding.cypher"),
                include_str!("../../../../fixtures/src/agent-context/coding.yaml"),
            ),
            (
                "run-81.rl",
                "Compatibility",
                "R-81",
                include_str!("../../../../fixtures/src/agent-context/compatibility.cypher"),
                include_str!("../../../../fixtures/src/agent-context/compatibility.yaml"),
            ),
        ];
        let mut targets = Vec::new();
        for (file, name, _, script, yaml) in sources {
            let path = folder.path().join(file);
            seed::build(&path, name, script, Some((name, yaml))).map_err(|e| e.to_string())?;
            // A single explicit candidate. Never register a recent or start a watcher.
            let mut row = Registry::default()
                .scan(&Sources {
                    recents: vec![path],
                    ..Default::default()
                })
                .rows
                .pop()
                .ok_or_else(|| format!("Could not read the {name} example."))?;
            row.context.correct(name);
            targets.push(Target::from(row));
        }

        let mut run = Run::start(targets, None, QUERY)?;
        while run.pending() > 0 {
            if !run.poll() {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let hit = |i: usize| {
            let (_, name, id, ..) = sources[i];
            run.databases()[i]
                .report
                .as_ref()
                .and_then(|r| {
                    r.hits
                        .iter()
                        .find(|h| h.trace.hit.reference.as_deref() == Some(id))
                })
                .cloned()
                .ok_or_else(|| format!("Could not find {id} in the {name} example."))
        };
        let hits = [hit(0)?, hit(1)?, hit(2)?];
        let decision = &hits[0];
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
        let draft = Draft {
            task: hits[1]
                .reference()
                .map_err(|_| "Could not identify the task.")?,
            citation,
            wording: "Keep the export API through 2.4. Revisit removal after 2.4.".into(),
        };
        Ok(Self {
            hits,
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
        let mapping = Mapping {
            link: PathStep {
                to: "Note".into(),
                rel_type: "ABOUT".into(),
                forward: false,
            },
            text: "text".into(),
            citation: "citation".into(),
            excerpt: "excerpt".into(),
        };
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
        for _ in 0..2 {
            let demo = DemoWorkspace::create().unwrap();
            let folder = demo._folder.path().canonicalize().unwrap();
            let [decision, task, test] = &demo.hits;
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
}
