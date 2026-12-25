//! Read-only GPUI application for the web. The engine lives in a dedicated
//! worker. Only file controls, text entry and the NVL surface use DOM nodes.
#![cfg(target_arch = "wasm32")]

#[path = "graph/page.rs"]
pub mod page;
#[path = "theme/tokens.rs"]
pub mod theme;
pub mod typography;

#[path = "browser/explore.rs"]
mod explore;
#[path = "browser/views.rs"]
mod views;

use std::collections::BTreeMap;

use gpui::{Context, Window, WindowAppearance, WindowOptions, prelude::*};
use relatitor_core::graph::bridge::{BRIDGE_VERSION, Command, FromPage, ToPage};
use relatitor_core::graph::bridge::{Popup, Target};
use relatitor_core::graph::{GraphModel, Selection};
use relatitor_core::result::{Graph, ResultSet, Value};
use relatitor_core::shell::{DatabaseTab as Tab, Viewport, Viewports};
use relatitor_core::viewer::source::{Operation, Reads, Routed, Source};
use relatitor_core::viewer::{self, Dot, Lenses};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use theme::{Appearance, Theme};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = viewer)]
    fn mount(callback: &Closure<dyn FnMut(String, String)>, config: &str);
    #[wasm_bindgen(js_namespace = viewer)]
    fn send(json: &str);
    #[wasm_bindgen(js_namespace = viewer)]
    fn place(id: &str, left: f32, top: f32, width: f32, height: f32);
    #[wasm_bindgen(js_namespace = viewer)]
    fn announce(message: &str);
}

#[derive(Deserialize)]
struct Store {
    name: String,
    version: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Lens {
    #[default]
    Graph,
    Table,
    Map,
    Time,
    Vectors,
    Reader,
}

struct Data {
    result: ResultSet,
    graph: Graph,
    model: GraphModel,
    // The table can include relationships without both endpoints. GraphModel
    // deliberately omits those, but the inspector can still show them.
    inspected: Selection,
    lenses: Lenses,
    plot: Option<Result<Vec<Dot>, String>>,
    lens: Lens,
}

impl Lens {
    fn name(self) -> &'static str {
        match self {
            Self::Graph => "Graph",
            Self::Table => "Table",
            Self::Map => "Map",
            Self::Time => "Time",
            Self::Vectors => "Vectors",
            Self::Reader => "Reader",
        }
    }
}

impl Data {
    fn new(result: ResultSet) -> Self {
        let graph = result.graph();
        let model = GraphModel::from_result(&graph);
        let lens = if graph.nodes.is_empty() {
            Lens::Table
        } else {
            Lens::Graph
        };
        let lenses = Lenses::profile(&graph);
        Self {
            result,
            graph,
            model,
            inspected: Selection::default(),
            lenses,
            lens,
            plot: None,
        }
    }
}

#[derive(Default)]
struct Database {
    source: Option<Source>,
    reads: Option<Reads>,
    store: Option<Store>,
    nodes: Option<i64>,
    edges: Option<i64>,
    sample: Option<Data>,
    result: Option<Data>,
    tab: Tab,
    viewports: Viewports,
}

struct Viewer {
    theme: Theme,
    db: Database,
    notice: String,
    ready: bool,
    request: u64,
    next_popup: u32,
    popup: Option<(Popup, Option<Target>)>,
}

impl Viewer {
    fn new(window: &Window, cx: &mut Context<Self>) -> Self {
        let appearance = match window.appearance() {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Appearance::Dark,
            _ => Appearance::Light,
        };
        let theme = Theme::for_appearance(appearance);
        let roles: BTreeMap<_, _> = theme
            .token_groups()
            .into_iter()
            .flat_map(|group| group.tokens)
            .map(|token| (token.name, page::css_colour(token.colour)))
            .collect();
        let config = serde_json::json!({
            "roles":roles, "theme":page::theme_colours(&theme),
            "statements":{"nodes":viewer::NODE_COUNT,"relationships":viewer::EDGE_COUNT,"sample":viewer::SAMPLE},
        });
        let view = cx.weak_entity();
        let mut app = cx.to_async();
        let callback =
            Closure::<dyn FnMut(String, String)>::new(move |kind: String, payload: String| {
                let _ = view.update(&mut app, |view, cx| {
                    match view.receive(&kind, &payload) {
                        Ok(false) => return,
                        Ok(true) => {}
                        Err(error) => {
                            view.notice = format!("Cannot read the browser response. {error}")
                        }
                    }
                    cx.notify();
                });
            });
        mount(&callback, &config.to_string());
        // One GPUI root and one listener for the lifetime of this document.
        callback.forget();
        Self {
            theme,
            db: Database::default(),
            notice: String::new(),
            ready: false,
            request: 0,
            next_popup: 0,
            popup: None,
        }
    }

