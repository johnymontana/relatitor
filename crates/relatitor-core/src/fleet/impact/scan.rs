//! One snapshot, read under the Fleet reader pool. The only cross-store
//! comparison is the selected Decision's exact stored identity and wording.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Candidate, Policy, Scan, show, text};
use crate::{
    explore::Runner,
    fleet::context,
    result::{Node, Value, table::cell_text},
    session::{Params, SessionError},
};

const DECISION: &str = "MATCH (d:Decision) WHERE d.id = $id RETURN d LIMIT 2";
const DIRECT: &str = "MATCH (t:Task)-[r:CITES]->(d:Decision) WHERE d.id = $id \
    RETURN t, id(r), id(d) ORDER BY id(t), id(r) LIMIT $limit";
const VIA_MESSAGE: &str = "MATCH (t:Task)-[e:EXTRACTED_FROM]->(m:Message)-[r:CITES]->(d:Decision) \
    WHERE d.id = $id RETURN t, id(e), id(m), id(r), id(d) ORDER BY id(t), id(e), id(r) LIMIT $limit";
const MENTION: &str = "MATCH (t:Task) WHERE t.title CONTAINS $id OR t.text CONTAINS $id \
    RETURN t ORDER BY id(t) LIMIT $limit";
const LINKS: &str = "MATCH (n:Decision)-[r:SUPERSEDES]->(d:Decision) \
    RETURN id(n), id(r), id(d) LIMIT $limit";
const BY_NODE: &str = "MATCH (d:Decision) WHERE id(d) IN $ids RETURN d LIMIT $limit";
const BY_KEY: &str = "MATCH (d:Decision) WHERE d.id IN $ids RETURN id(d) LIMIT $limit";

const PATHS: usize = 256;
const LINKS_CAP: usize = 4096;
const REPLACEMENTS: usize = 64;

pub(super) fn read(
    runner: &mut Runner<'_>,
    decision: &Node,
    original: bool,
) -> Result<Scan, SessionError> {
    let mut scan = Scan::default();
    let key = &decision.properties["id"];
    let found = runner.run(DECISION, Params::from([("id".into(), key.clone())]))?;
    let local = match found.rows.as_slice() {
        [row] if !found.truncated => match row.as_slice() {
            [Value::Node(d)] => Some(d),
            _ => return Err(context::changed()),
        },
        _ => None,
    };
    let mut unverified = None;
    if original {
        if local != Some(decision) {
            return Err(context::changed());
        }
        scan.policy = replacements(runner, decision, &mut scan.issues)?;
    } else if found.truncated || found.rows.len() > 1 {
        unverified = Some("Several decisions share this ID");
        scan.issues.push("Ambiguous decision ID.".into());
    } else if let Some(copy) = local
        && (copy.properties.get("id") != Some(key)
            || ["project", "release", "text"]
                .into_iter()
                .any(|k| text(decision, k).is_none() || text(decision, k) != text(copy, k)))
    {
        unverified = Some("Check decision project, release and wording");
    }
    if !found.rows.is_empty() {
        for statement in [DIRECT, VIA_MESSAGE] {
            for row in paths(runner, statement, key.clone(), &mut scan.issues)? {
                let mut values = row.into_iter();
                let Some(Value::Node(task)) = values.next() else {
                    return Err(context::changed());
                };
                let path = citation(values.as_slice(), task.id)?;
                let candidate = scan.tasks.entry(task.id).or_insert_with(|| Candidate {
                    task,
                    paths: vec![],
                    unverified,
                });
                candidate.paths.push(path);
            }
        }
    }
    for row in paths(
        runner,
        MENTION,
        Value::String(cell_text(key)),
        &mut scan.issues,
    )? {
        let Some(Value::Node(task)) = row.into_iter().next() else {
            return Err(context::changed());
        };
        // A title match adds no second vote to a task with a citation.
        scan.tasks.entry(task.id).or_insert_with(|| Candidate {
            task,
            paths: vec![],
            unverified: None,
        });
    }
    Ok(scan)
}

fn citation(link: &[Value], task: i64) -> Result<String, SessionError> {
    use Value::Integer as I;
    match link {
        [I(r), I(d)] if task != *d => Ok(format!("Task #{task} ─CITES #{r}→ Decision #{d}")),
        [I(e), I(m), I(r), I(d)] if task != *m && m != d && task != *d => Ok(format!(
            "Task #{task} ─EXTRACTED_FROM #{e}→ Message #{m} ─CITES #{r}→ Decision #{d}"
        )),
        _ => Err(SessionError::Unsupported {
            message: "Unusable or cyclic citation path.".into(),
        }),
    }
}

fn paths(
    runner: &mut Runner<'_>,
    statement: &str,
    key: Value,
    issues: &mut Vec<String>,
) -> Result<Vec<Vec<Value>>, SessionError> {
    let mut result = runner.run(
        statement,
        Params::from([
            ("id".into(), key),
            ("limit".into(), Value::Integer(PATHS as i64 + 1)),
        ]),
    )?;
    if result.truncated || result.rows.len() > PATHS {
        let reason = format!("Showing at most {PATHS} paths of each kind.");
        if !issues.contains(&reason) {
            issues.push(reason);
        }
        result.rows.truncate(PATHS);
    }
    Ok(result.rows)
}

