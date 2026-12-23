//! Run retrieval events for one verified Fleet record (AF7, #705).
//! Never infer retrieval from a citation, nearby text, or an agent's status.
//! A mapping is explicit and local to one context search.
use std::{collections::HashSet, path::Path};

use super::{
    Row, context,
    read::{Event, Reads},
    references::{Issue, RecordRef},
};
use crate::{
    cypher::quote_name,
    engine::EngineSession,
    result::{Node, Relationship, Value, table::cell_text},
    session::{CancelToken, Params, Pending, RunOptions, Session, SessionError, SessionKind},
};

pub const MAX_LINKS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub event: String,
    pub run: String,
    pub timestamp: String,
    pub link: String,
}

impl Default for Mapping {
    fn default() -> Self {
        Self {
            event: "Retrieval".into(),
            run: "run_id".into(),
            timestamp: "timestamp".into(),
            link: "RETRIEVED".into(),
        }
    }
}

impl Mapping {
    pub fn validate(&self) -> Result<(), &'static str> {
        for name in [&self.event, &self.run, &self.timestamp, &self.link] {
            if name.is_empty()
                || name.len() > 256
                || name.chars().any(char::is_control)
                || name.trim() != name
            {
                return Err("Map an event label, run ID, timestamp and directed retrieval link.");
            }
        }
        if self.run == self.timestamp {
            return Err("Use different properties for the run and timestamp.");
        }
        if matches!(
            self.link.to_ascii_uppercase().as_str(),
            "CITES"
                | "CITED"
                | "CITED_BY"
                | "MENTIONS"
                | "REFERENCES"
                | "ABOUT"
                | "DERIVED_FROM"
                | "SUPPORTS"
        ) {
            return Err("Choose a retrieval link. Citations and mentions do not record retrieval.");
        }
        Ok(())
    }

    fn pattern(&self, target: &RecordRef) -> String {
        format!(
            "MATCH (e:{})-[r:{}]->(d:{})",
            quote_name(&self.event),
            quote_name(&self.link),
            quote_name(target.owner().name())
        )
    }

    fn details(&self, event: &Node) -> Option<(String, &'static str, String)> {
        let run = event.properties.get(&self.run)?;
        let time = event.properties.get(&self.timestamp)?;
        let valid = |v: &Value| matches!(v, Value::String(s) if !s.trim().is_empty() && !s.chars().any(char::is_control));
        if !(valid(run) || matches!(run, Value::Integer(_) | Value::Uuid(_)))
            || !(valid(time)
                || matches!(
                    time,
                    Value::Integer(_)
                        | Value::DateTime(_)
                        | Value::LocalDateTime(_)
                        | Value::Date(_)
                ))
        {
            return None;
        }
        Some((cell_text(run), run.type_name(), cell_text(time)))
    }
}

/// A local event and the precise edge to the checked target. Opening this
/// node in Explore repeats the check in the snapshot that will display it.
#[derive(Clone, Debug)]
pub struct Recording {
    node: Node,
    edge: Relationship,
    pub run: String,
    run_type: &'static str,
    pub timestamp: String,
}

impl Recording {
    /// Preserve the type for display even when the search text is identical.
    pub fn run_label(&self) -> String {
        format!("{} ({})", self.run, self.run_type)
    }

    pub fn event_id(&self) -> i64 {
        self.node.id
    }

    pub fn path(&self, mapping: &Mapping, target: &str) -> String {
        let key = self
            .node
            .properties
            .get("id")
            .map(|v| format!(" · {}", cell_text(v)))
            .unwrap_or_default();
        format!(
            "{} #{}{key} —{} #{}→ {target}",
            mapping.event, self.node.id, self.edge.rel_type, self.edge.id
        )
    }