    fn use_result(&self) -> bool {
        self.db
            .result
            .as_ref()
            .is_some_and(|data| match self.db.tab {
                Tab::Overview => false,
                Tab::Query => true,
                Tab::Explore => !data.graph.nodes.is_empty(),
            })
    }

    fn data(&self) -> Option<&Data> {
        if self.use_result() {
            self.db.result.as_ref()
        } else {
            self.db.sample.as_ref()
        }
    }

    fn data_mut(&mut self) -> Option<&mut Data> {
        if self.use_result() {
            self.db.result.as_mut()
        } else {
            self.db.sample.as_mut()
        }
    }

    fn command(&self, body: ToPage) {
        if self.ready && !body.is_debug_only() {
            let command = Command { req_id: None, body };
            send(&serde_json::to_string(&command).expect("typed graph command"));
        }
    }

    fn dismiss(&mut self) {
        if self.popup.take().is_some() {
            self.command(ToPage::SetPopup { popup: None });
        }
    }

    fn show(&mut self) {
        self.dismiss();
        if !self.ready {
            return;
        }
        // A not-yet-ready page gets the latest complete snapshot at Ready,
        // including any selection or user-pinned positions.
        let Some(data) = self.data().filter(|d| d.lens == Lens::Graph) else {
            return;
        };
        let tab = self.db.tab;
        let (viewport, positions) = self
            .db
            .viewports
            .restore(tab, &data.model)
            .map(|(v, p)| (Some(v), p))
            .unwrap_or_default();
        let body = data
            .model
            .snapshot_with_layout(Default::default(), positions);
        self.request += 1;
        self.db.viewports.shown(tab, self.request);
        let command = Command {
            req_id: Some(self.request),
            body,
        };
        send(&serde_json::to_string(&command).expect("typed graph snapshot"));
        if let Some(Viewport { zoom, pan_x, pan_y }) = viewport {
            self.command(ToPage::SetViewport { zoom, pan_x, pan_y });
        }
    }

    fn answer(&mut self, id: u32, action: Option<String>, values: &[String]) {
        if self.popup.as_ref().is_none_or(|(p, _)| p.id != id) {
            return;
        }
        let Some((menu, target)) = self.popup.take() else {
            return;
        };
        let Some(action) = action.filter(|a| menu.accepts(id, a, values)) else {
            return;
        };
        match (action.as_str(), target) {
            ("graph.fit", None) => self.command(ToPage::Fit { nodes: Vec::new() }),
            ("graph.inspect", Some(Target::Node { id })) => self.inspect(Selection::of_nodes([id])),
            ("graph.inspect", Some(Target::Relationship { id })) => self.inspect(Selection {
                nodes: vec![],
                relationships: vec![id],
            }),
            _ => {}
        }
    }

    fn switch(&mut self, tab: Tab) {
        self.notice.clear();
        self.db.tab = tab;
        if tab == Tab::Overview {
            if let Some(data) = self.data_mut()
                && !data.graph.nodes.is_empty()
            {
                data.lens = Lens::Graph;
            }
        } else if tab == Tab::Query
            && let Some(data) = self.data_mut()
            && !matches!(data.lens, Lens::Graph | Lens::Table)
        {
            data.lens = Lens::Table;
        }
        self.show();
    }

    fn lens(&mut self, lens: Lens) {
        self.notice.clear();
        if let Some(data) = self.data_mut() {
            if lens == Lens::Vectors && data.plot.is_none() {
                data.plot = Some(data.lenses.project(&data.graph));
            }
            data.lens = lens;
            self.show();
        }
    }

    fn inspect(&mut self, selection: Selection) {
        if let Some(data) = self.data_mut() {
            data.inspected = selection.clone();
            let change = data.model.select(selection);
            self.command(change);
        }
    }

