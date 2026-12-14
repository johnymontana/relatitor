//! The graph surface: NVL drawing the graph in a web view inside the GPUI window
//! (ADR-0008).
//!
//! [`GraphSurface`] is a GPUI view. Put its entity where the graph goes; it fills its
//! parent and the web view follows that slot, including during a live resize. When the
//! surface is not rendered, as when its tab is not shown, GPUI hides the web view.
//!
//! Rust owns the graph and the page is a view (ADR-0009). The surface holds a
//! [`GraphModel`] from the core; every change goes to the model first and reaches the
//! page as a typed command over the [`bridge`]. Commands sent before the page reports
//! ready wait in a queue. When the page reloads and reports ready again, the surface
//! sends the theme, the style and a full snapshot of the graph and its selection, so
//! nothing is lost. Page events other than private field replies are emitted as GPUI events so the owner can
//! react to clicks, drags and errors; a page error never takes the app down.
//!
//! Keyboard (ADR-0010, [`keys`]): a click on the graph gives the page the keyboard.
//! While it has it, no plain key reaches a GPUI binding, and command shortcuts do.
//! A plain key the page does not use comes to the owner as
//! [`FromPage::UnhandledKey`].
//!
//! Drops: a folder or file dropped on the web view is caught by wry's native drag and
//! drop handler, which blocks WebKit's default (navigating to the file), and comes to
//! the owner as [`DroppedPaths`]. The page also refuses `dragover` and `drop`.
//!
//! Hosts: macOS attaches a WKWebView through a GPUI NativeView. Windows
//! (WebView2) and Linux (WebKitGTK on X11 or XWayland) use a child window,
//! placed by the slot's canvas and hidden by GraphSurface::not_drawn.
//! Linux routes native keys in linux/keyboard.rs. The key probes are macOS only.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

mod drag;
pub use drag::DroppedPaths;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
use drag::FileDrag;
pub mod bridge;
mod child_frame;
pub mod keys;
pub mod origin;
pub mod page;
pub mod preflight;
pub mod probe;

#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod assets;
#[cfg(any(target_os = "windows", target_os = "linux"))]
mod child_host;
#[cfg(target_os = "macos")]
mod field;
#[cfg(target_os = "macos")]
mod host;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod selftest;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod web_view;

use gpui::{Context, EventEmitter, IntoElement, Render, Window, div, prelude::*};
use relatitor_core::graph::bridge::{GraphStyle, Layout, Mode, ThemeColours};
use relatitor_core::graph::{
    GraphModel, GraphNode, GraphRelationship, ModelError, NodePosition, Selection,
};
use relatitor_core::shell::Viewport;
use serde_json::json;

use crate::theme::{ActiveTheme, Appearance, Theme, ThemeState};
use bridge::{BRIDGE_VERSION, Command, FromPage, Link, ToPage};

/// What the page is told about the run before it loads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceOptions {
    /// The page checks every message it sends against the schema, for the self-test.
    pub selftest: bool,
    /// Self-test only: the page drops one acknowledgement, so the watchdog must fire.
    pub sabotage: bool,
    /// The key probe (`--key-probe`): the page shows a log of the keys it sees.
    pub key_probe: bool,
}

/// A plain key the page left while it had the keyboard, which GPUI kept from its
/// bindings (ADR-0010). Emitted for logs and probes; to act on such a key, use
/// [`FromPage::UnhandledKey`], which says what the page made of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockedKey(pub String);

#[cfg(any(target_os = "macos", target_os = "linux"))]
/// The web view's frame as the host reports it, in window-relative logical pixels with
/// a top-left origin, and whether it is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub visible: bool,
}

/// The options of the self-test, `relatitor --selftest` (see [`selftest`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfTestOptions {
    /// The page drops one acknowledgement, so the run must time out (exit 2).
    pub sabotage: bool,
    /// Accept the `setNodePositions` fallback in the drag stage instead of failing.
    pub allow_drag_fallback: bool,
    /// How long the whole run may take.
    pub timeout: std::time::Duration,
}

impl Default for SelfTestOptions {
    fn default() -> Self {
        Self {
            sabotage: false,
            allow_drag_fallback: false,
            timeout: std::time::Duration::from_secs(60),
        }
    }
}

