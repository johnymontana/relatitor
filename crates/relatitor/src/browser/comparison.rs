//! Temporary read-only graphs (ADR-0009 and proposed ADR-0058). One model
//! per observation and side. A new mount gets a new setGraph request and
//! cannot take a layout, popup result or selection from a previous renderer.
use super::{Appearance, Theme, page};
use relatitor_core::graph::bridge::{BRIDGE_VERSION, Command, FromPage, Popup, Target, ToPage};
use relatitor_core::graph::{GraphModel, Selection};
use relatitor_core::result::{Graph, Value};
use relatitor_core::shell::{DatabaseTab, Viewport, Viewports};
use relatitor_core::viewer::matching::MAX_BYTES;
use serde::Serialize;
use wasm_bindgen::prelude::*;

const TAB: DatabaseTab = DatabaseTab::Query;

#[wasm_bindgen]
pub struct ComparisonGraph {
    model: GraphModel,
    result: Graph,
    view: Viewports,
    mount: u32,
    popup: Option<(Popup, Option<Target>)>,
}

#[derive(Default, Serialize)]
struct Reply {
    commands: Vec<Command>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selection: Option<Option<Target>>,
}

impl Reply {
    fn send(&mut self, body: ToPage) {
        self.commands.push(Command { req_id: None, body });
    }
}

fn json(value: impl Serialize) -> Result<String, String> {
    serde_json::to_string(&value).map_err(|e| e.to_string())
}

#[wasm_bindgen]
pub fn comparison_theme(dark: bool) -> Result<String, String> {
    let theme = Theme::for_appearance(if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    });
    json((page::theme_colours(&theme), super::theme_roles(&theme)))
}

impl ComparisonGraph {
    pub(super) fn from_model(model: GraphModel) -> Self {
        Self {
            model,
            result: Graph::default(),
            view: Viewports::default(),
            mount: 0,
            popup: None,
        }
    }

    fn ready(&mut self, reply: &mut Reply) {
        self.popup = None;
        let (viewport, positions) = self
            .view
            .restore(TAB, &self.model)
            .map(|(v, p)| (Some(v), p))
            .unwrap_or_default();
        let request = u64::from(self.mount);
        self.view.shown(TAB, request);
        reply.commands.push(Command {
            req_id: Some(request),
            body: self
                .model
                .snapshot_with_layout(Default::default(), positions),
        });
        if let Some(Viewport { zoom, pan_x, pan_y }) = viewport {
            reply.send(ToPage::SetViewport { zoom, pan_x, pan_y });
        }
    }

    fn has(&self, target: &Target) -> bool {
        match target {
            Target::Node { id } => self.model.node(id).is_some(),
            Target::Relationship { id } => self.model.relationship(id).is_some(),
        }
    }

    fn choose(&mut self, target: Option<Target>) -> ToPage {
        self.model.select(match target {
            Some(Target::Node { id }) => Selection::of_nodes([id]),
            Some(Target::Relationship { id }) => Selection {
                nodes: vec![],
                relationships: vec![id],
            },
            None => Selection::default(),
        })
    }
}

#[wasm_bindgen]
impl ComparisonGraph {
    #[wasm_bindgen(constructor)]
    pub fn new(rows: &str) -> Result<ComparisonGraph, String> {
        if rows.len() > MAX_BYTES {
            return Err("Narrow the graph result to 16 MiB.".into());
        }
        let rows: Vec<Vec<Value>> = serde_json::from_str(rows).map_err(|e| e.to_string())?;
        let graph = Graph::from_values(rows.iter().flatten());
        if graph.nodes.is_empty() {
            return Err("No nodes returned. Include nodes and relationship endpoints.".into());
        }
        if graph.nodes.len() > 1000 || graph.relationships.len() > 2000 {
            return Err("Narrow each graph to 1,000 nodes and 2,000 relationships.".into());
        }
        let mut pane = Self::from_model(GraphModel::from_result(&graph));
        pane.result = graph;
        Ok(pane)
    }

