//! The graph surface self-test: `relatitor --selftest`.
//!
//! A port of the spike's self-test (`spikes/nvl-gpui-desktop`), extended for the typed
//! bridge. It opens a window with a side panel and a [`GraphSurface`] holding 500
//! nodes and 1,000 relationships, drives the page through the bridge, prints one
//! `SELFTEST` line per stage and exits. It needs a GUI session: the window must be on
//! screen, so it cannot run headless or in CI.
//!
//! The stages, in order: the page is ready and draws the whole graph; Rust selects a
//! node and the page reports that selection back; a click on another node, made of
//! DOM mouse events so NVL's own handler runs, comes back as a click and a selection
//! event and updates Rust's model; a node and a relationship are added; fit; a node is
//! dragged and Rust pins it; the panel and the window are resized; the theme is
//! switched both ways; the surface is hidden and shown; the page reloads and Rust
//! sends the same graph and selection again; a deliberate error inside a command and
//! another outside any command each come back as an error message while the app
//! carries on; the page made no request outside the app; and the keyboard stages
//! (ADR-0010): with the page focused Backspace fires no GPUI action and Cmd-J does,
//! with a GPUI element focused both fire, plus findings for the open items
//! (`preventDefault`, typing and Cmd-Z, Cmd-C, Cmd-V in an in-page text field, a
//! right click). The keyboard stages post NSEvents to the app's own event queue; the
//! window must be the key window.
//!
//! Before any stage runs, a preflight ([`super::preflight`], issue #122) decides whether
//! the run can work. With the screen locked, or the session not on the console, no
//! window is drawn: the run stops at once with exit 12 and opens no window. Once the
//! window is open the app is activated and the run waits up to 3 s for the window to
//! become the key window; if it does not, it stops with exit 13. Page messages wait
//! until then. If another app takes the front during the run, the window is covered:
//! GPUI stops drawing a covered window, so the web view is never hidden, and the
//! page's animation frames stop, so the first render never reports. The run therefore
//! takes the key window back up to three times, even when the other window belongs
//! to this app. Only losses still observed by AppKit at the next poll count (#454).
//! A fourth stops the run with exit 13. The "hidden" stage looks again until the
//! web view hides, and the "shown" stage waits on the page's own report of its size
//! and visibility (the `fit` acknowledgement), not on a fixed delay.
//!
//! Exit codes:
//!
//! | Code | Meaning |
//! |---|---|
//! | 0 | `SELFTEST PASS` |
//! | 2 | timeout |
//! | 3 | an unexpected page error, including a content security policy violation |
//! | 4 | blank render |
//! | 5 | the web view is not aligned with its slot, or not hidden or shown with it |
//! | 6 | a bad acknowledgement |
//! | 7 | the offline check failed |
//! | 8 | the real drag handler did not fire |
//! | 9 | a selection did not match between Rust and the page |
//! | 10 | the reloaded page does not show what Rust holds |
//! | 11 | a keyboard stage failed |
//! | 12 | could not run: the screen is locked or the session is not on the console |
//! | 13 | could not run: the window did not become the key window after activating the app |
//!
//! The spike's inspector and draw-mode stages are not ported: the app has no inspector
//! yet, and drawing relationships belongs to editing.

use std::io::Write as _;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Entity, IntoElement, Render, Subscription, Task, TaskExt as _,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use relatitor_core::graph::{
    DEFAULT_NODE_SIZE, GraphNode, GraphRelationship, LABEL_SLOTS, Selection,
};
use serde_json::Value;

use super::bridge::{FromPage, ToPage};
use super::preflight::{self, Recovery, Verdict};
use super::{GraphSurface, SelfTestOptions as Options, SurfaceOptions, page};
use crate::theme::{ActiveTheme, Appearance, Theme};

/// Pass, and the failure codes.
pub mod exit {
    pub const PASS: i32 = 0;
    pub const TIMEOUT: i32 = 2;
    pub const PAGE_ERROR: i32 = 3;
    pub const BLANK: i32 = 4;
    pub const MISALIGNED: i32 = 5;
    pub const BAD_ACK: i32 = 6;
    pub const OFFLINE: i32 = 7;
    pub const NO_DRAG: i32 = 8;
    pub const SELECTION: i32 = 9;
    pub const RELOAD: i32 = 10;
    pub const KEYS: i32 = 11;
    /// The screen is locked or the session is not on the console: no window is drawn.
    #[allow(
        dead_code,
        reason = "the preflight's verdict returns it; named here for the table"
    )]
    pub const LOCKED: i32 = crate::graph::preflight::LOCKED;
    /// The window could not become the key window after activating the app.
    pub const NOT_KEY: i32 = crate::graph::preflight::NOT_KEY;
}

/// How long the preflight waits for the window to become the key window, and how
/// often it looks.
const KEY_WAIT: Duration = Duration::from_secs(3);
const KEY_POLL: Duration = Duration::from_millis(100);

/// How long the "shown" stage asks the page for its size before it fails, and how
/// often it asks.
const SHOWN_WAIT: Duration = Duration::from_secs(5);
const SHOWN_POLL: Duration = Duration::from_millis(250);

/// How far the web view may be from its slot, in logical pixels.
pub const TOLERANCE: f64 = 2.;

/// The size of the self-test graph.
pub const NODES: usize = 500;
pub const RELATIONSHIPS: usize = 1000;

/// The node Rust selects, and the node the synthetic click selects, by position.
const SELECTED_BY_RUST: usize = 3;
const CLICKED: usize = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Ready,
    Rendered,
    SelectFromRust,
    ClickSelect,
    AddAck,
    FitAck,
    Moved,
    PanelResize,
    WindowResize,
    ThemeOther,
    ThemeBack,
    Hidden,
    Shown,
    Reload,
    ErrorInCommand,
    ErrorOutside,
    Offline,
    Keys,
    Done,
}

/// The key context of the self-test window's root, where the probe binds Backspace:
/// a plain key bound in a context above the graph, the case ADR-0010 is about.
const ROOT_CONTEXT: &str = "SelftestRoot";

gpui::actions!(selftest_keys, [ProbeErase, ProbeShortcut, ProbeControl]);

/// What the key stages have seen on the GPUI side.
#[derive(Clone, Debug, Default)]
struct KeyCounts {
    /// `ProbeErase` (Backspace, bound in [`ROOT_CONTEXT`]) actions.
    erase: usize,
    /// `ProbeShortcut` (Cmd-J, bound with no context) actions.
    shortcut: usize,
    /// `ProbeControl` (Control-K, bound in [`ROOT_CONTEXT`]) actions. On macOS
    /// Control with a letter is a plain key, so the page keeps it (ADR-0010).
    control: usize,
    /// Plain keys the page left and the guard kept from GPUI's bindings.
    blocked: Vec<String>,
    /// `unhandledKey` messages from the page.
    unhandled: Vec<String>,
    /// `contextMenu` messages from the page.
    context_menus: usize,
    /// Keystrokes GPUI dispatched (those the guard stopped are not among them).
    gpui: Vec<String>,
}

