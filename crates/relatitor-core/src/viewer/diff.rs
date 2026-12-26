//! A capture describes returned rows. Readers and future live capture owners
//! supply the same side, statement, parameters and column scope. This code
//! cannot access current database state.
use super::matching::{self, Input, Report, Side, Status};
use super::overlay::{self, Item, Projection};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Deserialize)]
pub struct Capture {
    pub side: Side,
    pub statement: String,
    pub parameters: String,
    pub columns: Vec<String>,
    pub stale: bool,
}

#[derive(Deserialize)]
pub struct Pair {
    pub baseline: Capture,
    pub candidate: Capture,
}

pub fn compare(pair: Pair) -> Result<(Report, Vec<String>), String> {
    let mut warnings = Vec::new();
    let Pair {
        mut baseline,
        mut candidate,
    } = pair;
    // Conservative on differences in statement or parameters. Equivalent
    // reads with different spelling may need to be run again.
    let compatible = baseline.statement == candidate.statement
        && baseline.parameters == candidate.parameters
        && baseline.columns == candidate.columns;
    if !compatible {
        warnings.push(
            "Different statements, parameters or columns. Run the same read to confirm changes."
                .into(),
        );
    }
    for (name, c) in [("Baseline", &mut baseline), ("Candidate", &mut candidate)] {
        if c.stale {
            warnings.push(format!("{name} source closed or replaced. Stale capture."));
        }
        if c.side.error.is_some() {
            warnings.push(format!("{name} unavailable."));
        } else if !c.side.complete {
            warnings.push(format!("{name} truncated or incomplete."));
        }
        c.side.complete &= compatible && !c.stale;
    }
    let mut report = matching::compare(&Input {
        baseline: baseline.side,
        candidate: candidate.side,
    })?;
    // Unresolved inputs may account for an otherwise one-sided entity
    // or an incident relationship. Keep direct two-sided evidence.
    let unresolved = report
        .nodes
        .iter()
        .any(|g| matches!(g.status, Status::Unknown | Status::Ambiguous) && g.key.is_none());
    if unresolved {
        warnings.push("Some labels or keys could not be mapped. Check both mappings before inferring additions or removals.".into());
        for group in report.nodes.iter_mut().chain(&mut report.relationships) {
            if matches!(group.status, Status::Added | Status::Removed) {
                group.status = Status::Unknown;
                group
                    .reason
                    .push_str(" Unresolved keys may hide a counterpart.");
            }
        }
    }
    if !compatible {
        for group in report.nodes.iter_mut().chain(&mut report.relationships) {
            if group.status != Status::Ambiguous {
                group.status = Status::Unknown;
                group.reason.push_str(" Incompatible result scopes.");
            }
        }
    }
    if report.nodes.is_empty() && report.relationships.is_empty() {
        warnings.push(
            "No graph elements captured. Return nodes and relationships with their endpoints."
                .into(),
        );
    }
    Ok((report, warnings))
}

/// Keep endpoint context for matching edges. The table and graph consume
/// the same retained items, including those explicitly labelled as context.
pub fn project(
    report: &Report,
    visible: [bool; 2],
    filter: Option<Status>,
) -> Result<Projection, String> {
    let mut projection = overlay::project(report, visible)?;
    let status = |item: &Item| {
        if item.kind == "node" {
            report.nodes[item.group].status
        } else {
            report.relationships[item.group].status
        }
    };
    let matches = |item: &Item| filter.is_none_or(|f| status(item) == f);
    let endpoints: BTreeSet<_> = projection
        .items
        .iter()
        .filter(|item| matches(item))
        .filter_map(|item| item.endpoints.clone())
        .flatten()
        .collect();
    let mut removed_nodes = Vec::new();
    let mut removed_edges = Vec::new();
    projection.items.retain_mut(|item| {
        let marker = if matches(item) {
            format!("{:?}", status(item))
        } else if endpoints.contains(&item.id) {
            "Context".to_string()
        } else {
            if item.kind == "node" {
                removed_nodes.push(item.id.clone());
            } else {
                removed_edges.push(item.id.clone());
            }
            return false;
        };
        item.caption = format!("{marker} · {}", item.caption);
        true
    });
    let model = &mut projection.model;
    model.remove(&removed_nodes, &removed_edges);
    let mut nodes = model.nodes().to_vec();
    let mut edges = model.relationships().to_vec();
    for (caption, item) in nodes
        .iter_mut()
        .map(|n| &mut n.caption)
        .chain(edges.iter_mut().map(|r| &mut r.caption))
        .zip(&projection.items)
    {
        caption.clone_from(&item.caption);
    }
    model
        .update(nodes, edges)
        .map_err(|_| "Unable to filter graph.")?;
    Ok(projection)
}
