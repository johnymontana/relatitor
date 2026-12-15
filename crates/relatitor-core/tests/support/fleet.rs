//! Read synthetic Fleet stores and bind selected records to their snapshot.
#![allow(dead_code)]

use std::path::Path;

use relatitor_core::{
    catalog::Owner,
    engine::RelateEngine,
    fleet::references::{Origin, RecordRef},
    result::Value,
    session::{Location, Params, RunOptions, Session},
};

pub const TASK: &str = "MATCH (t:Task) RETURN t LIMIT 1";
pub const DECISION: &str = "MATCH (d:Decision) RETURN d LIMIT 1";

pub fn open(path: &Path) -> Session {
    Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap()
}

pub fn one(session: &Session, statement: &str) -> Value {
    let result = session
        .run(statement, Params::new(), RunOptions::background())
        .wait()
        .unwrap();
    result.rows[0][0].clone()
}

pub fn node(session: &Session, statement: &str, label: &str) -> RecordRef {
    Origin::capture(session, None)
        .unwrap()
        .record(
            Owner::Label(label.into()),
            one(session, statement),
            &["id".into()],
        )
        .unwrap()
}
