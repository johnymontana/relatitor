//! AF9. Trace references to a selected decision in the original stores.
//! Only its own verified snapshot can supply a replacement. A directed
//! citation in a second store needs an exact copy of the scoped decision.
//! This review never changes a source or infers retrieval by an agent.

mod scan;

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use super::{
    Row, context,
    read::{Event, Reads, wait},
    references::RecordRef,
};
use crate::{
    result::{Node, Value, table::cell_text},
    session::{CancelToken, RunOptions, SessionError},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Category {
    Active,
    Uncertain,
    Historical,
    Exception,
    OutsideScope,
    Unverified,
    Mention,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "Active task",
            Self::Uncertain => "Check scope or status",
            Self::Historical => "Historical task",
            Self::Exception => "Approved exception",
            Self::OutsideScope => "Outside release scope",
            Self::Unverified => "Unverified citation",
            Self::Mention => "Text match",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Task {
    pub title: String,
    pub detail: String,
    pub category: Category,
    pub paths: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Context {
    /// Position in the selected rows. Failures never shift later sources.
    pub index: usize,
    pub issue: Option<String>,
    pub tasks: Vec<Task>,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub reference: String,
    pub replacements: Vec<String>,
    pub contexts: Vec<Context>,
}

impl Report {
    pub fn incomplete(&self) -> bool {
        self.contexts.iter().any(|c| c.issue.is_some())
    }

    pub fn active(&self) -> usize {
        self.contexts
            .iter()
            .flat_map(|c| &c.tasks)
            .filter(|task| task.category == Category::Active)
            .count()
    }
}

const STOPPED: &str = "Reference search stopped.";
const CHANGED: &str =
    "The original decision could not be verified. Search again and select its source.";
const SELECT: &str = "Select a Decision with a stored text or integer ID.";

/// Blocking. Call on a worker with the frozen context search rows. Omit
/// withdrawn rows before launching readers. Keep their reason in the report.
pub fn find(
    decision: &RecordRef,
    rows: &[Row],
    withdrawn: &[usize],
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Report, String> {
    if cancel.is_cancelled() {
        return Err(STOPPED.into());
    }
    let Value::Node(node) = decision.value() else {
        return Err(SELECT.into());
    };
    if !node.labels.iter().any(|l| l == "Decision")
        || !decision.key().contains_key("id")
        || !matches!(node.properties.get("id"), Some(Value::Integer(_)))
            && text(node, "id").is_none()
    {
        return Err(SELECT.into());
    }
    let original = rows
        .iter()
        .position(|row| decision.origin().matches_row(row))
        .ok_or(CHANGED)?;
    if withdrawn.contains(&original) {
        return Err(CHANGED.into());
    }

    let mut failures = vec![None; rows.len()];
    let mut files = HashSet::from([rows[original].context.file_id().ok_or(CHANGED)?]);
    let mut selected = vec![];
    for (i, row) in rows.iter().enumerate() {
        if withdrawn.contains(&i) {
            failures[i] = Some("Source withdrawn before the search.".to_string());
        } else if i != original && row.context.file_id().is_some_and(|id| !files.insert(id)) {
            failures[i] = Some("Duplicate store. Read once.".into());
        } else {
            selected.push((i, row));
        }
    }
    let expected = rows.to_vec();
    let path = settings.map(Path::to_owned);
    let record = Arc::new(decision.clone());
    let reads = Reads::start_rows(
        selected,
        settings,
        move |i| context::verify(&expected[i], path.clone()),
        move |i, session, stop| {
            let source = i == original;
            if source {
                wait(record.resolve(session), stop)?.map_err(|_| context::changed())?;
            }
            let record = record.clone();
            wait(
                session.submit(move |engine, cancel| {
                    let Value::Node(node) = record.value() else {
                        return Err(context::changed());
                    };
                    let options = RunOptions::background();
                    let mut runner = crate::explore::Runner::new(engine, &options, cancel);
                    scan::read(&mut runner, node, source)
                }),
                stop,
            )
        },
    )
    .map_err(|_| "Could not start the reference search.")?;

    let mut scans = (0..rows.len()).map(|_| None).collect::<Vec<_>>();
    while let Some(event) = reads.wait(cancel).map_err(|_| STOPPED)? {
        if let Event::Done(i, result) = event {
            match result {
                Ok(scan) => scans[i] = Some(scan),
                Err(SessionError::Locked { .. }) => {
                    failures[i] = Some("Busy with a writer.".into())
                }
                Err(e) => failures[i] = Some(e.to_string()),
            }
        }
    }
    // The first source can change while a later one is still reading.
    for (i, scan) in scans.iter_mut().enumerate() {
        if cancel.is_cancelled() {
            return Err(STOPPED.into());
        }
        if scan.is_some() && context::verify(&rows[i], settings.map(Path::to_owned)).is_err() {
            *scan = None;
            failures[i] = Some("The store changed during review. Search again.".into());
        }
    }
    let policy = std::mem::take(&mut scans[original].as_mut().ok_or(CHANGED)?.policy);
    let mut contexts = Vec::new();
    for (index, result) in scans.into_iter().enumerate() {
        let Some(scan) = result else {
            let issue = failures[index]
                .take()
                .unwrap_or_else(|| "Read did not finish.".into());
            contexts.push(Context {
                index,
                issue: Some(issue),
                tasks: vec![],
            });
            continue;
        };
        let mut tasks: Vec<_> = scan
            .tasks
            .into_values()
            .map(|task| task.explain(&policy, node))
            .collect();
        tasks.sort_by_key(|task| task.category);
        contexts.push(Context {
            index,
            tasks,
            issue: (!scan.issues.is_empty()).then(|| scan.issues.join(" ")),
        });
    }
    if cancel.is_cancelled() {
        return Err(STOPPED.into());
    }
    Ok(Report {
        reference: format!(
            "{} · Decision #{} · {} · {} · Release {}",
            context::source_label(original, &rows[original].context_name()),
            node.id,
            show(node, "id"),
            show(node, "project"),
            show(node, "release")
        ),
        replacements: policy.replacements,
        contexts,
    })
}

#[derive(Default)]
struct Policy {
    replacements: Vec<String>,
    releases: HashSet<String>,
    ambiguous: bool,
}

#[derive(Default)]
struct Scan {
    policy: Policy,
    // Each occurrence describes the local task node in this snapshot.
    tasks: BTreeMap<i64, Candidate>,
    issues: Vec<String>,
}

struct Candidate {
    task: Node,
    paths: Vec<String>,
    unverified: Option<&'static str>,
}

impl Candidate {
    fn explain(self, policy: &Policy, decision: &Node) -> Task {
        let t = &self.task;
        let (category, reason) = if self.paths.is_empty() {
            (
                Category::Mention,
                "ID string in title or text · Citation unverified",
            )
        } else if let Some(reason) = self.unverified {
            (Category::Unverified, reason)
        } else {
            classify(t, decision, policy)
        };
        let mut title = format!("Task #{} · {}", t.id, show(t, "id"));
        if let Some(name) = text(t, "title") {
            title.push_str(" · ");
            title.push_str(&preview(name));
        }
        Task {
            title,
            category,
            detail: format!(
                "{} · Release {} · {} · {reason}",
                show(t, "project"),
                show(t, "release"),
                show(t, "status")
            ),
            paths: self.paths,
        }
    }
}

fn classify(t: &Node, decision: &Node, policy: &Policy) -> (Category, &'static str) {
    let status = text(t, "status").unwrap_or_default().to_ascii_lowercase();
    if matches!(
        status.as_str(),
        "closed" | "completed" | "done" | "archived" | "cancelled" | "canceled" | "historical"
    ) {
        return (Category::Historical, "Recorded history");
    }
    if text(t, "exception").is_some_and(|s| s.eq_ignore_ascii_case("approved")) {
        return (Category::Exception, "Exception approved on task");
    }
    if t.properties.contains_key("exception") {
        return (Category::Uncertain, "Check the exception");
    }
    if policy.ambiguous {
        return (Category::Uncertain, "Replacement unresolved");
    }
    if policy.releases.is_empty() {
        return (Category::Uncertain, "No recorded replacement");
    }
    if text(t, "project").is_none() || text(t, "project") != text(decision, "project") {
        return (Category::Uncertain, "Check project");
    }
    let Some(release) = text(t, "release") else {
        return (Category::Uncertain, "Check release");
    };
    if !policy.releases.contains(release) {
        return (Category::OutsideScope, "Different release");
    }
    if matches!(
        status.as_str(),
        "open" | "active" | "in progress" | "in_progress"
    ) {
        return (Category::Active, "Cites earlier decision");
    }
    (Category::Uncertain, "Check task status")
}

fn text<'a>(node: &'a Node, field: &str) -> Option<&'a str> {
    match node.properties.get(field)? {
        Value::String(s) if !s.trim().is_empty() => Some(s),
        _ => None,
    }
}

fn preview(s: &str) -> String {
    let mut chars = s.chars();
    let mut out = chars
        .by_ref()
        .take(100)
        .map(|c| if c.is_control() { '�' } else { c })
        .collect::<String>();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

fn show(node: &Node, field: &str) -> String {
    match node.properties.get(field) {
        Some(v @ (Value::Integer(_) | Value::String(_))) => preview(&cell_text(v)),
        _ => "Unknown".into(),
    }
}