fn unresolved(issues: &mut Vec<String>, reason: &str) -> Policy {
    issues.push(reason.into());
    Policy {
        ambiguous: true,
        ..Default::default()
    }
}

fn replacements(
    runner: &mut Runner<'_>,
    old: &Node,
    issues: &mut Vec<String>,
) -> Result<Policy, SessionError> {
    // Read just the endpoints to detect cycles before trusting a replacement.
    let links = runner.run(
        LINKS,
        Params::from([("limit".into(), Value::Integer(LINKS_CAP as i64 + 1))]),
    )?;
    if links.truncated || links.rows.len() > LINKS_CAP {
        return Ok(unresolved(
            issues,
            "Too many supersession links to verify replacement scope.",
        ));
    }
    let mut edges = HashMap::<i64, Vec<i64>>::new();
    let mut direct = BTreeMap::<i64, Vec<i64>>::new();
    for link in links.rows {
        let [
            Value::Integer(new),
            Value::Integer(r),
            Value::Integer(prior),
        ] = link.as_slice()
        else {
            return Err(context::changed());
        };
        edges.entry(*prior).or_default().push(*new);
        if *prior == old.id {
            direct.entry(*new).or_default().push(*r);
        }
    }
    if direct.is_empty() {
        return Ok(Policy::default());
    }
    if direct.values().map(Vec::len).sum::<usize>() > REPLACEMENTS || cyclic(old.id, &edges) {
        return Ok(unresolved(
            issues,
            "Too many replacements or a cycle in supersession links.",
        ));
    }
    let ids = direct.keys().copied().map(Value::Integer).collect();
    let limit = Value::Integer(REPLACEMENTS as i64 + 1);
    let result = runner.run(
        BY_NODE,
        Params::from([
            ("ids".into(), Value::List(ids)),
            ("limit".into(), limit.clone()),
        ]),
    )?;
    if result.truncated || result.rows.len() != direct.len() {
        return Ok(unresolved(issues, "Incomplete replacement lookup."));
    }
    let mut keys = Vec::new();
    let mut policy = Policy::default();
    for row in result.rows {
        let [Value::Node(new)] = row.as_slice() else {
            return Err(context::changed());
        };
        let Some(key) = new
            .properties
            .get("id")
            .filter(|id| matches!(id, Value::Integer(_)) || text(new, "id").is_some())
        else {
            return Ok(unresolved(issues, "Replacement lacks an ID."));
        };
        keys.push(key.clone());
        let Some(release) = text(new, "release") else {
            return Ok(unresolved(issues, "Replacement lacks release scope."));
        };
        if key == &old.properties["id"]
            || !policy.releases.insert(release.to_string())
            || text(old, "project").is_none()
            || text(new, "project") != text(old, "project")
            || text(old, "release").is_none()
        {
            return Ok(unresolved(
                issues,
                "Ambiguous replacement project, ID or release scope.",
            ));
        }
        for link in direct.get(&new.id).ok_or_else(context::changed)? {
            policy.replacements.push(format!(
                "Decision #{} · {} · Release {} ─SUPERSEDES #{link}→ Decision #{}",
                new.id,
                show(new, "id"),
                show(new, "release"),
                old.id
            ));
        }
    }
    let unique = runner.run(
        BY_KEY,
        Params::from([
            ("ids".into(), Value::List(keys.clone())),
            ("limit".into(), limit),
        ]),
    )?;
    if unique.truncated
        || unique.rows.len() != keys.len()
        || keys
            .iter()
            .enumerate()
            .any(|(i, key)| keys[..i].contains(key))
    {
        return Ok(unresolved(issues, "Ambiguous replacement ID."));
    }
    policy.replacements.sort();
    Ok(policy)
}

/// A shared descendant is fine. Only a revisit on this path is a cycle.
/// An explicit stack bounds call depth even for a very long history.
fn cyclic(start: i64, edges: &HashMap<i64, Vec<i64>>) -> bool {
    let mut stack = vec![(start, false)];
    let mut active = HashSet::new();
    let mut done = HashSet::new();
    while let Some((id, leaving)) = stack.pop() {
        if leaving {
            active.remove(&id);
            done.insert(id);
        } else if !done.contains(&id) {
            if !active.insert(id) {
                return true;
            }
            stack.push((id, true));
            if let Some(children) = edges.get(&id) {
                stack.extend(children.iter().map(|&child| (child, false)));
            }
        }
    }
    false
}

#[test]
fn a_shared_successor_and_a_disconnected_cycle_leave_the_selected_chain_valid() {
    let mut edges = HashMap::from([(1, vec![2, 3, 2]), (2, vec![4]), (3, vec![4]), (5, vec![5])]);
    assert!(!cyclic(1, &edges));
    edges.insert(4, vec![2]);
    assert!(cyclic(1, &edges));
    assert!(cyclic(5, &edges));
}
