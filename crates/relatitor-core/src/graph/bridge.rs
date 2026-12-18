//! The typed bridge between Rust and the graph page (ADR-0009).
//!
//! Rust sends [`Command`]s: a [`ToPage`] body and an optional request id. The page
//! answers a command that has a request id with [`FromPage::Ack`], and reports
//! gestures and errors as [`FromPage`] messages. Both travel as JSON: commands are
//! tagged by `cmd`, page messages by `t`, and field names are camelCase.
//!
//! The page's copy of these types is `crates/relatitor/web/src/bridge.ts`. They must
//! agree, and [`BRIDGE_VERSION`] changes whenever they change: the page reports its
//! version in [`FromPage::Ready`], and the app refuses a page of another version.
//! [`samples`] holds one example of every message; the app crate's
//! `tests/bridge_schema.rs` keeps `web/test/bridge-samples.json` equal to it, and the
//! web project's `npm test` checks every sample against the TypeScript schema.
//!
//! The message set is an internal API, versioned with the app.

use serde::{Deserialize, Serialize};

use super::model::{GraphNode, GraphRelationship, NodePosition, Point, Selection};

/// The version of the message set. Bump it, here and in `bridge.ts`, on any change.
pub const BRIDGE_VERSION: u32 = 11;

/// A command to the page, as sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    /// Set when the page should acknowledge the command; the acknowledgement carries
    /// it back.
    pub req_id: Option<u64>,
    #[serde(flatten)]
    pub body: ToPage,
}

/// What a command asks of the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ToPage {
    /// Replace everything the page shows with this graph and selection. Sent when the
    /// page loads and again whenever it reloads.
    SetGraph {
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
        selection: Selection,
        layout: Layout,
        /// The tab's settled layout, separate from user pins. Empty for a new graph.
        positions: Vec<NodePosition>,
    },
    /// Add these elements, replacing any with the same id.
    Add {
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
    },
    /// Restyle elements the page already shows.
    Update {
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
    },
    /// Remove elements by id.
    Remove {
        nodes: Vec<String>,
        relationships: Vec<String>,
    },
    /// Select exactly these elements.
    SetSelection {
        selection: Selection,
    },
    /// How every element is drawn.
    SetStyle {
        style: GraphStyle,
    },
    SetLayout {
        layout: Layout,
    },
    /// Let every node go and run the layout again (issue #33). NVL runs a
    /// layout again only when its type changes, so this asks for it.
    Relayout,
    /// Zoom to fit these nodes, or every node when the list is empty.
    Fit {
        nodes: Vec<String>,
    },
    /// Set the zoom level: 1 is NVL's natural size.
    Zoom {
        scale: f64,
    },
    /// Multiply the page's current zoom level by `factor`: zoom in and out from
    /// wherever the user's own wheel or pinch zoom left it, which Rust does not track.
    ZoomBy {
        factor: f64,
    },
    /// Give the next fit's place to this zoom and pan (issue #165): when the graph
    /// last sent would be fitted, once its layout settles, the page shows this
    /// viewport instead. When no fit is waiting, the page shows it at once. `zoom` is
    /// NVL's scale and the pan is the point, in layout coordinates, at the centre of
    /// the view, as [`FromPage::Viewport`] reports them.
    SetViewport {
        zoom: f64,
        pan_x: f64,
        pan_y: f64,
    },
    /// Centre this node at NVL's natural size (zoom 1) in the next fit's place
    /// (issue #436): when the graph last sent waits for its fit, the page centres the
    /// node once its layout settles instead of fitting the whole graph; when no fit
    /// is waiting, at once. It replaces a viewport waiting from
    /// [`ToPage::SetViewport`]. A node the page does not hold is ignored (the page
    /// fits as it would have).
    Focus {
        node: String,
    },
    /// What a drag on the canvas does.
    SetMode {
        mode: Mode,
    },
    /// The theme's colours.
    SetTheme {
        theme: ThemeColours,
    },
    /// Show the Rust-owned popup above a child graph, or dismiss it.
    SetPopup {
        popup: Option<Popup>,
    },
    // Debug commands. Only the self-test (`--selftest`) and the key probe
    // (`--key-probe`) send the commands through KeyReport; [`ToPage::is_debug_only`] names
    // them, and the app's graph surface drops them in any other run. They stay
    // in this enum so the wire, and its schema check, has one message set.
    /// Self-test only: click a node with DOM mouse events, so the page's own click
    /// handler runs.
    SelftestClick {
        node: String,
    },
    /// Self-test only: drag the first node with DOM mouse events.
    SelftestDrag,
    /// Self-test only: reload the page.
    SelftestReload,
    /// Self-test only: throw an error, inside the command or later on its own.
    SelftestThrow {
        asynchronous: bool,
    },
    /// Self-test only: report the page origin and the resources it loaded.
    OfflineReport,
    /// Self-test and key probe only (ADR-0010): start a fresh log of the keys and
    /// editing events the page sees. With `field`, the page shows a text field and
    /// gives it the keyboard; with `prevent_default`, the page calls `preventDefault`
    /// on every key pressed outside that field.
    KeyProbe {
        field: bool,
        prevent_default: bool,
    },
    /// Self-test and key probe only: acknowledged with the page's key log, the text
    /// field's value and where the page's keyboard focus is.
    KeyReport,

    /// A local text edit initiated by the host, scoped to one focus interval.
    /// Only a Paste sends text. Copy and Cut return the selection in the ack.
    EditField {
        field: u32,
        edit: FieldEdit,
        text: Option<String>,
    },
}