fn st(line: impl AsRef<str>) {
    println!("SELFTEST {}", line.as_ref());
    let _ = std::io::stdout().flush();
}

fn fail(code: i32, line: impl AsRef<str>) -> ! {
    println!("SELFTEST FAIL {}", line.as_ref());
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}

/// Whether two lengths agree within [`TOLERANCE`].
pub fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= TOLERANCE
}

/// Whether the page's size and the web view's AppKit frame match the slot, and the
/// view is shown.
fn matches_slot(
    page: (f64, f64),
    frame: Option<super::host::ViewFrame>,
    slot: Bounds<gpui::Pixels>,
) -> bool {
    let (sx, sy) = (f64::from(slot.origin.x), f64::from(slot.origin.y));
    let (sw, sh) = (f64::from(slot.size.width), f64::from(slot.size.height));
    let frame_ok = frame.is_some_and(|f| {
        f.visible && near(f.x, sx) && near(f.y, sy) && near(f.w, sw) && near(f.h, sh)
    });
    near(page.0, sw) && near(page.1, sh) && frame_ok
}

/// The ids in a JSON list of strings, as the page reads them back.
fn id_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|ids| {
            ids.iter()
                .filter_map(|id| id.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Opens the self-test window. The process exits when the test ends.
pub fn open_window(options: Options, cx: &mut App) {
    let started = Instant::now();
    println!(
        "SELFTEST start sabotage={} timeout={:?}",
        options.sabotage, options.timeout
    );
    // No window is drawn while the screen is locked: stop now rather than time out.
    let session = preflight::session();
    st(format!("preflight session={}", session.name()));
    if let Verdict::Stop { code, reason } = preflight::verdict(session, None) {
        fail(code, format!("preflight: {reason}"));
    }
    let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
    let window_options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Relatitor self-test".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(window_options, move |window, cx| {
        cx.new(|cx| SelfTest::new(options, started, window, cx))
    })
    .detach_and_log_err(cx);
}

struct SelfTest {
    options: Options,
    started: Instant,
    surface: Entity<GraphSurface>,
    stage: Stage,
    panel_wide: bool,
    graph_shown: bool,
    sent_at: Option<Instant>,
    /// The page size before a resize stage changed the layout.
    resize_from: (f64, f64),
    /// The page reported the drag before acknowledging it.
    moved_seen: bool,
    recheck: Option<Task<()>>,
    /// A GPUI element that takes the keyboard in the key stages.
    probe_focus: gpui::FocusHandle,
    keys: KeyCounts,
    /// Key stages waiting for the page's answer to `keyProbe` or `keyReport`.
    waiting: Vec<(&'static str, futures::channel::oneshot::Sender<Value>)>,
    /// While waiting for the window to become key, page messages wait in `held`.
    key_ready: bool,
    held: Vec<FromPage>,
    /// How often the run has had to take the key window back.
    taken_back: u32,
    /// When the "shown" stage made the surface visible again.
    shown_at: Option<Instant>,
    _events: Subscription,
    _activation: Subscription,
    _blocked: Subscription,
    _dispatched: Subscription,
    _appearance: Subscription,
}

impl SelfTest {
    fn new(
        options: Options,
        started: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let surface_options = SurfaceOptions {
            selftest: true,
            sabotage: options.sabotage,
            key_probe: false,
        };
        let graph = page::large_graph(NODES, RELATIONSHIPS);
        let surface = cx.new(|cx| GraphSurface::new(surface_options, graph, window, cx));
        let events = cx.subscribe_in(&surface, window, |this, _, msg, window, cx| {
            this.on_message(msg, window, cx)
        });
        let blocked = cx.subscribe(&surface, |this, _, key: &super::BlockedKey, _| {
            this.keys.blocked.push(key.0.clone());
        });
        // Another app taking the front mid-run occludes the window: GPUI stops drawing
        // it and the page's animation frames stop, so stages wait on frames that never
        // come. The run takes the front back, a bounded number of times.
        let activation =
            cx.observe_window_activation(window, |this, window, cx| this.on_activation(window, cx));
        let dispatched = cx.observe_keystrokes(|this, event, _, _| {
            this.keys.gpui.push(super::keys::name(&event.keystroke));
        });
        cx.bind_keys([
            gpui::KeyBinding::new("backspace", ProbeErase, Some(ROOT_CONTEXT)),
            gpui::KeyBinding::new("cmd-j", ProbeShortcut, None),
            gpui::KeyBinding::new("ctrl-k", ProbeControl, Some(ROOT_CONTEXT)),
        ]);

        let timeout = options.timeout;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(timeout).await;
            let stage = this.read_with(cx, |this, _| this.stage).ok();
            fail(
                exit::TIMEOUT,
                format!("timeout at stage={stage:?} after {timeout:?}"),
            );
        })
        .detach();

        // Preflight: activate the app and wait for the window to become the key
        // window before the stages proceed.
        Self::take_key_window("start", window, cx);