impl SelfTestOptions {
    /// Command-line help for the self-test flags.
    pub const USAGE: &str = "  --selftest              run the graph surface self-test and exit (macOS or Linux, needs a GUI session)
  --selftest-timeout N    fail the self-test after N seconds (default 60)
  --selftest-sabotage     drop one page acknowledgement; the self-test must time out (exit 2)
  --selftest-allow-drag-fallback
                          accept the API fallback when the real drag handler does not fire";

    /// Reads one `--selftest...` flag, taking its value from `rest` if it has one.
    pub fn parse_flag(
        &mut self,
        flag: &str,
        rest: &mut impl Iterator<Item = String>,
    ) -> Result<(), String> {
        match flag {
            "--selftest" => {}
            "--selftest-sabotage" => self.sabotage = true,
            "--selftest-allow-drag-fallback" => self.allow_drag_fallback = true,
            "--selftest-timeout" => {
                let value = rest
                    .next()
                    .ok_or("--selftest-timeout needs a number of seconds")?;
                let seconds: u64 = value.parse().map_err(|_| {
                    format!("--selftest-timeout: {value:?} is not a number of seconds")
                })?;
                self.timeout = std::time::Duration::from_secs(seconds);
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
        Ok(())
    }
}

/// Runs the self-test. It opens its own window and ends the process.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn run_selftest(options: SelfTestOptions, cx: &mut gpui::App) {
    selftest::open_window(options, cx);
}

/// Explain why the self-test is unavailable.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn run_selftest(_: SelfTestOptions, _: &mut gpui::App) {
    println!("SELFTEST FAIL {}", SELFTEST_UNSUPPORTED);
    std::process::exit(1);
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
const SELFTEST_UNSUPPORTED: &str = if cfg!(target_os = "windows") {
    "the Windows self-test input path is issue #329"
} else {
    "the graph surface is not hosted on this platform yet (ADR-0008)"
};

/// The script that runs in the page before anything else, on every load: the run
/// options, the bridge version and the theme, the theme's canvas and text colours as
/// CSS variables so the first paint is already in the right theme, and a stand-in
/// bridge that keeps any command delivered before the page's own bridge exists.
fn init_script(options: SurfaceOptions, theme: &ThemeColours) -> String {
    let config = json!({
        "selftest": options.selftest,
        "sabotage": options.sabotage,
        "cpuLayout": cfg!(target_os = "linux"),
        "keyProbe": options.key_probe,
        "hostFieldEdits": cfg!(target_os = "macos"),
        "localFieldHistory": cfg!(target_os = "linux"),
        "version": BRIDGE_VERSION,
        "theme": theme,
    });
    format!(
        "window.__RELATITOR = {config};\n\
         (() => {{ const t = window.__RELATITOR.theme, s = document.documentElement.style;\n\
         s.setProperty('--canvas', t.canvas); s.setProperty('--text', t.text); }})();\n\
         window.nvlBridge = {{ early: [], receive(m) {{ this.early.push(m); }} }};"
    )
}

/// Whether a run with `options` may send `cmd`: every command in the self-test or the
/// key probe, and none of the debug commands in any other run.
fn allowed(options: SurfaceOptions, cmd: &ToPage) -> bool {
    !cmd.is_debug_only() || options.selftest || options.key_probe
}

/// The graph surface. See the module documentation.
pub struct GraphSurface {
    #[cfg(target_os = "macos")]
    host: Option<host::NativeHost>,
    #[cfg(target_os = "macos")]
    field: field::Field,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    file_hover: bool,
    /// Shared with the slot's canvas, which places the child window after each paint.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    host: Option<std::rc::Rc<child_host::ChildHost>>,
    /// Why the web view could not be created, shown in its place.
    error: Option<String>,
    model: GraphModel,
    style: GraphStyle,
    layout: Layout,
    mode: Mode,
    theme: ThemeColours,
    link: Link,
    /// Request id of the latest graph delivered to the page.
    graph_request: u64,
    /// What the run told the page; it also decides whether debug commands go out.
    options: SurfaceOptions,
    /// The last error the page reported, or that delivering a command met.
    last_error: Option<String>,
    /// The slot's bounds, recorded each frame, in window-relative logical pixels.
    slot: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The page's graph container size, in CSS pixels, as last reported.
    page_size: Option<(f64, f64)>,
    /// The appearance the page was last given.
    page_appearance: Appearance,
    _pump: Option<gpui::Task<()>>,
    /// Turns drops on the web view into [`DroppedPaths`] events.
    _drop_pump: Option<gpui::Task<()>>,
    /// Keeps plain keys from GPUI's bindings while the page has the keyboard.
    _key_guard: Option<gpui::Subscription>,
    _theme: gpui::Subscription,
}

impl EventEmitter<FromPage> for GraphSurface {}
impl EventEmitter<BlockedKey> for GraphSurface {}
impl EventEmitter<DroppedPaths> for GraphSurface {}

// The surface's whole API is built here; the main window and the self-test use part of
// it until the query workspace and editing use the rest.
#[allow(dead_code)]
impl GraphSurface {
    /// Creates the surface showing `model`, in the current theme.
    pub fn new(
        options: SurfaceOptions,
        model: GraphModel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let theme = cx.theme().clone();
        let colours = page::theme_colours(&theme);
        let script = init_script(options, &colours);
        let _theme = cx.observe_global::<ThemeState>(|this, cx| {
            let theme = cx.theme().clone();
            if theme.appearance != this.page_appearance {
                this.show_theme(&theme, cx);
            }
        });

        let mut surface = Self {
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            host: None,
            #[cfg(target_os = "macos")]
            field: field::Field::default(),
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            file_hover: false,
            error: None,
            model,
            style: GraphStyle::default(),
            layout: Layout::default(),
            mode: Mode::default(),
            theme: colours,
            link: Link::new(),
            graph_request: 0,
            options,
            last_error: None,
            slot: Default::default(),
            page_size: None,
            page_appearance: theme.appearance,
            _pump: None,
            _drop_pump: None,
            _key_guard: None,
            _theme,
        };
        // The first command the page gets is the graph.
        surface.send(surface.model.snapshot());
        surface.create_host(&script, &theme, window, cx);
        surface
    }

