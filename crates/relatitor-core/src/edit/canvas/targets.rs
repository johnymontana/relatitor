use super::*;
use crate::graph::{GraphNode, GraphRelationship, bridge, result_view::truncate_caption};

/// Keep the two id spaces distinct even if a relationship and a node have
/// the same stored id. A preview may still display a deletion struck through.
pub(super) struct Current<'a> {
    graph: &'a GraphModel,
    created: BTreeSet<Target>,
    deleted: BTreeSet<Target>,
}

impl<'a> Current<'a> {
    pub(super) fn new(stage: &Stage, graph: &'a GraphModel) -> Self {
        let mut current = Self {
            graph,
            created: BTreeSet::new(),
            deleted: BTreeSet::new(),
        };
        for c in stage.changes() {
            match c {
                Change::CreateNode { temporary, .. } => {
                    current
                        .created
                        .insert(Target::Node(ElementId::Temporary(*temporary)));
                }
                Change::CreateRelationship { temporary, .. } => {
                    current
                        .created
                        .insert(Target::Relationship(ElementId::Temporary(*temporary)));
                }
                Change::DeleteNode { id, .. } => {
                    current.deleted.insert(Target::Node(*id));
                }
                Change::DeleteRelationship { id } => {
                    current.deleted.insert(Target::Relationship(*id));
                }
                _ => {}
            }
        }
        current
    }

    fn check(&self, target: Target) -> Result<ElementId, String> {
        let id = match target {
            Target::Node(id) | Target::Relationship(id) => id,
        };
        if matches!(id, ElementId::Temporary(_)) && !self.created.contains(&target) {
            return Err("That pending element is no longer staged.".into());
        }
        if self.deleted.contains(&target) {
            return Err("That element is already marked for deletion.".into());
        }
        Ok(id)
    }

    pub(super) fn node(&self, text: &str) -> Result<(ElementId, &GraphNode), String> {
        let id = parse_id(text)?;
        let node = self
            .graph
            .node(text)
            .ok_or("That node is no longer in the graph.")?;
        self.check(Target::Node(id))?;
        Ok((id, node))
    }

    fn edge(&self, text: &str) -> Result<(ElementId, &GraphRelationship), String> {
        let id = parse_id(text)?;
        let edge = self
            .graph
            .relationship(text)
            .ok_or("That relationship is no longer in the graph.")?;
        self.check(Target::Relationship(id))?;
        self.node(&edge.from)?;
        self.node(&edge.to)?;
        Ok((id, edge))
    }

    pub(super) fn deletion(
        &self,
        stage: &Stage,
        selection: &Selection,
    ) -> Result<Vec<Change>, String> {
        if selection.is_empty() {
            return Err("Select a node or relationship to delete.".into());
        }
        let nodes = selection
            .nodes
            .iter()
            .map(|n| self.node(n).map(|(id, _)| id))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let edges = selection
            .relationships
            .iter()
            .map(|r| self.edge(r).map(|(id, _)| id))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let incident = |edge, start, end| {
            (nodes.contains(&start) || nodes.contains(&end))
                && !edges.contains(&edge)
                && !self.deleted.contains(&Target::Relationship(edge))
        };
        let reason = "Delete the incident relationships first, or select them with the node.";
        if !nodes.is_empty() {
            for rel in self.graph.relationships() {
                if incident(parse_id(&rel.id)?, parse_id(&rel.from)?, parse_id(&rel.to)?) {
                    return Err(reason.into());
                }
            }
            // Pending edges may be outside this result, for example after
            // switching tabs. They also need an explicit deletion.
            for change in stage.changes() {
                if let Change::CreateRelationship {
                    temporary,
                    start,
                    end,
                    ..
                } = change
                    && incident(ElementId::Temporary(*temporary), *start, *end)
                {
                    return Err(reason.into());
                }
            }
        }
        // An incident edge absent from the result must never be removed
        // implicitly. A non-detaching delete lets Relate reject it safely.
        Ok(edges
            .into_iter()
            .map(|id| Change::DeleteRelationship { id })
            .chain(
                nodes
                    .into_iter()
                    .map(|id| Change::DeleteNode { id, detach: false }),
            )
            .collect())
    }
}

/// Resolve keyboard input against this graph only. Never guess which of
/// several equal captions the person meant, even if one was selected.
pub fn endpoint(graph: &GraphModel, text: &str) -> Result<String, String> {
    let text = text.trim();
    if let Some(id) = text.strip_prefix('#') {
        return graph
            .node(id)
            .map(|n| n.id.clone())
            .ok_or_else(|| "No such ID in view.".into());
    }
    if text.is_empty() {
        return Err("Enter a caption or #ID.".into());
    }
    let mut matches = graph
        .nodes()
        .iter()
        .filter(|n| n.caption.eq_ignore_ascii_case(text));
    let Some(first) = matches.next() else {
        return Err("No matching caption in view. Enter the caption or #ID.".into());
    };
    if let Some(other) = matches.next() {
        return Err(format!(
            "Several nodes share that caption. Enter an ID such as #{} or #{}.",
            first.id, other.id
        ));
    }
    Ok(first.id.clone())
}

/// Identify a property editor by the exact clicked element, including the
/// id space. Captions are only for display and may be shared by many nodes.
pub fn property_target(
    stage: &Stage,
    graph: &GraphModel,
    element: &bridge::Target,
) -> Result<(Target, String), String> {
    let current = Current::new(stage, graph);
    match element {
        bridge::Target::Node { id } => {
            let (id, node) = current.node(id)?;
            Ok((Target::Node(id), node_description(node)))
        }
        bridge::Target::Relationship { id } => {
            let (target, edge) = current.edge(id)?;
            let kind = truncate_caption(&edge.rel_type, 32);
            let mut description = format!("{kind} · relationship #{id}");
            if !edge.caption.is_empty() && edge.caption != edge.rel_type {
                description = format!("{} · {description}", truncate_caption(&edge.caption, 48));
            }
            Ok((
                Target::Relationship(target),
                description.replace(['\n', '\r'], " "),
            ))
        }
    }
}

/// Pending elements have no store record for the inspector to load.
pub fn pending_properties(stage: &Stage, target: Target) -> Option<&Map> {
    stage.changes().find_map(|change| match change {
        Change::CreateNode { properties, .. } | Change::CreateRelationship { properties, .. }
            if change.target() == target =>
        {
            Some(properties)
        }
        _ => None,
    })
}

fn node_description(node: &crate::graph::GraphNode) -> String {
    let label = node.labels.first().map_or("No label", String::as_str);
    let caption = truncate_caption(&node.caption, 48);
    let label = truncate_caption(label, 32);
    format!("{caption} · {label} · #{}", node.id).replace(['\n', '\r'], " ")
}

/// Describe the exact directed pair accepted by the canvas. A blank end
/// gets the id the candidate would allocate, without reserving it on Cancel.
pub fn direction(
    stage: &Stage,
    graph: &GraphModel,
    connection: &Connection,
) -> Result<String, String> {
    let current = Current::new(stage, graph);
    let [from, to] = connection.endpoints(
        |id| current.node(id).map(|(_, node)| node_description(node)),
        || {
            let id = graph_id(ElementId::Temporary(stage.next_temporary_id()));
            Ok(format!("New node · #{id} · labels below"))
        },
    )?;
    Ok(format!("From  {from}\n→ To  {to}"))
}