        Self {
            options,
            started,
            surface,
            stage: Stage::Ready,
            panel_wide: false,
            graph_shown: true,
            sent_at: None,
            resize_from: (0., 0.),
            moved_seen: false,
            recheck: None,
            probe_focus: cx.focus_handle(),
            keys: KeyCounts::default(),
            waiting: Vec::new(),
            key_ready: false,
            held: Vec::new(),
            taken_back: 0,
            shown_at: None,
            _events: events,
            _activation: activation,
            _blocked: blocked,
            _dispatched: dispatched,
            _appearance: crate::theme::observe_system_appearance(window),
        }
    }

    fn ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }

    fn rtt(&mut self) -> f64 {
        self.sent_at
            .take()
            .map_or(-1., |t| t.elapsed().as_secs_f64() * 1000.)
    }

    /// The id of the node at `index` in Rust's model.
    fn node_id(&self, index: usize, cx: &App) -> String {
        self.surface.read(cx).model().nodes()[index].id.clone()
    }

    fn send(&mut self, body: ToPage, cx: &mut Context<Self>) {
        st(format!("tx {}", body.name()));
        self.sent_at = Some(Instant::now());
        self.surface.update(cx, |surface, _| surface.send(body));
    }

    /// Activates the app and waits up to [`KEY_WAIT`] for the window to become the key
    /// window. The run stops with [`exit::NOT_KEY`], or [`exit::LOCKED`] if the screen
    /// was locked meanwhile, when it does not.
    fn take_key_window(why: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        window.activate_window();
        let asked = Instant::now();
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let key = read(&this, cx, |this, cx| {
                    this.host_check(cx, |h| h.window_is_key())
                });
                if key {
                    this.update_in(cx, |this, window, cx| this.on_key(why, asked, window, cx))
                        .ok();
                    return;
                }
                if asked.elapsed() >= KEY_WAIT {
                    break;
                }
                cx.background_executor().timer(KEY_POLL).await;
            }
            let session = preflight::session();
            if let Verdict::Stop { code, reason } = preflight::verdict(session, Some(false)) {
                fail(
                    code,
                    format!(
                        "preflight ({why}, session={}, waited {KEY_WAIT:?}, {}): {reason}",
                        session.name(),
                        preflight::key_window_report()
                    ),
                );
            }
        })
        .detach();
    }

    /// The window is the key window: the stages may proceed with the page messages
    /// that came meanwhile.
    fn on_key(
        &mut self,
        why: &'static str,
        asked: Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        st(format!(
            "preflight key window ok ({why}) waited_ms={} t={}ms",
            asked.elapsed().as_millis(),
            self.ms()
        ));
        if !self.key_ready {
            self.key_ready = true;
            for msg in std::mem::take(&mut self.held) {
                self.on_message(&msg, window, cx);
            }
        }
    }

    /// During deactivation isKeyWindow can be false while NSApp.keyWindow still
    /// names the self-test window (#454). Log both sides of the transition and
    /// check again at the next poll. Further notifications belong to the same loss.
    fn on_activation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.is_window_active() || !self.key_ready || self.stage == Stage::Done {
            return;
        }
        self.key_ready = false;
        let noticed = Instant::now();
        st(format!(
            "preflight deactivated at stage={:?} ({})",
            self.stage,
            preflight::key_window_report()
        ));
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(KEY_POLL).await;
            this.update_in(cx, |this, window, cx| this.recheck_key(noticed, window, cx))
                .ok();
        })
        .detach();
    }

    fn recheck_key(&mut self, noticed: Instant, window: &mut Window, cx: &mut Context<Self>) {
        let is_key = self.host_check(cx, |h| h.window_is_key());
        let report = preflight::key_window_report();
        match preflight::recovery(is_key, self.taken_back) {
            Recovery::AlreadyKey => self.on_key("already restored", noticed, window, cx),
            Recovery::TakeBack => {
                self.taken_back += 1;
                st(format!(
                    "preflight lost key at stage={:?} ({report}), taking it back ({}/{})",
                    self.stage,
                    self.taken_back,
                    preflight::TAKE_BACKS
                ));
                Self::take_key_window("taken back", window, cx);
            }
            Recovery::Stop => fail(
                exit::NOT_KEY,
                format!(
                    "preflight: lost key again after {} take-backs at stage={:?} ({report})",
                    self.taken_back, self.stage
                ),
            ),
        }
    }

    fn on_message(&mut self, msg: &FromPage, window: &mut Window, cx: &mut Context<Self>) {
        // Until the window is the key window, page messages wait; errors do not.
        if !self.key_ready && !matches!(msg, FromPage::Error { .. }) {
            self.held.push(msg.clone());
            return;
        }
        let stage = self.stage;
        match msg {
            FromPage::Error { message } => self.on_error(message, cx),
            FromPage::Ready {
                version,
                width,
                height,
                webgl2,
                ..
            } if stage == Stage::Ready => {
                st(format!(
                    "ready version={version} webgl2={webgl2} page={width}x{height} t={}ms",
                    self.ms()
                ));
                self.stage = Stage::Rendered;
            }
            FromPage::Ready { .. } if stage == Stage::Reload => {
                let loads = self.surface.read(cx).loads();
                st(format!("rx ready again loads={loads} t={}ms", self.ms()));
            }
            FromPage::Rendered {
                node_count,
                relationship_count,
                non_blank,
                colours,
                why,
            } if stage == Stage::Rendered => {
                st(format!(
                    "rendered nodes={node_count} rels={relationship_count} nonBlank={non_blank} colours={colours} via={why} t={}ms",
                    self.ms()
                ));
                if !non_blank {
                    fail(exit::BLANK, "blank render");
                }
                let model = self.surface.read(cx).model();
                let held = (model.nodes().len(), model.relationships().len());
                if (*node_count, *relationship_count) != held || held != (NODES, RELATIONSHIPS) {
                    fail(
                        exit::BAD_ACK,
                        format!(
                            "the page drew {node_count} nodes and {relationship_count} relationships, Rust holds {held:?}"
                        ),
                    );
                }
                self.stage = Stage::SelectFromRust;
                let id = self.node_id(SELECTED_BY_RUST, cx);
                st(format!("tx setSelection node={id}"));
                self.sent_at = Some(Instant::now());
                self.surface
                    .update(cx, |surface, _| surface.select(Selection::of_nodes([id])));
            }
            FromPage::NodeClick { id, trusted, .. } if stage == Stage::ClickSelect => {
                st(format!("rx nodeClick id={id} trusted={trusted}"));
            }
            FromPage::SelectionChanged { selection, source } if stage == Stage::ClickSelect => {
                let clicked = self.node_id(CLICKED, cx);
                let held = self.surface.read(cx).model().selection().clone();
                st(format!(
                    "rx selectionChanged source={source:?} nodes={:?} rust={:?}",
                    selection.nodes, held.nodes
                ));
                if selection.nodes != [clicked.clone()] || held != Selection::of_nodes([clicked]) {
                    fail(
                        exit::SELECTION,
                        format!("the click selected {selection:?}; Rust holds {held:?}"),
                    );
                }
                self.add_node(cx);
            }
            FromPage::Ack {
                cmd, ok, detail, ..
            } => self.on_ack(cmd, *ok, detail, window, cx),
            FromPage::NodesMoved { positions, trusted } if stage == Stage::Moved => {
                let ids: Vec<&str> = positions.iter().map(|p| p.id.as_str()).collect();
                st(format!("rx nodesMoved ids={ids:?} trusted={trusted}"));
                self.moved_seen = true;
            }
            FromPage::Resized { width, height }
                if matches!(stage, Stage::PanelResize | Stage::WindowResize)
                    && (!near(*width, self.resize_from.0)
                        || !near(*height, self.resize_from.1)) =>
            {
                self.check_alignment(false, window, cx);
            }
            FromPage::Resources { origin, names } if stage == Stage::Offline => {
                self.check_offline(origin, names, window, cx)
            }
            FromPage::UnhandledKey { key, modifiers, .. } => {
                let name = if modifiers.is_command() {
                    format!("cmd-{key}")
                } else {
                    key.clone()
                };
                self.keys.unhandled.push(name);
            }
            FromPage::ContextMenu { .. } => self.keys.context_menus += 1,
            _ => {}
        }
    }

    /// Page errors fail the run, except the two the error stages cause on purpose.
    fn on_error(&mut self, message: &str, cx: &mut Context<Self>) {
        let surfaced = self.surface.read(cx).last_error().unwrap_or_default();
        match self.stage {
            Stage::ErrorInCommand if message.contains("deliberate error inside a command") => {
                st(format!(
                    "error in command surfaced: {message} (last_error={surfaced:?})"
                ));
                self.stage = Stage::ErrorOutside;
                self.send(ToPage::SelftestThrow { asynchronous: true }, cx);
            }
            Stage::ErrorOutside if message.contains("deliberate error outside any command") => {
                st(format!(
                    "error outside command surfaced: {message} (last_error={surfaced:?})"
                ));
                // The app carries on: the page still answers.
                self.stage = Stage::Offline;
                self.surface
                    .update(cx, |surface, _| surface.send(ToPage::OfflineReport));
            }
            stage => fail(
                exit::PAGE_ERROR,
                format!("js error at stage={stage:?}: {message}"),
            ),
        }
    }

    fn add_node(&mut self, cx: &mut Context<Self>) {
        let from = self.node_id(CLICKED, cx);
        let node = GraphNode {
            id: "selftest-new".into(),
            labels: vec!["New".into()],
            caption: "New".into(),
            slot: LABEL_SLOTS,
            size: DEFAULT_NODE_SIZE,
            pinned: None,
            amount: None,
        };
        let rel = GraphRelationship {
            id: "selftest-link".into(),
            from,
            to: node.id.clone(),
            rel_type: "LINKS_TO".into(),
            caption: "LINKS_TO".into(),
            width: 1.,
        };
        st("tx add");
        self.stage = Stage::AddAck;
        self.sent_at = Some(Instant::now());
        let result = self
            .surface
            .update(cx, |surface, _| surface.add(vec![node], vec![rel]));
        if let Err(err) = result {
            fail(
                exit::BAD_ACK,
                format!("the model refused the new node: {err}"),
            );
        }
    }

    fn on_ack(
        &mut self,
        cmd: &str,
        ok: bool,
        detail: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self.waiting.iter().position(|(name, _)| *name == cmd) {
            let (_, tx) = self.waiting.remove(i);
            if !ok {
                fail(exit::KEYS, format!("{cmd} ack not ok: {detail}"));
            }
            tx.send(detail.clone()).ok();
            return;
        }
        match (self.stage, cmd) {
            (Stage::SelectFromRust, "setSelection") => {
                let want = self.node_id(SELECTED_BY_RUST, cx);
                let shown = id_list(&detail["nodes"]);
                if !ok || shown != [want.clone()] {
                    fail(
                        exit::SELECTION,
                        format!("Rust selected {want}; the page shows {detail}"),
                    );
                }
                st(format!(
                    "ack setSelection ok page={shown:?} rtt_ms={:.2}",
                    self.rtt()
                ));
                self.stage = Stage::ClickSelect;
                let node = self.node_id(CLICKED, cx);
                self.send(ToPage::SelftestClick { node }, cx);
            }
            (Stage::ClickSelect, "selftestClick") => {
                if !ok {
                    fail(exit::BAD_ACK, format!("selftestClick ack not ok: {detail}"));
                }
                st(format!("ack selftestClick ok {detail}"));
            }
            (Stage::AddAck, "add") => {
                let held = self.surface.read(cx).model().nodes().len();
                if !ok || detail["nodes"] != held {
                    fail(
                        exit::BAD_ACK,
                        format!("add: the page holds {detail}, Rust holds {held} nodes"),
                    );
                }
                st(format!(
                    "ack add ok nodes={} rels={} rtt_ms={:.2}",
                    detail["nodes"],
                    detail["relationships"],
                    self.rtt()
                ));
                self.stage = Stage::FitAck;
                self.send(ToPage::Fit { nodes: vec![] }, cx);
            }
            (Stage::FitAck, "fit") => {
                if !ok {
                    fail(exit::BAD_ACK, format!("fit ack not ok: {detail}"));
                }
                st(format!("ack fit ok rtt_ms={:.2}", self.rtt()));
                self.stage = Stage::Moved;
                // Let fit's zoom animation settle before the synthetic drag.
                self.after(Duration::from_millis(700), window, cx, |this, _, cx| {
                    this.send(ToPage::SelftestDrag, cx);
                });
            }
            (Stage::Moved, "selftestDrag") => {
                let path = detail["path"].as_str().unwrap_or_default();
                st(format!("ack selftestDrag path={path}"));
                if path != "dom-events" && !self.options.allow_drag_fallback {
                    fail(
                        exit::NO_DRAG,
                        format!(
                            "drag: the real DragNodeInteraction onDragEnd did not fire (path={path}); pass --selftest-allow-drag-fallback to accept"
                        ),
                    );
                }
                let node = detail["node"].as_str().unwrap_or_default();
                let pinned = self
                    .surface
                    .read(cx)
                    .model()
                    .node(node)
                    .and_then(|n| n.pinned);
                if !self.moved_seen || pinned.is_none() {
                    fail(
                        exit::BAD_ACK,
                        format!(
                            "the drag of {node} did not reach Rust's model (pinned={pinned:?})"
                        ),
                    );
                }
                st(format!("moved node={node} pinned={pinned:?}"));
                // Change the GPUI layout: the side panel widens, the slot narrows.
                self.resize_from = self.surface.read(cx).page_size().unwrap_or_default();
                self.panel_wide = true;
                self.stage = Stage::PanelResize;
                cx.notify();
            }
            (Stage::ThemeOther | Stage::ThemeBack, "setTheme") => {
                let want = self.theme_for_stage(cx);
                let want_name = match want.appearance {
                    Appearance::Dark => "dark",
                    Appearance::Light => "light",
                };
                if !ok || detail["appearance"] != want_name {
                    fail(
                        exit::BAD_ACK,
                        format!("theme {want_name} ack not ok: {detail}"),
                    );
                }
                st(format!(
                    "ack theme {want_name} ok background={} nodeColour={} rtt_ms={:.2}",
                    detail["background"],
                    detail["nodeColour"],
                    self.rtt()
                ));
                if self.stage == Stage::ThemeOther {
                    self.stage = Stage::ThemeBack;
                    self.send_theme(cx);
                } else {
                    // Hide the surface, as switching to another tab does.
                    self.stage = Stage::Hidden;
                    self.graph_shown = false;
                    cx.notify();
                    let since = Instant::now();
                    self.after(KEY_POLL, window, cx, move |this, window, cx| {
                        this.check_hidden(since, window, cx)
                    });
                }
            }
            (Stage::Shown, "fit") => self.check_shown(ok, detail, window, cx),
            (Stage::Reload, "setGraph") => self.check_reload(ok, detail, cx),
            _ => {}
        }
    }

    /// After the reload, the page must show the graph and selection Rust holds.
    fn check_reload(&mut self, ok: bool, detail: &Value, cx: &mut Context<Self>) {
        let surface = self.surface.read(cx);
        let loads = surface.loads();
        let model = surface.model();
        let held = (model.nodes().len(), model.relationships().len());
        let selection = model.selection().clone();
        let shown = (
            detail["nodes"].as_u64().unwrap_or_default() as usize,
            detail["relationships"].as_u64().unwrap_or_default() as usize,
        );
        let shown_selection = Selection {
            nodes: id_list(&detail["selection"]["nodes"]),
            relationships: id_list(&detail["selection"]["relationships"]),
        };
        if !ok || loads < 2 || shown != held || shown_selection != selection {
            fail(
                exit::RELOAD,
                format!(
                    "after the reload (loads={loads}) the page shows {shown:?} and {shown_selection:?}; Rust holds {held:?} and {selection:?}"
                ),
            );
        }
        st(format!(
            "reload ok loads={loads} nodes={} rels={} selection={:?} rtt_ms={:.2}",
            shown.0,
            shown.1,
            shown_selection.nodes,
            self.rtt()
        ));
        self.stage = Stage::ErrorInCommand;
        self.send(
            ToPage::SelftestThrow {
                asynchronous: false,
            },
            cx,
        );
    }

    /// The theme the current theme stage sends: the other one, then the current one.
    fn theme_for_stage(&self, cx: &App) -> Theme {
        let current = cx.theme().clone();
        if self.stage == Stage::ThemeOther {
            Theme::for_appearance(match current.appearance {
                Appearance::Dark => Appearance::Light,
                Appearance::Light => Appearance::Dark,
            })
        } else {
            current
        }
    }

    fn send_theme(&mut self, cx: &mut Context<Self>) {
        let theme = self.theme_for_stage(cx);
        self.sent_at = Some(Instant::now());
        self.surface
            .update(cx, |surface, cx| surface.show_theme(&theme, cx));
    }

    /// Runs `f` after `delay`, on this view.
    fn after(
        &self,
        delay: Duration,
        window: &Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update_in(cx, f).ok();
        })
        .detach();
    }

    /// Checks that the page and the web view's AppKit frame match the slot.
    fn check_alignment(&mut self, final_try: bool, window: &mut Window, cx: &mut Context<Self>) {
        let surface = self.surface.read(cx);
        let (Some((w, h)), Some(slot)) = (surface.page_size(), surface.slot()) else {
            return;
        };
        let frame = surface.view_frame();
        let (sx, sy) = (f64::from(slot.origin.x), f64::from(slot.origin.y));
        let (sw, sh) = (f64::from(slot.size.width), f64::from(slot.size.height));
        let frame_s = frame.map_or("view=unreadable".to_string(), |f| {
            format!("view={}x{}@{},{} visible={}", f.w, f.h, f.x, f.y, f.visible)
        });
        let what = match self.stage {
            Stage::PanelResize => "resize panel",
            Stage::WindowResize => "resize window",
            _ => "shown",
        };
        if matches_slot((w, h), frame, slot) {
            self.recheck = None;
            st(format!(
                "{what} ok page={w}x{h} slot={sw}x{sh}@{sx},{sy} {frame_s} (was {}x{})",
                self.resize_from.0, self.resize_from.1
            ));
            self.next_after_alignment(window, cx);
        } else if final_try {
            fail(
                exit::MISALIGNED,
                format!("{what}: misaligned page={w}x{h} slot={sw}x{sh}@{sx},{sy} {frame_s}"),
            );
        } else if self.recheck.is_none() {
            self.recheck = Some(cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1000))
                    .await;
                this.update_in(cx, |this, window, cx| {
                    this.check_alignment(true, window, cx)
                })
                .ok();
            }));
        }
    }

    fn next_after_alignment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.stage {
            Stage::PanelResize => {
                // Shrink the window: the slot shrinks in both directions.
                self.resize_from = self.surface.read(cx).page_size().unwrap_or_default();
                self.stage = Stage::WindowResize;
                let now = window.viewport_size();
                window.resize(size(now.width - px(160.), now.height - px(100.)));
            }
            Stage::WindowResize => {
                st("tx theme (the other appearance)");
                self.stage = Stage::ThemeOther;
                self.send_theme(cx);
            }
            Stage::Shown => {
                // Reload the page: Rust must send the same graph and selection again.
                self.stage = Stage::Reload;
                self.send(ToPage::SelftestReload, cx);
            }
            _ => {}
        }
    }

    /// The web view must hide once GPUI draws a frame without the surface. Looks every
    /// [`KEY_POLL`] until [`SHOWN_WAIT`] from `since`, when the surface was hidden.
    fn check_hidden(&mut self, since: Instant, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.surface.read(cx).view_frame();
        match frame {
            Some(f) if !f.visible => st(format!(
                "hidden ok view visible=false waited_ms={}",
                since.elapsed().as_millis()
            )),
            _ if since.elapsed() < SHOWN_WAIT => {
                self.after(KEY_POLL, window, cx, move |this, window, cx| {
                    this.check_hidden(since, window, cx)
                });
                return;
            }
            other => fail(
                exit::MISALIGNED,
                format!(
                    "the web view is still shown {SHOWN_WAIT:?} after its surface was hidden: {other:?}"
                ),
            ),
        }
        self.resize_from = self.surface.read(cx).page_size().unwrap_or_default();
        self.stage = Stage::Shown;
        self.graph_shown = true;
        self.shown_at = Some(Instant::now());
        cx.notify();
        // The page reports its own size and visibility in the fit acknowledgement.
        self.send(ToPage::Fit { nodes: vec![] }, cx);
    }

    /// The "shown" stage: the page's report, in the fit acknowledgement, must match
    /// the slot, and the web view must be shown. Asks again every [`SHOWN_POLL`] until
    /// [`SHOWN_WAIT`].
    fn check_shown(
        &mut self,
        ok: bool,
        detail: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !ok {
            fail(exit::BAD_ACK, format!("fit ack not ok: {detail}"));
        }
        let surface = self.surface.read(cx);
        let page = (
            detail["width"].as_f64().unwrap_or(-1.),
            detail["height"].as_f64().unwrap_or(-1.),
        );
        let slot = surface.slot();
        let frame = surface.view_frame();
        let report = format!(
            "page={}x{} visibility={} animationFrame={} slot={} {}",
            page.0,
            page.1,
            detail["visible"].as_str().unwrap_or("?"),
            detail["frame"],
            slot.map_or("none".into(), |s| format!(
                "{}x{}@{},{}",
                f64::from(s.size.width),
                f64::from(s.size.height),
                f64::from(s.origin.x),
                f64::from(s.origin.y)
            )),
            frame.map_or("view=unreadable".into(), |f| format!(
                "view={}x{}@{},{} visible={}",
                f.w, f.h, f.x, f.y, f.visible
            )),
        );
        let waited = self.shown_at.map_or(Duration::ZERO, |t| t.elapsed());
        let aligned = slot.is_some_and(|slot| matches_slot(page, frame, slot))
            && detail["visible"] == "visible";
        if aligned {
            st(format!(
                "shown ok {report} waited_ms={} rtt_ms={:.2}",
                waited.as_millis(),
                self.rtt()
            ));
            self.next_after_alignment(window, cx);
        } else if waited < SHOWN_WAIT {
            st(format!("shown waiting {report}"));
            self.after(SHOWN_POLL, window, cx, |this, _, cx| {
                this.send(ToPage::Fit { nodes: vec![] }, cx)
            });
        } else {
            fail(
                exit::MISALIGNED,
                format!("shown: misaligned after {SHOWN_WAIT:?}: {report}"),
            );
        }
    }

    fn check_offline(
        &mut self,
        origin: &str,
        names: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let prefix = super::assets::origin_prefix();
        let surface = self.surface.read(cx);
        let Some(assets) = surface.assets() else {
            fail(exit::OFFLINE, "no web view");
        };
        let foreign: Vec<&String> = names.iter().filter(|n| !n.starts_with(&prefix)).collect();
        let (not_found, blocked) = (assets.not_found(), assets.blocked_navigations());
        let served = assets.served();
        let served_ok = served.iter().any(|p| p == "/index.html")
            && served.iter().any(|p| p == "/nvl-bundle.js");
        if !origin.starts_with(&prefix)
            || !foreign.is_empty()
            || not_found > 0
            || blocked > 0
            || !served_ok
        {
            fail(
                exit::OFFLINE,
                format!(
                    "offline check: origin={origin} foreign={foreign:?} served={served:?} asset404={not_found} blockedNav={blocked}"
                ),
            );
        }
        st(format!(
            "offline ok origin={origin} served={served:?} asset404=0 blockedNav=0 cspViolations=0 perfResources(uninformative in WKWebView)={names:?}"
        ));
        self.stage = Stage::Keys;
        self.run_key_stages(window, cx);
    }

    fn finish(&mut self) {
        self.stage = Stage::Done;
        let rss = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        st(format!(
            "stats host=native total_ms={} rss_kb={rss}",
            self.ms()
        ));
        st("PASS");
        std::process::exit(exit::PASS);
    }
}