/// Editing shortcuts scoped to a text field on the page (ADR-0010).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FieldEdit {
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

impl ToPage {
    /// Every command name, in declaration order.
    pub const KINDS: [&'static str; 24] = [
        "setGraph",
        "add",
        "update",
        "remove",
        "setSelection",
        "setStyle",
        "setLayout",
        "relayout",
        "fit",
        "zoom",
        "zoomBy",
        "setViewport",
        "focus",
        "setMode",
        "setTheme",
        "setPopup",
        "selftestClick",
        "selftestDrag",
        "selftestReload",
        "selftestThrow",
        "offlineReport",
        "keyProbe",
        "keyReport",
        "editField",
    ];

    /// Whether only a debug run (the self-test or the key probe) may send this
    /// command. The app's graph surface drops a debug command in any other run.
    pub fn is_debug_only(&self) -> bool {
        match self {
            Self::SelftestClick { .. }
            | Self::SelftestDrag
            | Self::SelftestReload
            | Self::SelftestThrow { .. }
            | Self::OfflineReport
            | Self::KeyProbe { .. }
            | Self::KeyReport => true,
            Self::SetGraph { .. }
            | Self::Add { .. }
            | Self::Update { .. }
            | Self::Remove { .. }
            | Self::SetSelection { .. }
            | Self::SetStyle { .. }
            | Self::SetLayout { .. }
            | Self::Relayout
            | Self::Fit { .. }
            | Self::Zoom { .. }
            | Self::ZoomBy { .. }
            | Self::SetViewport { .. }
            | Self::Focus { .. }
            | Self::SetMode { .. }
            | Self::SetTheme { .. }
            | Self::SetPopup { .. }
            | Self::EditField { .. } => false,
        }
    }

    /// The command's name, as its `cmd` field and its acknowledgement carry it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::SetGraph { .. } => "setGraph",
            Self::Add { .. } => "add",
            Self::Update { .. } => "update",
            Self::Remove { .. } => "remove",
            Self::SetSelection { .. } => "setSelection",
            Self::SetStyle { .. } => "setStyle",
            Self::SetLayout { .. } => "setLayout",
            Self::Relayout => "relayout",
            Self::Fit { .. } => "fit",
            Self::Zoom { .. } => "zoom",
            Self::ZoomBy { .. } => "zoomBy",
            Self::SetViewport { .. } => "setViewport",
            Self::Focus { .. } => "focus",
            Self::SetMode { .. } => "setMode",
            Self::SetTheme { .. } => "setTheme",
            Self::SetPopup { .. } => "setPopup",
            Self::SelftestClick { .. } => "selftestClick",
            Self::SelftestDrag => "selftestDrag",
            Self::SelftestReload => "selftestReload",
            Self::SelftestThrow { .. } => "selftestThrow",
            Self::OfflineReport => "offlineReport",
            Self::KeyProbe { .. } => "keyProbe",
            Self::KeyReport => "keyReport",
            Self::EditField { .. } => "editField",
        }
    }
}

/// How the page draws every element. Colours, captions and sizes per element come
/// with the elements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphStyle {
    pub node_captions: bool,
    pub relationship_captions: bool,
    /// Relationship line width, in NVL's units.
    pub relationship_width: f64,
}

impl Default for GraphStyle {
    fn default() -> Self {
        Self {
            node_captions: true,
            relationship_captions: true,
            relationship_width: 1.,
        }
    }
}

/// NVL's layouts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    #[default]
    ForceDirected,
    Hierarchical,
    Grid,
    Circular,
    /// No layout: nodes stay where they are put.
    Free,
}

/// What a drag on the canvas does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Draws a selection box.
    Select,
    /// Pans the view.
    #[default]
    Pan,
    /// Draws a relationship from a node. The page reports it as a proposal
    /// ([`FromPage::DrawEnded`]) and does not keep it.
    Draw,
}

