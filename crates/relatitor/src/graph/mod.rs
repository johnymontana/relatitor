//! The graph surface: NVL drawing the graph in a web view inside the GPUI window
//! (ADR-0008).
//!
//! [`GraphSurface`] is a GPUI view. Put its entity where the graph goes; it fills its
//! parent and the web view follows that slot, including during a live resize. When the
//! surface is not rendered, as when its tab is not shown, GPUI hides the web view.
//!
//! Rust owns the graph and the page is a view (ADR-0009). The page gets the graph and
//! the theme before it loads, and commands over the typed [`bridge`] after it reports
//! ready; commands sent earlier wait in a queue. Every page message is re-emitted as a
//! GPUI event, so the owner can react to clicks and drags.
//!
//! Only macOS hosts the web view so far. On Windows and Linux the surface draws a
//! labelled placeholder (ADR-0008 lists those hosts as not built).

// Off macOS only the placeholder is drawn, so most of the bridge goes unused there.
// It is still compiled and unit-tested on every platform.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

pub mod bridge;
pub mod page;

#[cfg(target_os = "macos")]
mod assets;
#[cfg(target_os = "macos")]
mod host;
#[cfg(target_os = "macos")]
pub mod selftest;

use gpui::{Context, EventEmitter, IntoElement, Render, Window, div, prelude::*};
use serde_json::json;

use crate::theme::{ActiveTheme, Appearance, Theme, ThemeState};
use bridge::{FromJs, ToJs};
use page::{PageGraph, PageTheme};

/// What the page is told about the run before it loads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceOptions {
    /// The page reports extra detail for the self-test (a synthetic click after it renders).
    pub selftest: bool,
    /// Self-test only: the page drops one acknowledgement, so the watchdog must fire.
    pub sabotage: bool,
}

/// The options of the self-test, `relatitor --selftest` (see [`selftest`] on macOS).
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
            timeout: std::time::Duration::from_secs(30),
        }
    }
}