    fn receive(&mut self, kind: &str, payload: &str) -> Result<bool, Box<dyn std::error::Error>> {
        match kind {
            "open" => {
                let open: Routed<Store> = serde_json::from_str(payload)?;
                self.dismiss();
                self.db = Database {
                    store: Some(open.body),
                    source: Some(open.source),
                    reads: Some(Reads::new(open.source)),
                    ..Database::default()
                };
                self.command(GraphModel::new().snapshot());
            }
            "notice" => self.notice = payload.into(),
            "begin" => {
                let ticket = serde_json::from_str(payload)?;
                if let Some(reads) = &mut self.db.reads {
                    reads.begin(ticket);
                }
                return Ok(false);
            }
            "reply" => {
                let Some(reads) = &mut self.db.reads else {
                    return Ok(false);
                };
                let Some(done) = reads.finish(serde_json::from_str(payload)?)? else {
                    return Ok(false);
                };
                let result = match done.result {
                    Ok(rows) => rows,
                    Err(message) => {
                        self.notice = message;
                        return Ok(true);
                    }
                };
                match done.ticket.operation {
                    op @ (Operation::Nodes | Operation::Relationships) => {
                        if let Some(Value::Integer(n)) =
                            result.rows.first().and_then(|row| row.first())
                        {
                            if op == Operation::Nodes {
                                self.db.nodes = Some(*n);
                            } else {
                                self.db.edges = Some(*n);
                            }
                        }
                    }
                    op => {
                        let data = Data::new(result);
                        if op == Operation::Sample {
                            self.db.sample = Some(data);
                        } else {
                            self.db.viewports.forget(Tab::Query);
                            self.db.viewports.forget(Tab::Explore);
                            self.db.result = Some(data);
                            self.db.tab = Tab::Query;
                        }
                        self.notice.clear();
                        self.show();
                    }
                }
            }
            "bridge" => {
                let event: Routed<FromPage> = serde_json::from_str(payload)?;
                if Some(event.source) != self.db.source {
                    return Ok(false);
                }
                return Ok(self.graph_event(event.body));
            }
            "ready" => {
                let event: FromPage = serde_json::from_str(payload)?;
                if matches!(event, FromPage::Ready { .. }) {
                    return Ok(self.graph_event(event));
                }
                return Ok(false);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn graph_event(&mut self, event: FromPage) -> bool {
        match event {
            FromPage::Ready { version, .. } => {
                self.ready = version == BRIDGE_VERSION;
                if self.ready {
                    self.command(ToPage::SetTheme {
                        theme: page::theme_colours(&self.theme),
                    });
                    self.command(ToPage::SetStyle {
                        style: Default::default(),
                    });
                    self.show();
                } else {
                    self.notice = "Graph version mismatch. Reload the viewer.".into();
                }
            }
            FromPage::Viewport {
                set_graph,
                zoom,
                pan_x,
                pan_y,
            } => {
                self.db
                    .viewports
                    .record(set_graph, Viewport { zoom, pan_x, pan_y });
                return false;
            }
            FromPage::LayoutPositions {
                set_graph,
                positions,
            } => {
                self.db.viewports.record_positions(set_graph, &positions);
                return false;
            }
            FromPage::ContextMenu { at, target, .. } => {
                if let Some(data) = self.data()
                    && data.lens == Lens::Graph
                    && match &target {
                        Some(Target::Node { id }) => data.model.node(id).is_some(),
                        Some(Target::Relationship { id }) => data.model.relationship(id).is_some(),
                        None => true,
                    }
                {
                    self.next_popup = self.next_popup.wrapping_add(1);
                    let popup =
                        Popup::graph_menu(self.next_popup, at, target.as_ref(), false, false);
                    self.popup = Some((popup.clone(), target));
                    self.command(ToPage::SetPopup { popup: Some(popup) });
                }
                return false;
            }
            FromPage::PopupResult { id, action, values } => self.answer(id, action, &values),
            FromPage::SelectionChanged { selection, .. } => {
                if let Some(data) = self.data_mut()
                    && data.lens == Lens::Graph
                {
                    let changed = data.model.record_selection(selection);
                    // A table row can inspect an edge without visible
                    // endpoints. Clearing it on an already empty graph
                    // selection must still redraw the inspector.
                    let refresh = changed || data.inspected != *data.model.selection();
                    data.inspected = data.model.selection().clone();
                    return refresh;
                }
            }
            FromPage::NodesMoved { positions, .. } => {
                if let Some(data) = self.data_mut() {
                    data.model.record_moves(&positions);
                }
                return false;
            }
            FromPage::Error { message } => self.notice = format!("Graph error. {message}"),
            _ => return false,
        }
        true
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    gpui_platform::web_init();
    gpui_platform::single_threaded_web().run(|cx| {
        typography::register_fonts(cx);
        cx.open_window(WindowOptions::default(), |window, cx| {
            cx.new(|cx| Viewer::new(window, cx))
        })
        .detach_and_log_err(cx);
    });
}