/// The theme's colours, as CSS colour strings, from the app's role tokens
/// (ADR-0016) and label slots (ADR-0017). The page writes no colour of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeColours {
    pub appearance: Appearance,
    /// The graph canvas.
    pub canvas: String,
    pub text: String,
    /// Relationships and their captions.
    pub muted: String,
    /// The ring around a selected element.
    pub select: String,
    /// The band inside the selection ring.
    pub select_halo: String,
    /// The label fills in slot order, then the neutral.
    pub label_fills: Vec<String>,
    /// The amounts scale, `h1` to `h4`: the fills of a node's amount steps 1 to
    /// 4 when its label is coloured by a number (issue #30).
    pub amount_fills: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Appearance {
    Dark,
    Light,
}

/// Rust keeps the popup and its target. An answer can choose only an enabled
/// item on the current popup. Coordinates are CSS pixels in the graph view.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Popup {
    pub id: u32,
    pub at: Point,
    pub kind: PopupKind,
    pub title: String,
    pub items: Vec<PopupItem>,
    pub fields: Vec<PopupField>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PopupKind {
    Menu,
    Tooltip,
    Editor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopupItem {
    pub action: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopupField {
    pub label: String,
    pub value: String,
}

impl Popup {
    /// Both native and child hosts render this same ordered set. Only the
    /// query result owns exploration history or a graph that can be edited.
    pub fn graph_menu(
        id: u32,
        at: Point,
        target: Option<&Target>,
        query: bool,
        editing: bool,
    ) -> Self {
        let mut items = Vec::new();
        let mut add = |action: &str, label: &str| {
            items.push(PopupItem {
                action: action.into(),
                label: label.into(),
                enabled: true,
            })
        };
        if let Some(element) = target {
            add("graph.inspect", "Show in Inspector");
            if query {
                if matches!(element, Target::Node { .. }) {
                    add("graph.expand", "Expand neighbours");
                }
                add("graph.remove_from_view", "Remove from view");
                if editing {
                    add("edit.bulk_selection", "Edit selection…");
                }
            }
        } else {
            add("graph.fit", "Fit graph");
            if query {
                add("graph.reset_view", "Reset view");
            }
        }
        Self {
            id,
            at,
            kind: PopupKind::Menu,
            title: String::new(),
            items,
            fields: Vec::new(),
        }
    }

    /// A page cannot invent an action or replay an answer for an old menu.
    pub fn accepts(&self, id: u32, action: &str, values: &[String]) -> bool {
        self.accepted_item(id, action, values.len()).is_some()
    }

    /// Preserve the offered payload when resolving a wire action.
    pub fn accepted_item(&self, id: u32, action: &str, count: usize) -> Option<&PopupItem> {
        if self.id != id || self.kind == PopupKind::Tooltip || self.fields.len() != count {
            return None;
        }
        self.items
            .iter()
            .find(|item| item.enabled && item.action == action)
    }
}

/// A message from the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FromPage {
    /// The page has loaded and takes commands. Sent again after a reload.
    Ready {
        /// The page's [`BRIDGE_VERSION`].
        version: u32,
        width: f64,
        height: f64,
        webgl2: bool,
        href: String,
    },
    /// NVL has drawn the graph a `setGraph` gave it. `non_blank` is false if its
    /// canvases came out empty.
    Rendered {
        node_count: usize,
        relationship_count: usize,
        non_blank: bool,
        colours: usize,
        why: String,
    },
    NodeClick {
        id: String,
        modifiers: Modifiers,
        /// False when the click was made by a script, as the self-test's is.
        trusted: bool,
    },
    NodeDoubleClick {
        at: Option<Point>,
        id: String,
        modifiers: Modifiers,
    },
    RelationshipClick {
        id: String,
        modifiers: Modifiers,
    },
    /// A click on empty canvas.
    CanvasClick {
        modifiers: Modifiers,
    },
    /// Locations in page coordinates (popup) and layout coordinates (new node).
    CanvasDoubleClick {
        at: Point,
        position: Point,
    },
    /// The pointer moved onto an element, or off every element. `at` is where
    /// the pointer was, in CSS pixels from the page's top left corner, as
    /// [`FromPage::ContextMenu`] has it; none when the page could not tell.
    Hover {
        target: Option<Target>,
        at: Option<Point>,
    },
    /// The user changed the selection by clicking or by drawing a box.
    SelectionChanged {
        selection: Selection,
        source: SelectionSource,
    },
    /// The user dragged nodes; they stay where they were dropped.
    NodesMoved {
        positions: Vec<NodePosition>,
        trusted: bool,
    },
    /// A relationship drawn in draw mode: a proposal, not shown as real until Rust
    /// adds it. `to` is the end node, or none when the drag ended on empty canvas at
    /// `at` (graph coordinates).
    DrawEnded {
        from: String,
        to: Option<String>,
        at: Option<Point>,
    },
    /// A right click, or the context menu key. `at` is in CSS pixels from the page's
    /// top left corner.
    ContextMenu {
        position: Option<Point>,
        at: Point,
        target: Option<Target>,
    },
    /// Cancel (no action), or choose one item with the editor values in field order.
    PopupResult {
        id: u32,
        action: Option<String>,
        values: Vec<String>,
    },
    /// A key pressed while the page has the keyboard that the page did not use
    /// (ADR-0010): not typed into a text field, not part of an input method
    /// composition, and not stopped with `preventDefault`. Rust may act on it, as edit
    /// mode will on Delete with a selection. GPUI's own bindings for plain keys never
    /// fire while the page has the keyboard, so this is how Rust hears such a key.
    UnhandledKey {
        key: String,
        code: String,
        modifiers: Modifiers,
        repeat: bool,
    },
    /// A script error, a content security policy violation, an unhandled rejection or
    /// a command that failed.
    Error {
        message: String,
    },
    /// The graph container changed size, in CSS pixels.
    Resized {
        width: f64,
        height: f64,
    },
    /// The zoom or pan changed: by the user's wheel, pinch or drag, by a zoom or fit
    /// command, or by the fit of a new graph (issue #165). Sent once the change has
    /// stopped for a moment, not for every step of it. `zoom` is NVL's scale and the
    /// pan is the point, in layout coordinates, at the centre of the view.
    Viewport {
        /// The request id of the graph this report belongs to.
        set_graph: u64,
        zoom: f64,
        pan_x: f64,
        pan_y: f64,
    },
    /// The page's settled layout for this setGraph request (issue #408).
    /// Unlike NodesMoved, this never pins nodes.
    LayoutPositions {
        set_graph: u64,
        positions: Vec<NodePosition>,
    },
    /// The answer to a command that has a request id. `detail` is what the page read
    /// back after it ran the command.
    Ack {
        cmd: String,
        req_id: Option<u64>,
        ok: bool,
        detail: serde_json::Value,
    },
    /// The answer to [`ToPage::OfflineReport`].
    Resources {
        origin: String,
        names: Vec<String>,
    },
    /// Each time a plain text field gains focus it has a new number. Blur
    /// ends the interval. This message alone never authorizes clipboard access.
    FieldFocus {
        field: Option<u32>,
    },
}

impl FromPage {
    /// Every message name, in declaration order.
    pub const KINDS: [&'static str; 21] = [
        "ready",
        "rendered",
        "nodeClick",
        "nodeDoubleClick",
        "relationshipClick",
        "canvasClick",
        "canvasDoubleClick",
        "hover",
        "selectionChanged",
        "nodesMoved",
        "drawEnded",
        "contextMenu",
        "popupResult",
        "unhandledKey",
        "error",
        "resized",
        "viewport",
        "layoutPositions",
        "ack",
        "resources",
        "fieldFocus",
    ];

    /// The message's name, as its `t` field carries it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Ready { .. } => "ready",
            Self::Rendered { .. } => "rendered",
            Self::NodeClick { .. } => "nodeClick",
            Self::NodeDoubleClick { .. } => "nodeDoubleClick",
            Self::RelationshipClick { .. } => "relationshipClick",
            Self::CanvasClick { .. } => "canvasClick",
            Self::CanvasDoubleClick { .. } => "canvasDoubleClick",
            Self::Hover { .. } => "hover",
            Self::SelectionChanged { .. } => "selectionChanged",
            Self::NodesMoved { .. } => "nodesMoved",
            Self::DrawEnded { .. } => "drawEnded",
            Self::ContextMenu { .. } => "contextMenu",
            Self::PopupResult { .. } => "popupResult",
            Self::UnhandledKey { .. } => "unhandledKey",
            Self::Error { .. } => "error",
            Self::Resized { .. } => "resized",
            Self::Viewport { .. } => "viewport",
            Self::LayoutPositions { .. } => "layoutPositions",
            Self::Ack { .. } => "ack",
            Self::Resources { .. } => "resources",
            Self::FieldFocus { .. } => "fieldFocus",
        }
    }
}