    pub fn resolve(
        &self,
        session: &Session,
        target: &RecordRef,
        mapping: &Mapping,
    ) -> Pending<Result<(), Issue>> {
        let snapshot = session.kind() == SessionKind::Snapshot;
        let query = format!(
            "{} WHERE id(d) = $target AND id(e) = $event AND id(r) = $edge RETURN e, r LIMIT 2",
            mapping.pattern(target)
        );
        let expected = self.clone();
        target.checked(session, move |record, engine, cancel| {
            let Value::Node(node) = record.value() else {
                return Ok(Err(Issue::Unverifiable));
            };
            if !snapshot {
                return Ok(Err(Issue::Unverifiable));
            }
            let params = Params::from([
                ("target".into(), Value::Integer(node.id)),
                ("event".into(), Value::Integer(expected.node.id)),
                ("edge".into(), Value::Integer(expected.edge.id)),
            ]);
            let result = engine.run(&query, &params, &RunOptions::background(), cancel)?;
            let same = !result.truncated
                && matches!(result.rows.as_slice(), [row]
                if matches!(row.as_slice(), [Value::Node(event), Value::Relationship(link)]
                    if *event == expected.node && *link == expected.edge));
            Ok(same.then_some(()).ok_or(Issue::Changed))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// No instance of the configured event pattern was observed.
    Unobserved,
    /// A valid event pattern exists. Zero matches is meaningful only here.
    Complete,
    /// Some links lacked usable fields or the bounded read stopped early.
    Partial,
}

#[derive(Debug)]
pub struct Report {
    pub mapping: Mapping,
    pub coverage: Coverage,
    pub events: Vec<Recording>,
    pub query: String,
    pub probe: Option<String>,
    pub target: i64,
    pub invalid: usize,
    pub capped: bool,
}

/// Blocking. Identity, writer, stamp and record checks use the same frozen
/// observation as the search. No mapping is ever applied to a second store.
pub fn read(
    row: &Row,
    record: RecordRef,
    mapping: Mapping,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Report, &'static str> {
    const UNAVAILABLE: &str =
        "Source unavailable or changed. Search again before checking retrievals.";
    const STOPPED: &str = "Retrieval check stopped.";
    mapping.validate()?;
    if cancel.is_cancelled() {
        return Err(STOPPED);
    }
    if !record.origin().matches_row(row)
        || record.key().is_empty()
        || record.snapshot_node().is_none()
    {
        return Err("Cannot verify this source. Choose a record with a unique stored ID.");
    }
    let expected = row.clone();
    let path = settings.map(Path::to_owned);
    let reads = Reads::start_verified(
        std::slice::from_ref(row),
        settings,
        move |_| context::verify(&expected, path.clone()),
        move |_, session| {
            let mapping = mapping.clone();
            record.checked(session, move |record, engine, stop| {
                let Value::Node(node) = record.value() else {
                    return Ok(Err(Issue::Unverifiable));
                };
                let pattern = mapping.pattern(&record);
                inspect(engine, stop, mapping, pattern, node.id).map(Ok)
            })
        },
    )
    .map_err(|_| "Could not start the retrieval check.")?;
    while let Some(event) = reads.wait(cancel).map_err(|_| STOPPED)? {
        if let Event::Done(_, result) = event {
            return result.map_err(|_| UNAVAILABLE)?.map_err(|_| UNAVAILABLE);
        }
    }
    Err(UNAVAILABLE)
}

fn inspect(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
    mapping: Mapping,
    pattern: String,
    target: i64,
) -> Result<Report, SessionError> {
    let query = format!(
        "{pattern} WHERE id(d) = $target RETURN e, r ORDER BY id(e), id(r) LIMIT {}",
        MAX_LINKS + 1
    );
    let params = Params::from([("target".into(), Value::Integer(target))]);
    let options = RunOptions::background();
    let result = engine.run(&query, &params, &options, cancel)?;
    let capped = result.truncated || result.rows.len() > MAX_LINKS;
    let mut seen = HashSet::new();
    let mut events = Vec::new();
    let mut invalid = 0;
    for row in result.rows.into_iter().take(MAX_LINKS) {
        let mut values = row.into_iter();
        let (Some(Value::Node(event)), Some(Value::Relationship(edge))) =
            (values.next(), values.next())
        else {
            invalid += 1;
            continue;
        };
        if edge.start != event.id || edge.end != target || event.id == target {
            invalid += 1;
            continue;
        }
        if !seen.insert(event.id) {
            continue;
        }
        if let Some((run, run_type, timestamp)) = mapping.details(&event) {
            events.push(Recording {
                node: event,
                edge,
                run,
                run_type,
                timestamp,
            });
        } else {
            invalid += 1;
        }
    }
    let mut probe = None;
    let coverage = if capped || invalid != 0 {
        Coverage::Partial
    } else if !events.is_empty() {
        Coverage::Complete
    } else {
        // A typo, an empty store or a missing instrumentation link is not a
        // negative observation about the selected decision. Look for one
        // usable event of this shape anywhere else in the same snapshot.
        let check = format!(
            "{pattern} WHERE e.{} IS NOT NULL AND e.{} IS NOT NULL AND id(e) <> id(d) RETURN e LIMIT 1",
            quote_name(&mapping.run),
            quote_name(&mapping.timestamp)
        );
        let result = engine.run(&check, &Params::new(), &options, cancel)?;
        probe = Some(check);
        match result.rows.first().and_then(|row| row.first()) {
            Some(Value::Node(event)) if !result.truncated && mapping.details(event).is_some() => {
                Coverage::Complete
            }
            None if !result.truncated => Coverage::Unobserved,
            _ => Coverage::Partial,
        }
    };
    Ok(Report {
        mapping,
        coverage,
        events,
        query,
        probe,
        target,
        invalid,
        capped,
    })
}