/// The key stages (ADR-0010). Every key and click is an NSEvent posted to the app's
/// own event queue (in-process input, see `host::NativeHost::post_key`): it takes the
/// path a real key takes once AppKit has it, but it is not a key from the keyboard,
/// and input methods are not involved. The lines say so.
impl SelfTest {
    fn run_key_stages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use super::host::{KEY_C, KEY_J, KEY_K, KEY_V, KEY_Z, SyntheticKey as Key};

        let cmd = |code, chars| Key::letter(code, chars).with_command();
        cx.spawn_in(window, async move |this, cx| {
            // AppKit sends key events to the key window only.
            let key_window = this
                .update_in(cx, |this, window, cx| {
                    if !this.host_check(cx, |h| h.window_is_key()) {
                        cx.activate(true);
                        window.activate_window();
                    }
                })
                .is_ok();
            pause(cx, 500).await;
            let report = preflight::key_window_report();
            if !key_window || !read(&this, cx, |this, cx| this.host_check(cx, |h| h.window_is_key()))
            {
                fail(
                    exit::NOT_KEY,
                    format!("keys: the self-test window is not key ({report})"),
                );
            }
            st(format!("preflight stage=Keys ({report})"));

            // The page takes the keyboard, as a click on the graph gives it.
            this.update_in(cx, |this, window, cx| {
                this.surface
                    .update(cx, |surface, cx| surface.focus_page(window, cx))
            })
            .ok();
            pause(cx, 400).await;
            let (gpui_says, appkit_says) = this
                .update_in(cx, |this, window, cx| {
                    (
                        this.surface.read(cx).page_has_focus(window, cx),
                        this.host_check(cx, |h| h.page_is_first_responder()),
                    )
                })
                .unwrap_or_default();
            if !gpui_says || !appkit_says {
                fail(
                    exit::KEYS,
                    format!(
                        "keys: the page did not take the keyboard (GPUI focus={gpui_says}, AppKit first responder={appkit_says})"
                    ),
                );
            }
            st("keys page has the keyboard gpuiFocus=true firstResponder=page input=in-process");

            // 1. Backspace in the page fires no GPUI action.
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            press(&this, cx, Key::BACKSPACE);
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let erased = after.erase - before.erase;
            st(format!(
                "keys page backspace pageSaw={} unhandledKey={} gpuiGotItBack={} gpuiActions={erased}",
                page_saw(&report, "Backspace"),
                after.unhandled.len() > before.unhandled.len(),
                after.blocked.len() > before.blocked.len(),
            ));
            if !page_saw(&report, "Backspace") {
                fail(exit::KEYS, format!("keys: the page never saw Backspace: {report}"));
            }
            if erased != 0 {
                fail(exit::KEYS, "keys: Backspace in the page fired a GPUI action");
            }

            // 2. A command shortcut from the page reaches GPUI.
            let before = counts(&this, cx);
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let fired = after.shortcut - before.shortcut;
            st(format!(
                "keys page cmd-j gpuiActions={fired} pageSaw={}",
                page_saw(&report, "j")
            ));
            if fired != 1 {
                fail(exit::KEYS, format!("keys: Cmd-J from the page fired {fired} GPUI actions, not 1"));
            }

            // 3. Open item: does preventDefault in the page keep a key from GPUI?
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: true }).await;
            let before = counts(&this, cx);
            press(&this, cx, Key::X);
            pause(cx, 700).await;
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            st(format!(
                "keys finding preventDefault plain: pagePrevented={} gpuiGotItBack={}",
                page_prevented(&report, "x"),
                after.blocked.len() > before.blocked.len(),
            ));
            st(format!(
                "keys finding preventDefault command: pageSaw={} pagePrevented={} gpuiAction={}",
                page_saw(&report, "j"),
                page_prevented(&report, "j"),
                after.shortcut > before.shortcut,
            ));