impl SelfTestOptions {
    /// Command-line help for the self-test flags.
    pub const USAGE: &str = "  --selftest              run the graph surface self-test and exit (macOS, needs a GUI session)
  --selftest-timeout N    fail the self-test after N seconds (default 30)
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
#[cfg(target_os = "macos")]
pub fn run_selftest(options: SelfTestOptions, cx: &mut gpui::App) {
    selftest::open_window(options, cx);
}

/// Runs the self-test. Only macOS hosts the graph surface so far, so it fails at once.
#[cfg(not(target_os = "macos"))]
pub fn run_selftest(_: SelfTestOptions, _: &mut gpui::App) {
    println!("SELFTEST FAIL the graph surface is hosted on macOS only so far (ADR-0008)");
    std::process::exit(1);
}

/// The script that runs in the page before anything else: the run options, the theme
/// and the graph, and the theme's canvas and text colours as CSS variables so the
/// first paint is already in the right theme.
fn init_script(options: SurfaceOptions, theme: &PageTheme, graph: &PageGraph) -> String {
    let config = json!({
        "selftest": options.selftest,
        "sabotage": options.sabotage,
        "theme": theme,
        "graph": graph.to_json(),
    });
    format!(
        "window.__RELATITOR = {config};\n\
         (() => {{ const t = window.__RELATITOR.theme, s = document.documentElement.style;\n\
         s.setProperty('--canvas', t.canvas); s.setProperty('--text', t.text); }})();"
    )
}

/// The graph surface. See the module documentation.
pub struct GraphSurface {
    #[cfg(target_os = "macos")]
    host: Option<host::NativeHost>,
    /// Why the web view could not be created, shown in its place.
    error: Option<String>,
    graph: PageGraph,
    /// The page has posted `ready`, so `window.nvlBridge` exists.
    ready: bool,
    /// Commands sent before the page was ready, in order.
    outbox: Vec<ToJs>,
    next_req: u64,
    added: u64,
    /// The slot's bounds, recorded each frame, in window-relative logical pixels.
    slot: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// The page's graph container size, in CSS pixels, as last reported.
    page_size: Option<(f64, f64)>,
    /// The appearance the page was last given.
    page_appearance: Appearance,
    _pump: Option<gpui::Task<()>>,
    _theme: gpui::Subscription,
}

impl EventEmitter<FromJs> for GraphSurface {}

impl GraphSurface {
    /// Creates the surface with the sample graph and the current theme.
    pub fn new(options: SurfaceOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = cx.theme().clone();
        let graph = PageGraph::sample();
        let page_theme = PageTheme::from_theme(&theme);
        let script = init_script(options, &page_theme, &graph);
        let _theme = cx.observe_global::<ThemeState>(|this, cx| {
            let theme = cx.theme().clone();
            if theme.appearance != this.page_appearance {
                this.show_theme(&theme, cx);
            }
        });

        let mut surface = Self {
            #[cfg(target_os = "macos")]
            host: None,
            error: None,
            graph,
            ready: false,
            outbox: Vec::new(),
            next_req: 1,
            added: 0,
            slot: Default::default(),
            page_size: None,
            page_appearance: theme.appearance,
            _pump: None,
            _theme,
        };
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
        use futures::StreamExt as _;

        let (tx, mut rx) = futures::channel::mpsc::unbounded::<String>();
        match host::NativeHost::new(script, page::rgba8(theme.deep), tx, window, cx) {
            Ok(host) => {
                host.set_background(theme.deep, cx);
                self.host = Some(host);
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
            }
            Err(err) => {
                log::error!("graph surface: {err}");
                self.error = Some(err);
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn create_host(&mut self, _: &str, _: &Theme, _: &mut Window, _: &mut Context<Self>) {}

    /// Sends a command, or queues it until the page is ready.
    pub fn send(&mut self, msg: ToJs) {
        if !self.ready {
            // Off macOS there is no page, so nothing is ever ready.
            self.outbox.push(msg);
        } else {
            #[cfg(target_os = "macos")]
            if let Some(host) = &self.host
                && let Err(err) = host.post(&msg.script())
            {
                log::warn!("graph surface: could not send {}: {err}", msg.name());
            }
        }
    }

    /// A fresh request id for a command that is acknowledged.
    pub fn next_req(&mut self) -> u64 {
        let req = self.next_req;
        self.next_req += 1;
        req
    }

    /// Adds a node, and a relationship to it from `from`, to the graph and the page.
    /// Returns the request id the page acknowledges.
    pub fn add_node_and_rel(&mut self, from: &str) -> u64 {
        self.added += 1;
        let n = self.added;
        let (node, rel) = self.graph.add_node_and_rel(
            &format!("n{n}"),
            "New",
            &format!("New {n}"),
            from,
            &format!("x{n}"),
            "LINKS_TO",
        );
        let req_id = self.next_req();
        self.send(ToJs::AddNodeAndRel { node, rel, req_id });
        req_id
    }

    /// Zooms the page to fit every node. Returns the request id.
    pub fn fit(&mut self) -> u64 {
        let req_id = self.next_req();
        self.send(ToJs::Fit { req_id });
        req_id
    }

    /// Recolours the page for `theme`. Returns the request id.
    pub fn show_theme(&mut self, theme: &Theme, cx: &mut Context<Self>) -> u64 {
        self.page_appearance = theme.appearance;
        #[cfg(target_os = "macos")]
        if let Some(host) = &self.host {
            host.set_background(theme.deep, cx);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = cx;
        let req_id = self.next_req();
        self.send(ToJs::Theme {
            theme: PageTheme::from_theme(theme),
            req_id,
        });
        req_id
    }

    /// The graph Rust holds.
    pub fn graph(&self) -> &PageGraph {
        &self.graph
    }

    /// The slot's bounds in the last frame, in window-relative logical pixels.
    pub fn slot(&self) -> Option<gpui::Bounds<gpui::Pixels>> {
        self.slot.get()
    }

    /// The page's graph container size in CSS pixels, as last reported.
    pub fn page_size(&self) -> Option<(f64, f64)> {
        self.page_size
    }

    /// The web view's actual frame, read back from AppKit.
    #[cfg(target_os = "macos")]
    pub fn view_frame(&self) -> Option<host::ViewFrame> {
        self.host.as_ref().and_then(|host| host.frame())
    }

    /// What the page has asked the app for.
    #[cfg(target_os = "macos")]
    pub fn assets(&self) -> Option<&assets::AssetLog> {
        self.host.as_ref().map(|host| host.assets())
    }

    fn on_message(&mut self, raw: &str, cx: &mut Context<Self>) {
        let msg: FromJs = match serde_json::from_str(raw) {
            Ok(msg) => msg,
            Err(err) => {
                log::warn!("graph surface: unreadable page message ({err}): {raw}");
                return;
            }
        };
        match &msg {
            FromJs::Ready { w, h, .. } => {
                self.page_size = Some((*w, *h));
                if self.ready {
                    // The page reloaded. Replaying the graph is not built yet.
                    log::warn!("graph surface: the page reported ready again");
                }
                self.ready = true;
                for queued in std::mem::take(&mut self.outbox) {
                    self.send(queued);
                }
            }
            FromJs::Resized { w, h } => self.page_size = Some((*w, *h)),
            FromJs::Ack {
                cmd,
                ok: false,
                detail,
                ..
            } => {
                log::warn!("graph surface: the page refused {cmd}: {detail}");
            }
            FromJs::Error { msg } => log::warn!("graph surface: page error: {msg}"),
            _ => {}
        }
        cx.emit(msg);
        cx.notify();
    }
}

impl Render for GraphSurface {
    #[cfg(target_os = "macos")]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
            .size_full()
            .relative()
            .child(host.view())
            .child(
                // Records the slot every frame, for the self-test's alignment check.
                gpui::canvas(move |bounds, _, _| slot.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
            .into_any_element()
    }

    #[cfg(not(target_os = "macos"))]
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let _ = (&self.error, &self.graph);
        placeholder(
            "Graph surface placeholder: the NVL web view is hosted on macOS only so far. \
             Windows and Linux hosts are not built yet (ADR-0008)."
                .into(),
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
    fn the_init_script_carries_options_theme_and_graph() {
        let theme = PageTheme::from_theme(&Theme::dark());
        let graph = PageGraph::sample();
        let script = init_script(
            SurfaceOptions {
                selftest: true,
                sabotage: false,
            },
            &theme,
            &graph,
        );
        let json = script
            .strip_prefix("window.__RELATITOR = ")
            .and_then(|rest| rest.split_once(";\n"))
            .map(|(json, _)| json)
            .expect("the script starts with the config");
        let config: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(config["selftest"], true);
        assert_eq!(config["sabotage"], false);
        assert_eq!(config["theme"]["canvas"], theme.canvas);
        assert_eq!(config["theme"]["appearance"], "dark");
        assert_eq!(
            config["graph"]["nodes"].as_array().unwrap().len(),
            graph.nodes.len()
        );
        assert!(script.contains("setProperty('--canvas', t.canvas)"));
    }
}