    /// Metadata for the keyboard table, without copying every property.
    pub fn table(&self) -> Result<String, String> {
        json((
            self.model.nodes(),
            self.model.relationships(),
            self.result
                .relationships
                .len()
                .saturating_sub(self.model.relationships().len()),
        ))
    }

    pub fn inspect(&self, target: &str) -> Result<String, String> {
        let target: Target = serde_json::from_str(target).map_err(|e| e.to_string())?;
        match target {
            Target::Node { id } => json(self.result.nodes.iter().find(|n| n.id.to_string() == id)),
            Target::Relationship { id } => json(
                self.result
                    .relationships
                    .iter()
                    .find(|r| r.id.to_string() == id),
            ),
        }
    }

    pub fn attach(&mut self, mount: u32) {
        self.mount = mount;
        self.popup = None;
    }

    pub fn select(&mut self, target: &str) -> Result<String, String> {
        let target: Option<Target> = serde_json::from_str(target).map_err(|e| e.to_string())?;
        if target.as_ref().is_some_and(|t| !self.has(t)) {
            return Err("Element outside this result graph.".into());
        }
        let mut reply = Reply::default();
        reply.send(self.choose(target));
        json(reply)
    }

    pub fn receive(&mut self, mount: u32, serial: u32, message: &str) -> Result<String, String> {
        let mut reply = Reply::default();
        if self.mount != mount {
            return json(reply);
        }
        let event: FromPage = serde_json::from_str(message).map_err(|e| e.to_string())?;
        match event {
            FromPage::Ready { version, .. } => {
                if version != BRIDGE_VERSION {
                    return Err("Graph version mismatch. Reload the viewer.".into());
                }
                self.ready(&mut reply);
            }
            FromPage::Viewport {
                set_graph,
                zoom,
                pan_x,
                pan_y,
            } => {
                self.view.record(set_graph, Viewport { zoom, pan_x, pan_y });
            }
            FromPage::LayoutPositions {
                set_graph,
                positions,
            } => self.view.record_positions(set_graph, &positions),
            FromPage::NodesMoved { positions, .. } => self.model.record_moves(&positions),
            FromPage::ContextMenu { at, target, .. } => {
                if target.as_ref().is_none_or(|t| self.has(t)) {
                    let popup = Popup::graph_menu(serial, at, target.as_ref(), false, false);
                    self.popup = Some((popup.clone(), target));
                    reply.send(ToPage::SetPopup { popup: Some(popup) });
                }
            }
            FromPage::PopupResult { id, action, values } => {
                if self.popup.as_ref().is_some_and(|(menu, _)| menu.id == id)
                    && let Some((menu, target)) = self.popup.take()
                    && let Some(action) = action.filter(|a| menu.accepts(id, a, &values))
                {
                    match action.as_str() {
                        "graph.fit" => reply.send(ToPage::Fit { nodes: vec![] }),
                        "graph.inspect" => {
                            reply.selection = Some(target.clone());
                            reply.send(self.choose(target));
                        }
                        _ => {}
                    }
                }
            }
            FromPage::SelectionChanged { selection, .. } => {
                // One inspector and at most one link. Collapse a multi-select
                // gesture in the graph too so all three views agree.
                let target = selection
                    .nodes
                    .first()
                    .map(|id| Target::Node { id: id.clone() })
                    .or_else(|| {
                        selection
                            .relationships
                            .first()
                            .map(|id| Target::Relationship { id: id.clone() })
                    });
                if target.as_ref().is_none_or(|t| self.has(t)) {
                    reply.selection = Some(target.clone());
                    if selection.nodes.len() + selection.relationships.len() > 1 {
                        reply.send(self.choose(target));
                    } else {
                        self.model.record_selection(selection);
                    }
                }
            }
            FromPage::Error { message } => return Err(message),
            _ => {}
        }
        json(reply)
    }
}