            // 4. Open items: typing, Backspace, Cmd-Z, Cmd-C and Cmd-V in an in-page
            // text field. The caret is collapsed for Cmd-C, so nothing is copied, and
            // the page cancels the paste, so the clipboard is neither read nor changed.
            call(&this, cx, ToPage::KeyProbe { field: true, prevent_default: false }).await;
            pause(cx, 300).await;
            let before = counts(&this, cx);
            for key in [Key::A, Key::B, Key::BACKSPACE] {
                press(&this, cx, key);
                pause(cx, 300).await;
            }
            pause(cx, 400).await;
            let typed = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            st(format!(
                "keys field typing value={} gpuiActions={} gpuiGotKeysBack={} unhandledKey={}",
                typed["field"],
                after.erase - before.erase,
                after.blocked.len() - before.blocked.len(),
                after.unhandled.len() - before.unhandled.len(),
            ));
            if after.erase != before.erase {
                fail(exit::KEYS, "keys: Backspace in an in-page text field fired a GPUI action");
            }
            for (key, letter) in [
                (cmd(KEY_Z, "z"), "z"),
                (cmd(KEY_C, "c"), "c"),
                (cmd(KEY_V, "v"), "v"),
            ] {
                call(&this, cx, ToPage::KeyProbe { field: true, prevent_default: false }).await;
                // The field starts empty again: type into it, so undo has something.
                press(&this, cx, Key::A);
                pause(cx, 300).await;
                let typed = call(&this, cx, ToPage::KeyReport).await;
                let skip = typed["events"].as_array().map_or(0, Vec::len);
                let before = counts(&this, cx);
                press(&this, cx, key);
                pause(cx, 700).await;
                let report = call(&this, cx, ToPage::KeyReport).await;
                let after = counts(&this, cx);
                st(format!(
                    "keys finding field cmd-{letter}: valueBefore={} valueAfter={} pageSaw={} newEvents={} gpuiSaw={}",
                    typed["field"],
                    report["field"],
                    page_saw(&report, letter),
                    events_after(&report, skip),
                    after.gpui[before.gpui.len()..].join(","),
                ));
            }