/// The modifier keys held during a gesture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

impl Modifiers {
    /// Whether a key held with these modifiers is a command shortcut: Command or
    /// Control is held. Command shortcuts stay with GPUI wherever the keyboard is
    /// (ADR-0010); any other key is a plain key.
    pub fn is_command(&self) -> bool {
        self.meta || self.ctrl
    }
}

/// The element under a gesture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    Node { id: String },
    Relationship { id: String },
}

/// How the user changed the selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SelectionSource {
    /// A click on a node or relationship.
    Click,
    /// A selection box.
    Box,
    /// A click on empty canvas, which clears the selection.
    Canvas,
}

pub mod samples {
    //! One example of every message, for the schema check between Rust and the page.
    //!
    //! `crates/relatitor/web/test/bridge-samples.json` holds [`json`]'s output. The
    //! app crate's `tests/bridge_schema.rs` fails when the file and this module
    //! differ (set `RELATITOR_BLESS=1` to rewrite it), and the web project's
    //! `npm test` checks every sample against `web/src/bridge.ts`.

    use serde_json::json;

    use super::*;
    use crate::graph::model::DEFAULT_NODE_SIZE;

    /// 2^53 + 1: an id a JavaScript number cannot hold, so the samples show it as text.
    const BIG_ID: &str = "9007199254740993";