    #[cfg(target_os = "macos")]
    fn create_host(
        &mut self,
        script: &str,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (tx, rx) = futures::channel::mpsc::unbounded::<String>();
        let (drops_tx, drops) = futures::channel::mpsc::unbounded();
        match host::NativeHost::new(script, page::rgba8(theme.deep), tx, drops_tx, window, cx) {
            Ok(host) => {
                use gpui::Focusable as _;

                host.set_background(theme.deep, cx);
                let this = cx.entity().downgrade();
                self._key_guard = Some(keys::guard(
                    host.view().focus_handle(cx),
                    move |keystroke, _, cx| {
                        let key = BlockedKey(keys::name(keystroke));
                        this.update(cx, |_, cx| cx.emit(key)).ok();
                    },
                    cx,
                ));
                self.host = Some(host);
                self.start_pumps(rx, drops, cx);
            }
            Err(err) => {
                log::error!("graph surface: {err}");
                self.error = Some(err);
            }
        }
    }

    /// The Windows and Linux hosts: a child window with the same bridge, drops and
    /// page as macOS. Windows keyboard scoping remains open (#329).
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn create_host(
        &mut self,
        script: &str,
        theme: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (tx, rx) = futures::channel::mpsc::unbounded::<String>();
        let (drops_tx, drops) = futures::channel::mpsc::unbounded();
        match child_host::ChildHost::new(
            script,
            page::rgba8(theme.deep),
            tx,
            drops_tx,
            window,
            #[cfg(target_os = "linux")]
            cx,
        ) {
            Ok(host) => {
                self.host = Some(std::rc::Rc::new(host));
                self.start_pumps(rx, drops, cx);
            }
            Err(err) => {
                log::error!("graph surface: {err}");
                self.error = Some(err);
            }
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    fn create_host(&mut self, _: &str, _: &Theme, _: &mut Window, _: &mut Context<Self>) {}

    /// Turns page messages into [`Self::on_message`] calls and drops on the web view
    /// into [`DroppedPaths`] events, until the surface is dropped.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    fn start_pumps(
        &mut self,
        mut rx: futures::channel::mpsc::UnboundedReceiver<String>,
        mut drops: futures::channel::mpsc::UnboundedReceiver<FileDrag>,
        cx: &mut Context<Self>,
    ) {
        use futures::StreamExt as _;

        self._pump = Some(cx.spawn(async move |this, cx| {
            while let Some(raw) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.on_message(&raw, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
        self._drop_pump = Some(cx.spawn(async move |this, cx| {
            while let Some(drag) = drops.next().await {
                if this.update(cx, |this, cx| this.on_drag(drag, cx)).is_err() {
                    break;
                }
            }
        }));
    }

    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    fn on_drag(&mut self, drag: FileDrag, cx: &mut Context<Self>) {
        let before = self.file_hover;
        let drop = drag.apply(&mut self.file_hover);
        if before != self.file_hover {
            cx.notify();
        }
        if let Some(event) = drop {
            cx.emit(event);
        }
    }

    /// The shell drew a frame without this surface, as when its tab or its database
    /// is not showing. On Windows and Linux this hides the child window, which nothing else
    /// would; on macOS GPUI has hidden the `NativeView` already, so nothing changes.
    pub fn not_drawn(&self) {
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if let Some(host) = &self.host {
            host.hide();
        }
    }

    /// Sends a command, or queues it until the page is ready. Returns the request id
    /// the page acknowledges it with.
    ///
    /// A debug command ([`ToPage::is_debug_only`]) goes out only in the self-test or
    /// the key probe. In any other run it is logged and dropped, and the returned id
    /// is 0, which no acknowledgement carries.
    pub fn send(&mut self, body: ToPage) -> u64 {
        if !allowed(self.options, &body) {
            log::warn!(
                "graph surface: dropped {}, a debug command, outside the self-test and the key probe",
                body.name()
            );
            return 0;
        }
        if matches!(body, ToPage::SelftestReload) {
            // Deliver the reload, then hold everything until the page is back.
            let (req_id, now) = self.link.send(body);
            if let Some(cmd) = now {
                self.deliver(&cmd);
            }
            self.link.reloading();
            return req_id;
        }
        let (req_id, now) = self.link.send(body);
        if let Some(cmd) = now {
            self.deliver(&cmd);
        }
        req_id
    }

    /// Runs a command's script in the page.
    fn deliver(&mut self, cmd: &Command) {
        #[cfg(target_os = "linux")]
        if let Some(host) = &self.host
            && let ToPage::SetPopup { popup: Some(popup) } = &cmd.body
            && popup.kind != relatitor_core::graph::bridge::PopupKind::Tooltip
        {
            host.keyboard.take();
        }
        if let ToPage::SetGraph { .. } = &cmd.body {
            self.graph_request = cmd.req_id.expect("the link numbers every command");
        }
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        if let Some(host) = &self.host
            && let Err(err) = host.post(&bridge::script(cmd))
        {
            let message = format!("could not send {}: {err}", cmd.body.name());
            log::warn!("graph surface: {message}");
            self.last_error = Some(message);
        }
    }

    /// The last graph delivered, including the snapshot sent at page ready.
    pub fn graph_request(&self) -> u64 {
        self.graph_request
    }

    /// Replaces the graph with a tab's model and, on return, its settled layout.
    pub fn set_graph(
        &mut self,
        model: GraphModel,
        layout: Layout,
        positions: Vec<NodePosition>,
    ) -> u64 {
        self.model = model;
        self.layout = layout;
        self.send(self.model.snapshot_with_layout(layout, positions))
    }

    /// Adds nodes and relationships, replacing any with the same id.
    pub fn add(
        &mut self,
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
    ) -> Result<u64, ModelError> {
        let cmd = self.model.add(nodes, relationships)?;
        Ok(self.send(cmd))
    }

    /// Restyles nodes and relationships the graph already holds.
    pub fn update(
        &mut self,
        nodes: Vec<GraphNode>,
        relationships: Vec<GraphRelationship>,
    ) -> Result<u64, ModelError> {
        let cmd = self.model.update(nodes, relationships)?;
        Ok(self.send(cmd))
    }

    /// Removes nodes, with their relationships, and relationships.
    pub fn remove(&mut self, nodes: &[String], relationships: &[String]) -> u64 {
        let cmd = self.model.remove(nodes, relationships);
        self.send(cmd)
    }

    /// Selects exactly these elements.
    pub fn select(&mut self, selection: Selection) -> u64 {
        let cmd = self.model.select(selection);
        self.send(cmd)
    }

    pub fn set_style(&mut self, style: GraphStyle) -> u64 {
        self.style = style.clone();
        self.send(ToPage::SetStyle { style })
    }

    pub fn set_layout(&mut self, layout: Layout) -> u64 {
        self.layout = layout;
        self.send(ToPage::SetLayout { layout })
    }

    /// The layout the page was last given.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// Lets every pinned node go and runs the layout again (issue #33).
    pub fn relayout(&mut self) -> u64 {
        self.model.unpin_all();
        self.send(ToPage::Relayout)
    }

    /// What a drag on the canvas does: select, pan or draw.
    pub fn set_mode(&mut self, mode: Mode) -> u64 {
        self.mode = mode;
        self.send(ToPage::SetMode { mode })
    }

    /// Zooms to fit every node.
    pub fn fit(&mut self) -> u64 {
        self.send(ToPage::Fit { nodes: Vec::new() })
    }

    pub fn zoom(&mut self, scale: f64) -> u64 {
        self.send(ToPage::Zoom { scale })
    }

    /// Multiplies the page's current zoom by `factor`, so zooming in and out starts
    /// from wherever the user's own wheel or pinch zoom left it.
    pub fn zoom_by(&mut self, factor: f64) -> u64 {
        self.send(ToPage::ZoomBy { factor })
    }

    /// Shows `viewport` where the page would next fit the graph, or at once when no
    /// fit is waiting (issue #165). Sent after [`Self::set_graph`] to give a tab back
    /// the zoom and pan it was left with.
    pub fn set_viewport(&mut self, viewport: Viewport) -> u64 {
        self.send(ToPage::SetViewport {
            zoom: viewport.zoom,
            pan_x: viewport.pan_x,
            pan_y: viewport.pan_y,
        })
    }

    /// Centres node `node` at NVL's natural size where the page would next fit the
    /// graph, or at once when no fit is waiting (issue #436). Sent after
    /// [`Self::set_graph`] to bring a search hit into view; it replaces a viewport
    /// waiting from [`Self::set_viewport`]. The page ignores a node it does not hold.
    pub fn focus(&mut self, node: String) -> u64 {
        self.send(ToPage::Focus { node })
    }

    /// What a drag on the canvas does now.
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Recolours the page for `theme`.
    pub fn show_theme(&mut self, theme: &Theme, cx: &mut Context<Self>) -> u64 {
        self.page_appearance = theme.appearance;
        #[cfg(target_os = "macos")]
        if let Some(host) = &self.host {
            host.set_background(theme.deep, cx);
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        if let Some(host) = &self.host {
            host.set_background(page::rgba8(theme.deep));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
        self.theme = page::theme_colours(theme);
        self.send(ToPage::SetTheme {
            theme: self.theme.clone(),
        })
    }

    /// The graph Rust holds.
    pub fn model(&self) -> &GraphModel {
        &self.model
    }

    /// How many times the page has loaded.
    pub fn loads(&self) -> u32 {
        self.link.loads()
    }

    /// The last error the page reported, or that delivering a command met.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// The slot's bounds in the last frame, in window-relative logical pixels.
    pub fn slot(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.slot.get()
    }

    /// The page's graph container size in CSS pixels, as last reported.
    pub fn page_size(&self) -> Option<(f64, f64)> {
        self.page_size
    }

    /// The web view's actual frame, read back from the platform.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub fn view_frame(&self) -> Option<ViewFrame> {
        self.host.as_ref().and_then(|host| host.frame())
    }

    /// What the page has asked the app for.
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    pub fn assets(&self) -> Option<&assets::AssetLog> {
        self.host.as_ref().map(|host| host.assets())
    }

    /// The focus handle that gives the page the keyboard, as a click on the graph
    /// does. None when there is no web view.
    pub fn page_focus(&self, cx: &gpui::App) -> Option<gpui::FocusHandle> {
        #[cfg(target_os = "macos")]
        {
            use gpui::Focusable as _;
            self.host.as_ref().map(|host| host.view().focus_handle(cx))
        }
        #[cfg(target_os = "linux")]
        {
            let _ = cx;
            self.host.as_ref().map(|host| host.keyboard.focus.clone())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = cx;
            None
        }
    }

    /// Gives the page the keyboard.
    pub fn focus_page(&self, window: &mut Window, cx: &mut gpui::App) {
        if let Some(focus) = self.page_focus(cx) {
            window.focus(&focus, cx);
        }
    }

    /// Whether the page has the keyboard, by GPUI's focus. GPUI keeps the window's
    /// first responder in step with it (see `host` for the AppKit side).
    pub fn page_has_focus(&self, window: &Window, cx: &gpui::App) -> bool {
        self.page_focus(cx).is_some_and(|f| f.is_focused(window))
    }

    /// The macOS host, for the self-test and the key probe.
    #[cfg(target_os = "macos")]
    fn host(&self) -> Option<&host::NativeHost> {
        self.host.as_ref()
    }

    /// What a reloaded page needs to show what Rust holds.
    fn state(&self) -> Vec<ToPage> {
        vec![
            ToPage::SetTheme {
                theme: self.theme.clone(),
            },
            ToPage::SetStyle {
                style: self.style.clone(),
            },
            ToPage::SetMode { mode: self.mode },
            self.model.snapshot_with_layout(self.layout, Vec::new()),
        ]
    }

    fn on_message(&mut self, raw: &str, cx: &mut Context<Self>) {
        let mut msg = bridge::parse(raw);
        #[cfg(target_os = "macos")]
        if self.field_message(&msg, cx) {
            return;
        }
        match &msg {
            FromPage::Ready {
                version,
                width,
                height,
                ..
            } => {
                self.page_size = Some((*width, *height));
                let state = self.state();
                match self.link.on_ready(*version, move || state) {
                    Ok(commands) => {
                        for cmd in &commands {
                            self.deliver(cmd);
                        }
                    }
                    // Tell the owner, instead of the ready the page sent.
                    Err(message) => msg = FromPage::Error { message },
                }
            }
            FromPage::Resized { width, height } => self.page_size = Some((*width, *height)),
            FromPage::SelectionChanged { selection, .. } => {
                self.model.record_selection(selection.clone());
            }
            FromPage::NodesMoved { positions, .. } => self.model.record_moves(positions),
            FromPage::Ack {
                cmd,
                ok: false,
                detail,
                ..
            } => log::warn!("graph surface: the page refused {cmd}: {detail}"),
            _ => {}
        }
        if let FromPage::Error { message } = &msg {
            log::warn!("graph surface: page error: {message}");
            self.last_error = Some(message.clone());
        }
        cx.emit(msg);
        cx.notify();
    }
}

impl Render for GraphSurface {
    #[cfg(target_os = "macos")]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::ui::text_input;
        use relatitor_core::graph::bridge::FieldEdit;
        let Some(host) = &self.host else {
            return placeholder(
                self.error
                    .clone()
                    .unwrap_or_else(|| "The graph surface could not start.".into()),
                cx,
            )
            .into_any_element();
        };
        let slot = self.slot.clone();
        div()
            .id("graph-surface")
            .key_context(keys::PAGE_CONTEXT)
            .on_action(cx.listener(|s, _: &text_input::SelectAll, window, cx| {
                s.edit_field(FieldEdit::SelectAll, window, cx)
            }))
            .on_action(cx.listener(|s, _: &text_input::Copy, window, cx| {
                s.edit_field(FieldEdit::Copy, window, cx)
            }))
            .on_action(cx.listener(|s, _: &text_input::Cut, window, cx| {
                s.edit_field(FieldEdit::Cut, window, cx)
            }))
            .on_action(cx.listener(|s, _: &text_input::Paste, window, cx| {
                s.edit_field(FieldEdit::Paste, window, cx)
            }))
            .on_action(cx.listener(|s, _: &text_input::Undo, window, cx| {
                s.edit_field(FieldEdit::Undo, window, cx)
            }))
            .on_action(cx.listener(|s, _: &text_input::Redo, window, cx| {
                s.edit_field(FieldEdit::Redo, window, cx)
            }))
            .size_full()
            .relative()
            .child(host.view())
            .child(
                // Records the slot every frame, for the self-test's alignment check.
                gpui::canvas(move |bounds, _, _| slot.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .when(self.file_hover, |canvas| {
                        canvas.bg(crate::theme::with_alpha(cx.theme().accent, 0.12))
                    })
                    .size_full(),
            )
            .into_any_element()
    }

    /// The slot, with a canvas that places the child window on it after each paint
    /// and shows it. The shell hides it when a frame leaves the surface out
    /// ([`GraphSurface::not_drawn`]).
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(host) = self.host.clone() else {
            return placeholder(
                self.error
                    .clone()
                    .unwrap_or_else(|| "The graph surface could not start.".into()),
                cx,
            )
            .into_any_element();
        };
        let slot = self.slot.clone();
        #[cfg(target_os = "linux")]
        let input = std::rc::Rc::downgrade(&host);
        let surface = div().id("graph-surface");
        #[cfg(target_os = "linux")]
        let surface = surface.track_focus(&host.keyboard.focus);
        surface
            .key_context(keys::PAGE_CONTEXT)
            .size_full()
            .relative()
            .bg(cx.theme().deep)
            .child(
                gpui::canvas(
                    move |bounds, window, _| {
                        slot.set(Some(bounds));
                        host.painted(bounds, window.scale_factor());
                    },
                    |_, _, _window, _| {
                        #[cfg(target_os = "linux")]
                        // GPUI receives clicks outside the X child. Hand the
                        // keyboard back before the clicked control takes focus.
                        _window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, _, _| {
                            if phase == gpui::DispatchPhase::Capture
                                && let Some(host) = input.upgrade()
                            {
                                host.keyboard.release()
                            }
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = (&self.error, &self.model);
        placeholder(
            "The graph surface is not available on this platform.".into(),
            cx,
        )
    }
}

/// What the surface shows when there is no web view: a labelled, themed panel.
fn placeholder(message: String, cx: &Context<GraphSurface>) -> gpui::Div {
    let theme = cx.theme();
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p_4()
        .bg(theme.deep)
        .text_color(theme.muted)
        .child(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(flags: &[&str]) -> Result<SelfTestOptions, String> {
        let mut options = SelfTestOptions::default();
        let mut rest = flags.iter().map(|f| f.to_string());
        while let Some(flag) = rest.next() {
            options.parse_flag(&flag, &mut rest)?;
        }
        Ok(options)
    }

    #[test]
    fn selftest_flags_parse() {
        assert_eq!(parse(&["--selftest"]), Ok(SelfTestOptions::default()));
        assert_eq!(
            parse(&[
                "--selftest",
                "--selftest-sabotage",
                "--selftest-timeout",
                "8",
                "--selftest-allow-drag-fallback"
            ]),
            Ok(SelfTestOptions {
                sabotage: true,
                allow_drag_fallback: true,
                timeout: std::time::Duration::from_secs(8),
            })
        );
        assert!(parse(&["--selftest-timeout"]).is_err());
        assert!(parse(&["--selftest-timeout", "soon"]).is_err());
        assert!(parse(&["--selftest-everything"]).is_err());
    }

    #[test]
    fn the_init_script_carries_options_version_and_theme() {
        let theme = page::theme_colours(&Theme::dark());
        let script = init_script(
            SurfaceOptions {
                selftest: true,
                sabotage: false,
                key_probe: true,
            },
            &theme,
        );
        let json = script
            .strip_prefix("window.__RELATITOR = ")
            .and_then(|rest| rest.split_once(";\n"))
            .map(|(json, _)| json)
            .expect("the script starts with the config");
        let config: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(config["selftest"], true);
        assert_eq!(config["sabotage"], false);
        assert_eq!(config["keyProbe"], true);
        assert_eq!(config["hostFieldEdits"], cfg!(target_os = "macos"));
        assert_eq!(config["localFieldHistory"], cfg!(target_os = "linux"));
        assert_eq!(config["cpuLayout"], cfg!(target_os = "linux"));
        assert_eq!(config["version"], BRIDGE_VERSION);
        assert_eq!(config["theme"]["canvas"], theme.canvas);
        assert_eq!(config["theme"]["appearance"], "dark");
        assert!(
            config.get("graph").is_none(),
            "the graph comes over the bridge"
        );
        assert!(script.contains("setProperty('--canvas', t.canvas)"));
        assert!(script.contains("window.nvlBridge = { early: []"));
    }

    #[test]
    fn debug_commands_go_out_only_in_the_self_test_or_the_key_probe() {
        let production = SurfaceOptions::default();
        let selftest = SurfaceOptions {
            selftest: true,
            ..SurfaceOptions::default()
        };
        let key_probe = SurfaceOptions {
            key_probe: true,
            ..SurfaceOptions::default()
        };
        let debug = [
            ToPage::SelftestReload,
            ToPage::KeyReport,
            ToPage::KeyProbe {
                field: false,
                prevent_default: false,
            },
            ToPage::OfflineReport,
        ];
        for cmd in &debug {
            assert!(!allowed(production, cmd), "{}", cmd.name());
            assert!(allowed(selftest, cmd), "{}", cmd.name());
            assert!(allowed(key_probe, cmd), "{}", cmd.name());
        }
        let ordinary = ToPage::Fit { nodes: Vec::new() };
        for options in [production, selftest, key_probe] {
            assert!(allowed(options, &ordinary));
        }
    }
}