            // A bound command shortcut typed in the field.
            let before = counts(&this, cx);
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let fired = after.shortcut - before.shortcut;
            st(format!(
                "keys field cmd-j gpuiActions={fired} pageSaw={} gpuiSaw={}",
                page_saw(&report, "j"),
                after.gpui[before.gpui.len()..].join(","),
            ));
            if fired != 1 {
                fail(
                    exit::KEYS,
                    format!("keys: Cmd-J in an in-page text field fired {fired} GPUI actions, not 1"),
                );
            }

            // 5. Open item: a right click on the graph.
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            this.update(cx, |this, cx| {
                if let Some(host) = this.surface.read(cx).host()
                    && let Err(err) = host.post_right_click()
                {
                    fail(exit::KEYS, format!("keys: could not post a right click: {err}"));
                }
            })
            .ok();
            pause(cx, 800).await;
            let after = counts(&this, cx);
            st(format!(
                "keys finding right click: contextMenu={} input=in-process",
                after.context_menus > before.context_menus
            ));

            // 6. A GPUI element takes the keyboard back: the same binding fires.
            this.update_in(cx, |this, window, cx| window.focus(&this.probe_focus, cx))
                .ok();
            pause(cx, 400).await;
            let (page_focus, first_responder) = this
                .update_in(cx, |this, window, cx| {
                    (
                        this.surface.read(cx).page_has_focus(window, cx),
                        this.host_check(cx, |h| h.page_is_first_responder()),
                    )
                })
                .unwrap_or((true, true));
            if page_focus || first_responder {
                fail(
                    exit::KEYS,
                    format!(
                        "keys: the GPUI element did not take the keyboard back (page focus={page_focus}, first responder={first_responder})"
                    ),
                );
            }
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            press(&this, cx, Key::BACKSPACE);
            pause(cx, 500).await;
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let page_keys = report["keys"].as_array().map_or(0, Vec::len);
            st(format!(
                "keys gpui element backspace gpuiActions={} cmd-j gpuiActions={} pageSawKeys={page_keys}",
                after.erase - before.erase,
                after.shortcut - before.shortcut,
            ));
            if after.erase - before.erase != 1 || after.shortcut - before.shortcut != 1 {
                fail(
                    exit::KEYS,
                    "keys: with a GPUI element focused, Backspace and Cmd-J must each fire their binding once",
                );
            }