    fn nodes() -> Vec<GraphNode> {
        vec![
            GraphNode {
                id: BIG_ID.into(),
                labels: vec!["Person".into(), "Author".into()],
                caption: "Ada".into(),
                slot: 0,
                size: DEFAULT_NODE_SIZE,
                pinned: None,
                amount: None,
            },
            GraphNode {
                id: "2".into(),
                labels: vec!["City".into()],
                caption: "London".into(),
                slot: 1,
                size: 40.,
                pinned: Some(Point { x: 12.5, y: -3. }),
                amount: Some(3),
            },
        ]
    }

    fn positions() -> Vec<NodePosition> {
        vec![
            NodePosition {
                id: BIG_ID.into(),
                x: 4.,
                y: 5.25,
            },
            NodePosition {
                id: "2".into(),
                x: 12.5,
                y: -3.,
            },
        ]
    }

    fn relationships() -> Vec<GraphRelationship> {
        vec![GraphRelationship {
            id: "10".into(),
            from: BIG_ID.into(),
            to: "2".into(),
            rel_type: "LIVES_IN".into(),
            caption: "LIVES_IN".into(),
            width: 2.5,
        }]
    }

    fn selection() -> Selection {
        Selection {
            nodes: vec![BIG_ID.into()],
            relationships: vec!["10".into()],
        }
    }

    fn command(req_id: Option<u64>, body: ToPage) -> Command {
        Command { req_id, body }
    }

    /// Every command, each with a request id but the last.
    pub fn to_page() -> Vec<Command> {
        let bodies = vec![
            ToPage::SetGraph {
                layout: Layout::default(),
                positions: positions(),
                nodes: nodes(),
                relationships: relationships(),
                selection: selection(),
            },
            ToPage::Add {
                nodes: nodes(),
                relationships: relationships(),
            },
            ToPage::Update {
                nodes: nodes(),
                relationships: vec![],
            },
            ToPage::Remove {
                nodes: vec!["2".into()],
                relationships: vec!["10".into()],
            },
            ToPage::SetSelection {
                selection: selection(),
            },
            ToPage::SetStyle {
                style: GraphStyle::default(),
            },
            ToPage::SetLayout {
                layout: Layout::Hierarchical,
            },
            ToPage::Relayout,
            ToPage::Fit { nodes: vec![] },
            ToPage::Zoom { scale: 1.5 },
            ToPage::ZoomBy { factor: 1.25 },
            ToPage::SetViewport {
                zoom: 2.5,
                pan_x: -120.5,
                pan_y: 48.,
            },
            ToPage::Focus { node: "2".into() },
            ToPage::SetMode { mode: Mode::Draw },
            ToPage::SetTheme {
                // Placeholders: the app fills these from its theme tokens.
                theme: ThemeColours {
                    appearance: Appearance::Dark,
                    canvas: "var(--deep)".into(),
                    text: "var(--text)".into(),
                    muted: "var(--muted)".into(),
                    select: "var(--select)".into(),
                    select_halo: "var(--select-halo)".into(),
                    label_fills: vec!["var(--c1)".into(), "var(--c-other)".into()],
                    amount_fills: vec!["var(--h1)".into(), "var(--h4)".into()],
                },
            },
            ToPage::SetPopup {
                popup: Some(Popup {
                    id: 7,
                    at: Point { x: 12., y: 36. },
                    kind: PopupKind::Editor,
                    title: "Edit property".into(),
                    items: vec![PopupItem {
                        action: "stage".into(),
                        label: "Stage".into(),
                        enabled: true,
                    }],
                    fields: vec![PopupField {
                        label: "Name".into(),
                        value: "Ada".into(),
                    }],
                }),
            },
            ToPage::SelftestClick { node: "2".into() },
            ToPage::SelftestDrag,
            ToPage::SelftestReload,
            ToPage::SelftestThrow { asynchronous: true },
            ToPage::OfflineReport,
            ToPage::KeyProbe {
                field: true,
                prevent_default: false,
            },
            ToPage::KeyReport,
            ToPage::EditField {
                field: 1,
                edit: FieldEdit::Paste,
                text: Some("Identifier".into()),
            },
        ];
        let last = bodies.len();
        bodies
            .into_iter()
            .enumerate()
            .map(|(i, body)| command((i + 1 < last).then_some(i as u64 + 1), body))
            .collect()
    }

