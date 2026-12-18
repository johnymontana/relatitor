//! Ask writes join the same typed review, validation and transaction
//! as manual edits. Resolve targets only after acquiring the writer.
use super::Stage;
use crate::{
    ask::Draft,
    session::{Namespace, Pending, RunOptions, Session, SessionError},
};

impl Stage {
    /// Prepare a fresh stage under the lease. This never submits a write.
    pub fn from_ask(session: &Session, draft: Draft, options: RunOptions) -> Pending<Self> {
        let editor = session.is_editor();
        session.submit(move |engine, cancel| {
            if !editor || options.namespace != Namespace::Data {
                return Err(SessionError::Unsupported {
                    message: "Review requires an editor on the data graph.".into(),
                });
            }
            crate::engine::generated::prepare(engine, &draft, options, cancel)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        ask::Draft,
        edit::{Change, ElementId, Stage, Target},
        engine::RelateEngine,
        result::Value,
        session::{Location, Params, RunOptions, Session},
    };

    fn draft(statement: &str) -> Draft {
        Draft {
            statement: statement.into(),
            params: Params::from([("v".into(), Value::String("Ada".into()))]),
        }
    }

    #[test]
    fn prepare_projects_data_and_never_runs_model_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("generated.rl");
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query("CREATE (a:Person {name:'Ada'})-[:KNOWS]->(:Person {name:'Grace'})")
            .unwrap();
        drop(db);
        let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        let opts = RunOptions::default();
        let create = "CREATE (:Person {name:$v})";
        assert!(
            Stage::from_ask(&session, draft(create), opts)
                .wait()
                .is_err()
        );
        let session = session.enter_edit().unwrap();
        for (statement, count) in [
            (create, 1),
            ("MATCH (n:Person) SET n.name = $v RETURN n LIMIT 5", 2),
            ("MATCH (n:Person {name:$v}) SET n:Active", 1),
            ("MATCH (n:Person {name:$v}) REMOVE n.name", 1),
            ("MATCH (n:Person {name:$v}) REMOVE n:Person", 1),
            ("MATCH (n:Person {name:$v}) DETACH DELETE n", 1),
            ("MATCH (n:Person {name:$v})-[r:KNOWS]->() DELETE r", 1),
            (
                "MATCH (a:Person {name:$v})-[r:KNOWS]->(b) CREATE (a)-[:KNOWS]->(b)",
                1,
            ),
        ] {
            let stage = Stage::from_ask(&session, draft(statement), opts)
                .wait()
                .unwrap_or_else(|e| panic!("{statement} · {e}"));
            assert_eq!(stage.len(), count);
            assert_eq!(stage.checkpoint_by_default(), statement.contains("DELETE"));
            if statement.contains("SET n.name") {
                assert!(
                    matches!(stage.at(0),Some(Change::SetProperty{target:Target::Node(ElementId::Stored(_)),value:Value::String(v),..}) if v=="Ada")
                );
            }
        }
        for invalid in [
            "MATCH (n) SET n.name = $v DELETE n",
            "MATCH (n) SET n.name = n.other",
            "CREATE (:Person {name:$v}); CREATE ()",
            "USE system MATCH (n) DELETE n",
            "CALL db.ontology.set($v)",
            "CREATE INDEX idx FOR (n:Person) ON (n.name)",
        ] {
            assert!(
                Stage::from_ask(&session, draft(invalid), opts)
                    .wait()
                    .is_err(),
                "{invalid}"
            );
        }
        let count = || {
            session
                .run("MATCH (p:Person) RETURN count(p)", Params::new(), opts)
                .wait()
                .unwrap()
                .rows
        };
        assert_eq!(count(), [[Value::Integer(2)]]);
        let stage = Stage::from_ask(&session, draft(create), opts)
            .wait()
            .unwrap();
        stage
            .commit(&session, false, opts, None, None)
            .wait()
            .unwrap();
        assert_eq!(count(), [[Value::Integer(3)]]);
    }
}