            // 7. Control with a letter (ADR-0010, issue #123): a plain key on macOS.
            // With the GPUI element focused, Control-K fires its binding once.
            let ctrl_k = Key::letter(KEY_K, "k").with_control();
            let before = counts(&this, cx);
            press(&this, cx, ctrl_k);
            pause(cx, 700).await;
            let after = counts(&this, cx);
            let from_gpui = after.control - before.control;
            // With the page focused, the guard keeps it from GPUI's bindings.
            this.update_in(cx, |this, window, cx| {
                this.surface
                    .update(cx, |surface, cx| surface.focus_page(window, cx))
            })
            .ok();
            pause(cx, 400).await;
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            press(&this, cx, ctrl_k);
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let from_page = after.control - before.control;
            let kept = after.blocked[before.blocked.len()..]
                .iter()
                .any(|key| key == "ctrl-k");
            st(format!(
                "keys ctrl-k gpui element gpuiActions={from_gpui} page gpuiActions={from_page} pageSaw={} gpuiKeptIt={kept}",
                page_saw(&report, "k"),
            ));
            if from_gpui != 1 {
                fail(
                    exit::KEYS,
                    format!("keys: Control-K with a GPUI element focused fired {from_gpui} GPUI actions, not 1"),
                );
            }
            if from_page != 0 || !kept {
                fail(
                    exit::KEYS,
                    format!(
                        "keys: Control-K in the page must be a plain key on macOS (gpuiActions={from_page}, kept from bindings={kept})"
                    ),
                );
            }
            st("keys ok");
            this.update(cx, |this, _| this.finish()).ok();
        })
        .detach();
    }

    /// Asks the macOS host something; false when there is no web view.
    fn host_check(&self, cx: &App, f: impl FnOnce(&super::host::NativeHost) -> bool) -> bool {
        self.surface.read(cx).host().is_some_and(f)
    }

    /// Sends `body` and returns the page's acknowledgement detail when it comes.
    fn page_call(
        &mut self,
        body: ToPage,
        cx: &mut Context<Self>,
    ) -> futures::channel::oneshot::Receiver<Value> {
        let (tx, rx) = futures::channel::oneshot::channel();
        self.waiting.push((body.name(), tx));
        self.surface.update(cx, |surface, _| surface.send(body));
        rx
    }
}