    /// Every page message.
    pub fn from_page() -> Vec<FromPage> {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        vec![
            FromPage::Ready {
                version: BRIDGE_VERSION,
                width: 800.,
                height: 600.,
                webgl2: true,
                href: "relatitor://localhost/index.html".into(),
            },
            FromPage::Rendered {
                node_count: 500,
                relationship_count: 1000,
                non_blank: true,
                colours: 40,
                why: "layoutDone".into(),
            },
            FromPage::NodeClick {
                id: BIG_ID.into(),
                modifiers: shift,
                trusted: true,
            },
            FromPage::NodeDoubleClick {
                at: Some(Point { x: 200., y: 160. }),
                id: "2".into(),
                modifiers: Modifiers::default(),
            },
            FromPage::RelationshipClick {
                id: "10".into(),
                modifiers: Modifiers::default(),
            },
            FromPage::CanvasClick {
                modifiers: Modifiers::default(),
            },
            FromPage::CanvasDoubleClick {
                at: Point { x: 123., y: 45. },
                position: Point { x: -23., y: 57. },
            },
            FromPage::Hover {
                target: Some(Target::Relationship { id: "10".into() }),
                at: Some(Point { x: 140., y: 96.5 }),
            },
            FromPage::SelectionChanged {
                selection: selection(),
                source: SelectionSource::Box,
            },
            FromPage::NodesMoved {
                positions: vec![NodePosition {
                    id: "2".into(),
                    x: 1.5,
                    y: -2.,
                }],
                trusted: true,
            },
            FromPage::DrawEnded {
                from: "2".into(),
                to: None,
                at: Some(Point { x: 100., y: 40. }),
            },
            FromPage::ContextMenu {
                position: Some(Point { x: 20., y: 10. }),
                at: Point { x: 320., y: 200. },
                target: Some(Target::Node { id: "2".into() }),
            },
            FromPage::PopupResult {
                id: 7,
                action: Some("stage".into()),
                values: vec!["Renée".into()],
            },
            FromPage::UnhandledKey {
                key: "Delete".into(),
                code: "Delete".into(),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            FromPage::Error {
                message: "receive(fit): boom".into(),
            },
            FromPage::Resized {
                width: 640.,
                height: 480.,
            },
            FromPage::Viewport {
                set_graph: 1,
                zoom: 0.75,
                pan_x: 12.25,
                pan_y: -30.,
            },
            FromPage::LayoutPositions {
                set_graph: 1,
                positions: positions(),
            },
            FromPage::Ack {
                cmd: "setSelection".into(),
                req_id: Some(5),
                ok: true,
                detail: json!({ "nodes": [BIG_ID], "relationships": ["10"] }),
            },
            FromPage::Resources {
                origin: "relatitor://localhost/index.html".into(),
                names: vec![],
            },
            FromPage::FieldFocus { field: Some(1) },
        ]
    }

    /// The samples file: the version and every message in both directions.
    pub fn json() -> String {
        let doc = json!({
            "version": BRIDGE_VERSION,
            "toPage": to_page(),
            "fromPage": from_page(),
        });
        let mut text = serde_json::to_string_pretty(&doc).expect("the samples serialize");
        text.push('\n');
        text
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn every_command_has_a_sample_and_names_itself_as_it_serializes() {
        let samples = samples::to_page();
        let names: Vec<&str> = samples.iter().map(|c| c.body.name()).collect();
        assert_eq!(names, ToPage::KINDS);
        for cmd in &samples {
            assert_eq!(serde_json::to_value(cmd).unwrap()["cmd"], cmd.body.name());
        }
    }

    #[test]
    fn exactly_the_self_test_and_key_probe_commands_are_debug_only() {
        let debug: Vec<&str> = samples::to_page()
            .iter()
            .filter(|c| c.body.is_debug_only())
            .map(|c| c.body.name())
            .collect();
        assert_eq!(
            debug,
            [
                "selftestClick",
                "selftestDrag",
                "selftestReload",
                "selftestThrow",
                "offlineReport",
                "keyProbe",
                "keyReport",
            ]
        );
    }

    #[test]
    fn every_page_message_has_a_sample_and_names_itself_as_it_serializes() {
        let samples = samples::from_page();
        let names: Vec<&str> = samples.iter().map(FromPage::name).collect();
        assert_eq!(names, FromPage::KINDS);
        for msg in &samples {
            assert_eq!(serde_json::to_value(msg).unwrap()["t"], msg.name());
        }
    }

    #[test]
    fn every_command_round_trips() {
        for cmd in samples::to_page() {
            let text = serde_json::to_string(&cmd).unwrap();
            let back: Command = serde_json::from_str(&text).unwrap();
            assert_eq!(back, cmd, "{text}");
        }
    }

    #[test]
    fn every_page_message_round_trips() {
        for msg in samples::from_page() {
            let text = serde_json::to_string(&msg).unwrap();
            let back: FromPage = serde_json::from_str(&text).unwrap();
            assert_eq!(back, msg, "{text}");
        }
    }

    #[test]
    fn commands_have_the_shape_the_page_reads() {
        let fit = Command {
            req_id: Some(7),
            body: ToPage::Fit { nodes: vec![] },
        };
        assert_eq!(
            serde_json::to_value(&fit).unwrap(),
            json!({ "cmd": "fit", "reqId": 7, "nodes": [] })
        );
        let report = Command {
            req_id: None,
            body: ToPage::OfflineReport,
        };
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            json!({ "cmd": "offlineReport", "reqId": null })
        );
        let mode = serde_json::to_value(Command {
            req_id: None,
            body: ToPage::SetMode { mode: Mode::Select },
        })
        .unwrap();
        assert_eq!(mode["mode"], "select");
        let layout = serde_json::to_value(Command {
            req_id: None,
            body: ToPage::SetLayout {
                layout: Layout::ForceDirected,
            },
        })
        .unwrap();
        assert_eq!(layout["layout"], "forceDirected");
    }

    #[test]
    fn elements_serialize_in_camel_case_with_string_ids() {
        let cmd = serde_json::to_value(&samples::to_page()[0]).unwrap();
        let node = &cmd["nodes"][0];
        assert_eq!(node["id"], "9007199254740993");
        assert!(node["pinned"].is_null());
        assert_eq!(cmd["nodes"][1]["pinned"], json!({ "x": 12.5, "y": -3.0 }));
        assert_eq!(cmd["relationships"][0]["type"], "LIVES_IN");
        assert_eq!(cmd["selection"]["relationships"], json!(["10"]));
        let theme = serde_json::to_value(&samples::to_page()[14]).unwrap();
        assert!(theme["theme"]["selectHalo"].is_string());
        assert!(theme["theme"]["labelFills"].is_array());
        assert!(theme["theme"]["amountFills"].is_array());
        assert_eq!(theme["theme"]["appearance"], "dark");
        assert!(node["amount"].is_null());
        assert_eq!(cmd["nodes"][1]["amount"], 3);
        assert_eq!(cmd["relationships"][0]["width"], 2.5);
    }

    #[test]
    fn page_messages_parse_from_what_the_page_writes() {
        let ready: FromPage = serde_json::from_str(
            r#"{"t":"ready","version":3,"width":800,"height":600,"webgl2":true,"href":"relatitor://localhost/index.html"}"#,
        )
        .unwrap();
        assert!(matches!(ready, FromPage::Ready { version: 3, .. }));

        // JSON.stringify leaves out undefined fields; an absent optional is none.
        let draw: FromPage = serde_json::from_str(r#"{"t":"drawEnded","from":"1"}"#).unwrap();
        assert_eq!(
            draw,
            FromPage::DrawEnded {
                from: "1".into(),
                to: None,
                at: None
            }
        );
        let hover: FromPage =
            serde_json::from_str(r#"{"t":"hover","target":null,"at":null}"#).unwrap();
        assert_eq!(
            hover,
            FromPage::Hover {
                target: None,
                at: None
            }
        );
        let hover: FromPage = serde_json::from_str(
            r#"{"t":"hover","target":{"kind":"node","id":"4"},"at":{"x":12,"y":30.5}}"#,
        )
        .unwrap();
        assert_eq!(
            hover,
            FromPage::Hover {
                target: Some(Target::Node { id: "4".into() }),
                at: Some(Point { x: 12., y: 30.5 })
            }
        );
        let ack: FromPage =
            serde_json::from_str(r#"{"t":"ack","cmd":"fit","reqId":3,"ok":true,"detail":null}"#)
                .unwrap();
        assert_eq!(
            ack,
            FromPage::Ack {
                cmd: "fit".into(),
                req_id: Some(3),
                ok: true,
                detail: Value::Null
            }
        );
    }

    #[test]
    fn unknown_or_malformed_page_messages_are_refused() {
        for bad in [
            r#"{"t":"teleport"}"#,
            r#"{"width":1}"#,
            r#"{"t":"nodeClick","id":7,"modifiers":{"shift":false,"ctrl":false,"alt":false,"meta":false},"trusted":true}"#,
            r#"{"t":"selectionChanged","selection":{"nodes":[],"relationships":[]},"source":"lasso"}"#,
        ] {
            assert!(serde_json::from_str::<FromPage>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn command_shortcuts_hold_command_or_control() {
        let plain = Modifiers::default();
        assert!(!plain.is_command());
        let shift = Modifiers {
            shift: true,
            ..plain
        };
        let alt = Modifiers { alt: true, ..plain };
        assert!(!shift.is_command());
        assert!(!alt.is_command());
        let cmd = Modifiers {
            meta: true,
            ..plain
        };
        let ctrl_shift = Modifiers {
            ctrl: true,
            shift: true,
            ..plain
        };
        assert!(cmd.is_command());
        assert!(ctrl_shift.is_command());
    }

    #[test]
    fn an_unhandled_key_reads_as_the_page_writes_it() {
        let msg: FromPage = serde_json::from_str(
            r#"{"t":"unhandledKey","key":"Backspace","code":"Backspace","modifiers":{"shift":false,"ctrl":false,"alt":false,"meta":false},"repeat":false}"#,
        )
        .unwrap();
        let FromPage::UnhandledKey { key, modifiers, .. } = msg else {
            panic!("an unhandled key");
        };
        assert_eq!(key, "Backspace");
        assert!(!modifiers.is_command());
        let probe = serde_json::to_value(Command {
            req_id: Some(1),
            body: ToPage::KeyProbe {
                field: false,
                prevent_default: true,
            },
        })
        .unwrap();
        assert_eq!(
            probe,
            json!({ "cmd": "keyProbe", "reqId": 1, "field": false, "preventDefault": true })
        );
    }

    #[test]
    fn viewports_travel_with_camel_case_pans() {
        let set = serde_json::to_value(Command {
            req_id: Some(4),
            body: ToPage::SetViewport {
                zoom: 2.5,
                pan_x: -1.5,
                pan_y: 3.,
            },
        })
        .unwrap();
        assert_eq!(
            set,
            json!({ "cmd": "setViewport", "reqId": 4, "zoom": 2.5, "panX": -1.5, "panY": 3.0 })
        );
        assert!(
            !ToPage::SetViewport {
                zoom: 1.,
                pan_x: 0.,
                pan_y: 0.
            }
            .is_debug_only()
        );
        let report: FromPage = serde_json::from_str(
            r#"{"t":"viewport","setGraph":1,"zoom":0.5,"panX":10,"panY":-2.25}"#,
        )
        .unwrap();
        assert_eq!(
            report,
            FromPage::Viewport {
                set_graph: 1,
                zoom: 0.5,
                pan_x: 10.,
                pan_y: -2.25
            }
        );
    }

    #[test]
    fn the_kind_lists_have_no_repeats() {
        let to: BTreeSet<&str> = ToPage::KINDS.into_iter().collect();
        assert_eq!(to.len(), ToPage::KINDS.len());
        let from: BTreeSet<&str> = FromPage::KINDS.into_iter().collect();
        assert_eq!(from.len(), FromPage::KINDS.len());
    }

    #[test]
    fn the_samples_file_carries_the_version_and_both_directions() {
        let doc: Value = serde_json::from_str(&samples::json()).unwrap();
        assert_eq!(doc["version"], BRIDGE_VERSION);
        assert_eq!(doc["toPage"].as_array().unwrap().len(), ToPage::KINDS.len());
        assert_eq!(
            doc["fromPage"].as_array().unwrap().len(),
            FromPage::KINDS.len()
        );
    }

    #[test]
    fn a_focus_travels_with_its_node_id_and_round_trips() {
        let focus = Command {
            req_id: Some(9),
            body: ToPage::Focus {
                node: "9007199254740993".into(),
            },
        };
        let value = serde_json::to_value(&focus).unwrap();
        assert_eq!(
            value,
            json!({ "cmd": "focus", "reqId": 9, "node": "9007199254740993" })
        );
        let back: Command = serde_json::from_value(value).unwrap();
        assert_eq!(back, focus);
        assert_eq!(focus.body.name(), "focus");
        assert!(!focus.body.is_debug_only());
    }
}

#[cfg(test)]
mod popup_tests {
    use super::*;

    #[test]
    fn only_typed_answers_to_current_enabled_items_are_accepted() {
        let at = Point { x: 45., y: 50. };
        let target = Target::Node { id: "98".into() };
        let mut menu = Popup::graph_menu(23, at, Some(&target), true, false);
        assert!(menu.accepts(23, "graph.expand", &[]));
        assert!(!menu.accepts(22, "graph.expand", &[]));
        assert!(!menu.accepts(23, "graph.expand", &["extra".into()]));
        assert!(!menu.accepts(23, "edit.bulk_selection", &[]));
        menu.items[1].enabled = false;
        assert!(!menu.accepts(23, "graph.expand", &[]));
        let canvas = Popup::graph_menu(24, at, None, false, true);
        assert!(canvas.accepts(24, "graph.fit", &[]));
        assert!(!canvas.accepts(24, "graph.reset_view", &[]));
        let edge = Target::Relationship { id: "10".into() };
        let rel = Popup::graph_menu(25, at, Some(&edge), true, true);
        assert!(!rel.accepts(25, "graph.expand", &[]));
        assert!(rel.accepts(25, "edit.bulk_selection", &[]));
        assert_eq!(
            serde_json::from_str::<Popup>(&serde_json::to_string(&rel).unwrap()).unwrap(),
            rel
        );
    }
}