async fn pause(cx: &mut gpui::AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

fn read<R: Default>(
    this: &gpui::WeakEntity<SelfTest>,
    cx: &mut gpui::AsyncWindowContext,
    f: impl FnOnce(&SelfTest, &App) -> R,
) -> R {
    this.read_with(cx, |this, cx| f(this, cx))
        .unwrap_or_default()
}

fn counts(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) -> KeyCounts {
    read(this, cx, |this, _| this.keys.clone())
}

fn press(
    this: &gpui::WeakEntity<SelfTest>,
    cx: &mut gpui::AsyncWindowContext,
    key: super::host::SyntheticKey,
) {
    this.update(cx, |this, cx| {
        if let Some(host) = this.surface.read(cx).host()
            && let Err(err) = host.post_key(key)
        {
            fail(exit::KEYS, format!("keys: could not post {key:?}: {err}"));
        }
    })
    .ok();
}

async fn call(
    this: &gpui::WeakEntity<SelfTest>,
    cx: &mut gpui::AsyncWindowContext,
    body: ToPage,
) -> Value {
    let name = body.name();
    let Ok(rx) = this.update(cx, |this, cx| this.page_call(body, cx)) else {
        fail(
            exit::KEYS,
            format!("keys: the self-test went away before {name}"),
        );
    };
    rx.await
        .unwrap_or_else(|_| fail(exit::KEYS, format!("keys: no answer to {name}")))
}

/// Whether the page's key log has a key down for `key`.
fn page_saw(report: &Value, key: &str) -> bool {
    page_key(report, key).is_some()
}

/// Whether the page's key down for `key` was stopped with `preventDefault`.
fn page_prevented(report: &Value, key: &str) -> bool {
    page_key(report, key).is_some_and(|k| k["prevented"] == true)
}

fn page_key<'a>(report: &'a Value, key: &str) -> Option<&'a Value> {
    report["keys"].as_array()?.iter().find(|k| {
        k["key"]
            .as_str()
            .is_some_and(|k| k.eq_ignore_ascii_case(key))
    })
}

/// The page's editing events after the first `skip`, as `type:detail` words.
fn events_after(report: &Value, skip: usize) -> String {
    let words: Vec<String> = report["events"]
        .as_array()
        .map(|events| {
            events
                .iter()
                .skip(skip)
                .map(|e| {
                    let kind = e["type"].as_str().unwrap_or_default();
                    match e["detail"].as_str().unwrap_or_default() {
                        "" => kind.to_string(),
                        detail => format!("{kind}:{detail}"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if words.is_empty() {
        "none".into()
    } else {
        words.join(",")
    }
}

impl Render for SelfTest {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel_width = if self.panel_wide { px(340.) } else { px(220.) };
        let panel = div()
            .flex_none()
            .w(panel_width)
            .h_full()
            .p_3()
            .bg(theme.ground)
            .border_r_1()
            .border_color(theme.line)
            .text_color(theme.text)
            .text_sm()
            .flex()
            .flex_col()
            .gap_2()
            .child(format!("Graph surface self-test: {:?}", self.stage))
            .child(
                // The GPUI element the key stages give the keyboard to.
                div()
                    .track_focus(&self.probe_focus)
                    .p_2()
                    .border_1()
                    .border_color(theme.line)
                    .child("GPUI focus target"),
            );
        let slot = div().flex_1().min_w_0().h_full();
        let slot = if self.graph_shown {
            slot.child(self.surface.clone())
        } else {
            slot.bg(theme.deep)
                .text_color(theme.muted)
                .p_4()
                .child("Another tab is shown; the graph surface is hidden.")
        };
        div()
            .key_context(ROOT_CONTEXT)
            .on_action(cx.listener(|this, _: &ProbeErase, _, _| this.keys.erase += 1))
            .on_action(cx.listener(|this, _: &ProbeShortcut, _, _| this.keys.shortcut += 1))
            .on_action(cx.listener(|this, _: &ProbeControl, _, _| this.keys.control += 1))
            .size_full()
            .flex()
            .bg(theme.deep)
            .child(panel)
            .child(slot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes_are_distinct_and_extend_the_spike() {
        assert_eq!(
            [
                exit::PASS,
                exit::TIMEOUT,
                exit::PAGE_ERROR,
                exit::BLANK,
                exit::MISALIGNED,
                exit::BAD_ACK,
                exit::OFFLINE,
                exit::NO_DRAG,
                exit::SELECTION,
                exit::RELOAD,
                exit::KEYS,
                exit::LOCKED,
                exit::NOT_KEY,
            ],
            [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]
        );
    }

    #[test]
    fn a_shown_view_matches_its_slot_within_the_tolerance() {
        use super::super::host::ViewFrame;
        let slot = Bounds::new(gpui::point(px(340.), px(0.)), size(px(600.), px(600.)));
        let frame = |x, w, visible| ViewFrame {
            x,
            y: 0.,
            w,
            h: 600.,
            visible,
        };
        assert!(matches_slot(
            (600., 600.),
            Some(frame(340., 600., true)),
            slot
        ));
        assert!(matches_slot(
            (601.5, 599.),
            Some(frame(341., 600., true)),
            slot
        ));
        // A hidden view, a page of another size, a view elsewhere or no view: no.
        assert!(!matches_slot(
            (600., 600.),
            Some(frame(340., 600., false)),
            slot
        ));
        assert!(!matches_slot(
            (880., 600.),
            Some(frame(340., 600., true)),
            slot
        ));
        assert!(!matches_slot(
            (600., 600.),
            Some(frame(220., 600., true)),
            slot
        ));
        assert!(!matches_slot((600., 600.), None, slot));
    }

    #[test]
    fn alignment_tolerance_is_two_pixels() {
        assert!(near(100., 102.));
        assert!(near(100., 98.));
        assert!(!near(100., 102.5));
    }

    #[test]
    fn the_selftest_graph_is_the_size_the_issue_asks_for() {
        let graph = page::large_graph(NODES, RELATIONSHIPS);
        assert_eq!(graph.nodes().len(), 500);
        assert_eq!(graph.relationships().len(), 1000);
        assert_ne!(
            graph.nodes()[SELECTED_BY_RUST].id,
            graph.nodes()[CLICKED].id
        );
    }

    #[test]
    fn id_lists_read_strings_only() {
        assert_eq!(
            id_list(&serde_json::json!(["9007199254740993", 4, "x"])),
            ["9007199254740993", "x"]
        );
        assert!(id_list(&Value::Null).is_empty());
    }
}
