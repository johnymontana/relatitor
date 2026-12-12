//! The popup probe: `relatitor --popup-probe` (issue #15, ADR-0011).
//!
//! A spike, kept as a debug mode. It opens the real graph surface and puts the real
//! shared components over it: a context menu, a popover holding a text input, and a
//! tooltip. It then checks whether each one draws above the page, gets its clicks and
//! keys, and closes on a click outside, including one that lands on the page.
//!
//! Two modes:
//!
//! - Automatic (the default). The probe drives the window itself and prints one
//!   `PROBE` line per observation, then exits. Its input is `NSEvent`s made in this
//!   process and handed to the window's own `sendEvent:`, so they take the same path
//!   through AppKit and GPUI's native view routing as real events once the window
//!   server has delivered them. Nothing is posted to the system, and no permission is
//!   needed. It cannot show what the window server does with a real pointer, such as
//!   a real live resize.
//! - Manual (`--popup-probe-manual`). The toolbar opens each element over the page,
//!   and every click and key is logged with the side that received it, for a person
//!   with a real pointer and keyboard. It runs until the window is closed.
//!
//! What the page receives is reported by a probe-only script evaluated in the page.
//! It posts through the page's existing message channel as `error` messages whose
//! text starts with `probe:`, so the graph bridge is not changed for the probe.
//!
//! With `--popup-probe-shots DIR` the automatic mode saves captures of its own window
//! (`screencapture -l`, the window alone) at each step, for a person to look at.
//!
//! When to remove it. This is large debug tooling with many `unsafe` blocks, kept
//! only while nothing else checks popups over the graph. Remove it, with its flags
//! and its lines in `AGENTS.md`, once the real graph context menu and the inline
//! property editor have shipped over the graph surface and their own tests cover
//! what the probe checks: drawing above the page, getting clicks and keys, and
//! closing on a click outside, including one on the page (ADR-0011). The popover and
//! context menu faults over the graph (#121) and the hands-on input pass (#119) must
//! be closed first, since both use the probe to show their results.

// Off macOS the probe only refuses to run, so its helpers go unused there. They are
// still compiled and unit-tested on every platform.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use std::path::PathBuf;

use serde::Deserialize;

/// The options of the probe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeOptions {
    /// Wait for a person to drive the window instead of driving it.
    pub manual: bool,
    /// Where to save captures of the window, if anywhere.
    pub shots: Option<PathBuf>,
}

impl ProbeOptions {
    /// Command-line help for the probe flags.
    pub const USAGE: &str = "  --popup-probe           check GPUI popups over the graph page and exit (macOS, needs a GUI session)
  --popup-probe-manual    open the probe window for a person to drive, logging who receives input
  --popup-probe-shots DIR save captures of the probe window to DIR";

    /// Reads one `--popup-probe...` flag, taking its value from `rest` if it has one.
    pub fn parse_flag(
        &mut self,
        flag: &str,
        rest: &mut impl Iterator<Item = String>,
    ) -> Result<(), String> {
        match flag {
            "--popup-probe" => {}
            "--popup-probe-manual" => self.manual = true,
            "--popup-probe-shots" => {
                let dir = rest.next().ok_or("--popup-probe-shots needs a folder")?;
                self.shots = Some(PathBuf::from(dir));
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
        Ok(())
    }
}

/// What the probe script in the page reports.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "ev", rename_all = "lowercase")]
pub enum PageEvent {
    Installed { focused: bool },
    Mousedown { x: f64, y: f64, button: i64 },
    Mouseup { x: f64, y: f64, button: i64 },
    Contextmenu { x: f64, y: f64 },
    Keydown { key: String },
    Focus,
    Blur,
}

/// The prefix of the page messages that come from the probe script.
pub const PAGE_PREFIX: &str = "probe:";

/// Reads a page error message as a probe report, if it is one.
pub fn parse_page_event(msg: &str) -> Option<PageEvent> {
    serde_json::from_str(msg.strip_prefix(PAGE_PREFIX)?).ok()
}

/// The script evaluated in the page once it is ready. It listens in the capture
/// phase, so it sees input before NVL does, and reports through `window.ipc`.
pub const PAGE_SCRIPT: &str = r#"(() => {
  if (window.__relatitorProbe) return;
  window.__relatitorProbe = true;
  const post = (o) => window.ipc.postMessage(JSON.stringify({ t: 'error', message: 'probe:' + JSON.stringify(o) }));
  for (const ev of ['mousedown', 'mouseup']) {
    window.addEventListener(ev, (e) => post({ ev, x: e.clientX, y: e.clientY, button: e.button }), true);
  }
  window.addEventListener('contextmenu', (e) => { e.preventDefault(); post({ ev: 'contextmenu', x: e.clientX, y: e.clientY }) }, true);
  window.addEventListener('keydown', (e) => post({ ev: 'keydown', key: e.key }), true);
  window.addEventListener('focus', (e) => { if (e.target === window) post({ ev: 'focus' }) }, true);
  window.addEventListener('blur', (e) => { if (e.target === window) post({ ev: 'blur' }) }, true);
  post({ ev: 'installed', focused: document.hasFocus() });
})();"#;

/// Converts a point in GPUI's window coordinates (logical pixels, top left origin)
/// to AppKit's window base coordinates (bottom left origin), given the height of
/// the window's content.
pub fn to_window_base(x: f32, y: f32, content_height: f32) -> (f64, f64) {
    (f64::from(x), f64::from(content_height - y))
}

/// One finding of the automatic run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub name: String,
    /// Whether what was seen is what the app needs, or `None` when the probe could
    /// not tell, because its control failed.
    pub as_needed: Option<bool>,
    pub detail: String,
}

impl Finding {
    /// The line the probe prints for it.
    pub fn line(&self) -> String {
        let verdict = match self.as_needed {
            Some(true) => "yes",
            Some(false) => "NO",
            None => "unknown",
        };
        format!("check {} as-needed={verdict} {}", self.name, self.detail)
    }
}

/// Counts the findings that are, are not, and may or may not be as the app needs.
pub fn tally(findings: &[Finding]) -> (usize, usize, usize) {
    let count = |want: Option<bool>| findings.iter().filter(|f| f.as_needed == want).count();
    (count(Some(true)), count(Some(false)), count(None))
}

/// Runs the probe. Only macOS hosts the graph surface, so elsewhere it fails at once.
#[cfg(not(target_os = "macos"))]
pub fn run(_: ProbeOptions, _: &mut gpui::App) {
    println!("PROBE FAIL the graph surface is hosted on macOS only so far (ADR-0008, ADR-0011)");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
pub use macos::run;

/// The number of `window`'s NSWindow, which is also its CGWindowID for
/// `screencapture -l`, or None when it has none (a headless test window). The
/// debug start words print it (`shell/start.rs`).
#[cfg(target_os = "macos")]
#[cfg_attr(not(debug_assertions), allow(dead_code))]
pub fn window_number_of(window: &gpui::Window) -> Option<isize> {
    let win = appkit::ns_window(window)?;
    // SAFETY: `win` is the GPUI window's live NSWindow.
    Some(unsafe { appkit::window_number(win) })
}

#[cfg(target_os = "macos")]
mod appkit {
    //! The few AppKit calls the probe needs, on raw Objective-C messages.

    use std::ffi::CString;
    use std::ptr::null_mut;

    use objc2::encode::{Encode, Encoding};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send, sel};

    pub type Id = *mut AnyObject;

    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Pt {
        pub x: f64,
        pub y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Sz {
        pub w: f64,
        pub h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Rect {
        pub origin: Pt,
        pub size: Sz,
    }
    // SAFETY: the layouts match CoreGraphics' CGPoint, CGSize and CGRect on 64-bit,
    // which are NSPoint, NSSize and NSRect.
    unsafe impl Encode for Pt {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Sz {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Pt::ENCODING, Sz::ENCODING]);
    }

    impl Rect {
        pub fn contains(&self, p: Pt) -> bool {
            p.x >= self.origin.x
                && p.y >= self.origin.y
                && p.x < self.origin.x + self.size.w
                && p.y < self.origin.y + self.size.h
        }
        pub fn centre(&self) -> Pt {
            Pt {
                x: self.origin.x + self.size.w / 2.,
                y: self.origin.y + self.size.h / 2.,
            }
        }
    }

    /// `NSEventType` values.
    pub const LEFT_DOWN: usize = 1;
    pub const LEFT_UP: usize = 2;
    pub const RIGHT_DOWN: usize = 3;
    pub const RIGHT_UP: usize = 4;
    pub const MOVED: usize = 5;
    pub const KEY_DOWN: usize = 10;
    pub const KEY_UP: usize = 11;

    /// The NSWindow of a GPUI window.
    pub fn ns_window(window: &gpui::Window) -> Option<Id> {
        use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return None;
        };
        let view = appkit.ns_view.as_ptr().cast::<AnyObject>();
        // SAFETY: `view` is the GPUI window's live content NSView.
        let win: Id = unsafe { msg_send![view, window] };
        (!win.is_null()).then_some(win)
    }

    fn ns_string(text: &str) -> Id {
        let c = CString::new(text).expect("no NUL in probe strings");
        // SAFETY: a valid C string; the result is autoreleased.
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    fn uptime() -> f64 {
        // SAFETY: NSProcessInfo is always available.
        unsafe {
            let info: Id = msg_send![class!(NSProcessInfo), processInfo];
            msg_send![info, systemUptime]
        }
    }

    /// The window's number, which is also its CGWindowID for `screencapture -l`.
    ///
    /// # Safety
    /// `win` must be a live NSWindow.
    pub unsafe fn window_number(win: Id) -> isize {
        unsafe { msg_send![win, windowNumber] }
    }

    /// Hands the window a mouse event at `at`, in window base coordinates.
    ///
    /// # Safety
    /// `win` must be a live NSWindow, and this must not run inside a GPUI update.
    pub unsafe fn mouse(win: Id, kind: usize, at: Pt) {
        objc2::rc::autoreleasepool(|_| unsafe {
            let number = window_number(win);
            let pressure: f32 = if kind == LEFT_DOWN || kind == RIGHT_DOWN {
                1.
            } else {
                0.
            };
            let event: Id = msg_send![
                class!(NSEvent),
                mouseEventWithType: kind,
                location: at,
                modifierFlags: 0usize,
                timestamp: uptime(),
                windowNumber: number,
                context: null_mut::<AnyObject>(),
                eventNumber: 0isize,
                clickCount: 1isize,
                pressure: pressure
            ];
            if !event.is_null() {
                let _: () = msg_send![win, sendEvent: event];
            }
        });
    }

    /// Hands the window a key press or release.
    ///
    /// # Safety
    /// `win` must be a live NSWindow, and this must not run inside a GPUI update.
    pub unsafe fn key(win: Id, kind: usize, chars: &str, key_code: u16) {
        objc2::rc::autoreleasepool(|_| unsafe {
            let number = window_number(win);
            let text = ns_string(chars);
            let event: Id = msg_send![
                class!(NSEvent),
                keyEventWithType: kind,
                location: Pt::default(),
                modifierFlags: 0usize,
                timestamp: uptime(),
                windowNumber: number,
                context: null_mut::<AnyObject>(),
                characters: text,
                charactersIgnoringModifiers: text,
                isARepeat: Bool::NO,
                keyCode: key_code
            ];
            if !event.is_null() {
                let _: () = msg_send![win, sendEvent: event];
            }
        });
    }

    /// The first WKWebView in the window's view tree.
    ///
    /// # Safety
    /// `win` must be a live NSWindow.
    pub unsafe fn find_web_view(win: Id) -> Option<Id> {
        let class = AnyClass::get(c"WKWebView")?;
        unsafe fn walk(view: Id, class: &AnyClass) -> Option<Id> {
            unsafe {
                let is: bool = msg_send![view, isKindOfClass: class];
                if is {
                    return Some(view);
                }
                let subviews: Id = msg_send![view, subviews];
                let count: usize = msg_send![subviews, count];
                (0..count).find_map(|i| {
                    let child: Id = msg_send![subviews, objectAtIndex: i];
                    walk(child, class)
                })
            }
        }
        unsafe {
            let content: Id = msg_send![win, contentView];
            if content.is_null() {
                return None;
            }
            // The frame view also holds the title bar; start there to see everything.
            let frame_view: Id = msg_send![content, superview];
            walk(
                if frame_view.is_null() {
                    content
                } else {
                    frame_view
                },
                class,
            )
        }
    }

    /// Runs a script in a WKWebView without waiting for its result.
    ///
    /// # Safety
    /// `web_view` must be a live WKWebView.
    pub unsafe fn evaluate(web_view: Id, script: &str) {
        objc2::rc::autoreleasepool(|_| unsafe {
            let text = ns_string(script);
            // performSelector passes nil for the completion block without having to
            // build a block type here.
            let _: Id = msg_send![
                web_view,
                performSelector: sel!(evaluateJavaScript:completionHandler:),
                withObject: text,
                withObject: null_mut::<AnyObject>()
            ];
        });
    }

    /// Has the window pass mouse moves it is handed to its first responder. AppKit
    /// otherwise delivers moves only through tracking areas, from the window server,
    /// and drops the ones handed to `sendEvent:`. Returns the previous setting.
    ///
    /// # Safety
    /// `win` must be a live NSWindow.
    pub unsafe fn accept_mouse_moves(win: Id) -> bool {
        unsafe {
            let before: Bool = msg_send![win, acceptsMouseMovedEvents];
            let _: () = msg_send![win, setAcceptsMouseMovedEvents: Bool::YES];
            before.as_bool()
        }
    }

    /// Whether the window is the key window, which receives keyboard input.
    ///
    /// # Safety
    /// `win` must be a live NSWindow.
    pub unsafe fn is_key(win: Id) -> bool {
        unsafe {
            let key: Bool = msg_send![win, isKeyWindow];
            key.as_bool()
        }
    }

    /// The frames of the attached screens, in global coordinates (bottom left origin).
    pub fn screen_frames() -> Vec<Rect> {
        // SAFETY: NSScreen is available on the main thread, where the probe runs.
        unsafe {
            let screens: Id = msg_send![class!(NSScreen), screens];
            let count: usize = msg_send![screens, count];
            (0..count)
                .map(|i| {
                    let screen: Id = msg_send![screens, objectAtIndex: i];
                    msg_send![screen, visibleFrame]
                })
                .collect()
        }
    }

    /// The window's frame in global coordinates.
    ///
    /// # Safety
    /// `win` must be a live NSWindow.
    pub unsafe fn frame(win: Id) -> Rect {
        unsafe { msg_send![win, frame] }
    }

    /// Moves and sizes the window.
    ///
    /// # Safety
    /// `win` must be a live NSWindow, and this must not run inside a GPUI update.
    pub unsafe fn set_frame(win: Id, rect: Rect) {
        unsafe {
            let _: () = msg_send![win, setFrame: rect, display: Bool::YES];
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::cell::Cell;
    use std::io::Write as _;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui::{
        AnyView, App, AsyncWindowContext, Bounds, Context, DismissEvent, Entity, FocusHandle,
        Focusable, IntoElement, Pixels, Point, Render, Subscription, TaskExt as _, TitlebarOptions,
        WeakEntity, Window, WindowBounds, WindowOptions, anchored, canvas, deferred, div, point,
        prelude::*, px, size,
    };

    use super::appkit::{self, Id, Pt, Rect, Sz};
    use super::{Finding, PAGE_SCRIPT, PageEvent, ProbeOptions, parse_page_event, tally};
    use crate::graph::bridge::FromPage;
    use crate::graph::{GraphSurface, SurfaceOptions, page};
    use crate::theme::ActiveTheme;
    use crate::typography;
    use crate::ui::button::Button;
    use crate::ui::context_menu::{ContextMenu, MenuItem};
    use crate::ui::popover::{Popover, popover_panel};
    use crate::ui::section_caption::SectionCaption;
    use crate::ui::text_input::{InputEvent, TextInput};
    use crate::ui::tooltip::Tooltip;

    fn say(line: impl AsRef<str>) {
        println!("PROBE {}", line.as_ref());
        let _ = std::io::stdout().flush();
    }

    type Slot = Rc<Cell<Option<Bounds<Pixels>>>>;

    /// What the page has reported since the counters were last read.
    #[derive(Default, Clone, Debug)]
    struct PageLog {
        installed: bool,
        mouse_downs: usize,
        keys: Vec<String>,
        canvas_clicks: usize,
        node_clicks: usize,
    }

    /// Where the input went in one step: counts before and after.
    #[derive(Clone, Debug)]
    struct Snapshot {
        page_downs: usize,
        page_keys: usize,
        canvas_clicks: usize,
        node_clicks: usize,
    }

    struct Probe {
        options: ProbeOptions,
        surface: Entity<GraphSurface>,
        rendered: bool,
        page: PageLog,
        root_focus: FocusHandle,
        graph_slot: Slot,

        menu: Option<(Entity<ContextMenu>, Point<Pixels>)>,
        menu_slot: Slot,
        menu_picked: Rc<Cell<Option<usize>>>,
        menu_dismissed: usize,
        /// Whether GPUI has the pointer over the open menu, as its items' hover
        /// highlight needs.
        menu_hovered: Rc<Cell<bool>>,

        popover_at: Option<Point<Pixels>>,
        popover_open: bool,
        popover_dismissed: usize,
        input: Entity<TextInput>,
        input_slot: Slot,
        panel_slot: Slot,
        trigger_slot: Slot,

        tooltip: Option<(AnyView, Point<Pixels>)>,
        tooltip_slot: Slot,
        hover_at: Option<Point<Pixels>>,
        tooltips_built: Rc<Cell<usize>>,
        control_slot: Slot,

        /// Wrap each popup in an element that blocks the mouse (`occlude`).
        occlude: bool,
        findings: Vec<Finding>,
        _subscriptions: Vec<Subscription>,
    }

    /// Opens the probe window. The automatic mode ends the process.
    pub fn run(options: ProbeOptions, cx: &mut App) {
        say(format!(
            "start manual={} shots={:?}",
            options.manual, options.shots
        ));
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Relatitor popup probe".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        cx.open_window(window_options, move |window, cx| {
            cx.new(|cx| Probe::new(options, window, cx))
        })
        .detach_and_log_err(cx);
    }

    impl Probe {
        fn new(options: ProbeOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
            let surface = cx.new(|cx| {
                GraphSurface::new(SurfaceOptions::default(), page::sample_graph(), window, cx)
            });
            let input = cx.new(|cx| TextInput::new(cx).placeholder("Property value"));
            let mut subscriptions = vec![
                cx.subscribe_in(&surface, window, |this, _, msg, window, cx| {
                    this.on_page(msg, window, cx)
                }),
                cx.subscribe(&input, |_, input, event: &InputEvent, cx| {
                    say(format!(
                        "gpui input {event:?} text={:?}",
                        input.read(cx).text()
                    ));
                }),
                crate::theme::observe_system_appearance(window),
            ];
            subscriptions.shrink_to_fit();
            let root_focus = cx.focus_handle();
            window.focus(&root_focus, cx);

            if !options.manual {
                cx.spawn_in(window, async move |this, cx| {
                    let code = script(this, cx).await;
                    std::process::exit(code);
                })
                .detach();
                // A run that hangs is a failure too.
                cx.spawn(async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_secs(180))
                        .await;
                    say("FAIL timeout");
                    std::process::exit(2);
                })
                .detach();
            }

            Self {
                options,
                surface,
                rendered: false,
                page: PageLog::default(),
                root_focus,
                graph_slot: Slot::default(),
                menu: None,
                menu_slot: Slot::default(),
                menu_picked: Rc::default(),
                menu_dismissed: 0,
                menu_hovered: Rc::default(),
                popover_at: None,
                popover_open: false,
                popover_dismissed: 0,
                input,
                input_slot: Slot::default(),
                panel_slot: Slot::default(),
                trigger_slot: Slot::default(),
                tooltip: None,
                tooltip_slot: Slot::default(),
                hover_at: None,
                tooltips_built: Rc::default(),
                control_slot: Slot::default(),
                occlude: false,
                findings: Vec::new(),
                _subscriptions: subscriptions,
            }
        }

        fn on_page(&mut self, msg: &FromPage, window: &mut Window, cx: &mut Context<Self>) {
            match msg {
                FromPage::Rendered { node_count, .. } => {
                    self.rendered = true;
                    say(format!("page rendered nodes={node_count}"));
                    // The automatic run installs the page script itself, after its
                    // own checks; a person driving the window needs it at once.
                    if self.options.manual
                        && let Some(win) = appkit::ns_window(window)
                        // SAFETY: `win` is this live window; evaluating a script
                        // sends no event, so it is safe inside an update.
                        && let Some(web) = unsafe { appkit::find_web_view(win) }
                    {
                        unsafe { appkit::evaluate(web, PAGE_SCRIPT) };
                        say(
                            "manual mode: click, type and hover; every line says which side received it. Close the window to end.",
                        );
                    }
                }
                FromPage::CanvasClick { .. } => {
                    self.page.canvas_clicks += 1;
                    say("page canvasClick (NVL)");
                }
                FromPage::NodeClick { id, .. } => {
                    self.page.node_clicks += 1;
                    say(format!("page nodeClick id={id} (NVL)"));
                }
                FromPage::ContextMenu { at, target } => {
                    // The bridge's own report of a right click on the page. The app
                    // opens the GPUI menu where it landed.
                    say(format!(
                        "page contextMenu at={at:?} target={target:?} (bridge)"
                    ));
                    let origin = self.graph_slot.get().unwrap_or_default().origin;
                    let at = point(origin.x + px(at.x as f32), origin.y + px(at.y as f32));
                    self.open_menu(at, window, cx);
                }
                FromPage::Error { message } => match parse_page_event(message) {
                    Some(event) => {
                        match &event {
                            PageEvent::Installed { .. } => self.page.installed = true,
                            PageEvent::Mousedown { .. } => self.page.mouse_downs += 1,
                            PageEvent::Keydown { key } => self.page.keys.push(key.clone()),
                            _ => {}
                        }
                        say(format!("page {event:?}"));
                    }
                    None => say(format!("page error {message}")),
                },
                _ => {}
            }
            cx.notify();
        }

        fn snapshot(&self) -> Snapshot {
            Snapshot {
                page_downs: self.page.mouse_downs,
                page_keys: self.page.keys.len(),
                canvas_clicks: self.page.canvas_clicks,
                node_clicks: self.page.node_clicks,
            }
        }

        /// Whether the page saw a mouse press since `before`.
        fn page_pressed_since(&self, before: &Snapshot) -> bool {
            self.page.mouse_downs > before.page_downs
                || self.page.canvas_clicks > before.canvas_clicks
                || self.page.node_clicks > before.node_clicks
        }

        fn page_keys_since(&self, before: &Snapshot) -> Vec<String> {
            self.page.keys[before.page_keys..].to_vec()
        }

        fn find(&mut self, name: impl Into<String>, as_needed: bool, detail: impl Into<String>) {
            self.record(name, Some(as_needed), detail);
        }

        fn record(
            &mut self,
            name: impl Into<String>,
            as_needed: Option<bool>,
            detail: impl Into<String>,
        ) {
            let finding = Finding {
                name: name.into(),
                as_needed,
                detail: detail.into(),
            };
            say(finding.line());
            self.findings.push(finding);
        }

        /// A point at a fraction of the graph's slot, in window coordinates.
        fn at(&self, fx: f32, fy: f32) -> Point<Pixels> {
            let slot = self.graph_slot.get().unwrap_or_default();
            point(
                slot.origin.x + slot.size.width * fx,
                slot.origin.y + slot.size.height * fy,
            )
        }

        fn open_menu(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
            let picked = self.menu_picked.clone();
            let pick = move |index: usize| {
                let picked = picked.clone();
                move |_: &mut Window, _: &mut App| {
                    say(format!("gpui menu picked item {index}"));
                    picked.set(Some(index));
                }
            };
            let menu = ContextMenu::new(window, cx, |menu| {
                menu.item(MenuItem::new("Expand neighbours").on_select(pick(0)))
                    .item(MenuItem::new("Copy id").shortcut("⌘C").on_select(pick(1)))
                    .separator()
                    .item(MenuItem::new("Delete node").danger().on_select(pick(2)))
            });
            self._subscriptions.push(cx.subscribe_in(
                &menu,
                window,
                |this, _, _: &DismissEvent, window, cx| {
                    say("gpui menu dismissed");
                    this.menu = None;
                    this.menu_dismissed += 1;
                    window.focus(&this.root_focus, cx);
                    cx.notify();
                },
            ));
            self.menu_slot.set(None);
            self.menu_hovered.set(false);
            self.menu = Some((menu, at));
            say(format!(
                "gpui menu opened at {at:?} occlude={}",
                self.occlude
            ));
            cx.notify();
        }

        fn open_popover(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
            self.popover_at = Some(at);
            self.popover_open = true;
            self.input_slot.set(None);
            let handle = self.input.focus_handle(cx);
            window.focus(&handle, cx);
            say(format!(
                "gpui popover opened at {at:?} occlude={}",
                self.occlude
            ));
            cx.notify();
        }

        fn open_tooltip(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
            let view = (Tooltip::text("Person · Ada Lovelace", Some("⌘I")))(window, cx);
            self.tooltip_slot.set(None);
            self.tooltip = Some((view, at));
            say(format!("gpui tooltip shown at {at:?}"));
            cx.notify();
        }

        fn input_focused(&self, window: &Window, cx: &App) -> bool {
            self.input.focus_handle(cx).is_focused(window)
        }

        fn menu_focused(&self, window: &Window, cx: &App) -> bool {
            self.menu
                .as_ref()
                .is_some_and(|(menu, _)| menu.focus_handle(cx).is_focused(window))
        }

        /// Where GPUI's focus is, in words.
        fn focus_owner(&self, window: &Window, cx: &App) -> &'static str {
            if self.menu_focused(window, cx) {
                "menu"
            } else if self.input_focused(window, cx) {
                "input"
            } else if self.root_focus.is_focused(window) {
                "probe root"
            } else if window.focused(cx).is_some() {
                "other (the web view's handle, if the page has keyboard input)"
            } else {
                "none"
            }
        }

        fn toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.theme();
            let built = self.tooltips_built.clone();
            // A hover target away from the page, as a control for the one over it.
            let control = div()
                .id("probe-hover-control")
                .size(px(28.))
                .rounded(px(14.))
                .border_2()
                .border_color(theme.muted)
                .tooltip(move |window, cx| {
                    built.set(built.get() + 1);
                    say("gpui hover tooltip built (control, off the page)");
                    (Tooltip::text("Hover tooltip off the page", None))(window, cx)
                })
                .child(recorder(&self.control_slot));
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(44.))
                .px(px(12.))
                .bg(theme.chrome)
                .border_b_1()
                .border_color(theme.line)
                .child(Button::new("probe-menu", "Menu").on_click(cx.listener(
                    |this, _, window, cx| {
                        let at = this.at(0.25, 0.3);
                        this.open_menu(at, window, cx);
                    },
                )))
                .child(
                    Button::new("probe-popover", "Popover").on_click(cx.listener(
                        |this, _, window, cx| {
                            let at = this.at(0.55, 0.2);
                            this.open_popover(at, window, cx);
                        },
                    )),
                )
                .child(
                    Button::new("probe-tooltip", "Tooltip").on_click(cx.listener(
                        |this, _, window, cx| {
                            if this.tooltip.is_some() {
                                this.tooltip = None;
                            } else {
                                let at = this.at(0.4, 0.6);
                                this.open_tooltip(at, window, cx);
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(
                    Button::new("probe-hover", "Hover target").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.hover_at = match this.hover_at {
                                Some(_) => None,
                                None => Some(this.at(0.15, 0.8)),
                            };
                            cx.notify();
                        },
                    )),
                )
                .child(
                    Button::new(
                        "probe-occlude",
                        if self.occlude {
                            "Occlude: on"
                        } else {
                            "Occlude: off"
                        },
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.occlude = !this.occlude;
                        say(format!("occlude={}", this.occlude));
                        cx.notify();
                    })),
                )
                .child(div().relative().child(control))
        }
    }

    fn recorder(slot: &Slot) -> impl IntoElement {
        let slot = slot.clone();
        canvas(move |bounds, _, _| slot.set(Some(bounds)), |_, _, _, _| {})
            .absolute()
            .top_0()
            .left_0()
            .size_full()
    }

    impl Render for Probe {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = cx.theme().clone();
            let occlude = self.occlude;
            let graph_origin = self.graph_slot.get().unwrap_or_default().origin;

            let popover = self.popover_at.map(|at| {
                let content = popover_panel(&theme)
                    .when(occlude, |this| this.occlude())
                    .child(SectionCaption::new("Edit property"))
                    .child(
                        div()
                            .relative()
                            .child(self.input.clone())
                            .child(recorder(&self.input_slot)),
                    )
                    .child(recorder(&self.panel_slot));
                div()
                    .absolute()
                    .left(at.x - graph_origin.x)
                    .top(at.y - graph_origin.y)
                    .child(
                        Popover::new("probe-popover", self.popover_open)
                            .trigger(
                                div()
                                    .relative()
                                    .child(Button::new("probe-edit", "Edit").on_click(cx.listener(
                                        |this, _, window, cx| {
                                            say("gpui popover trigger clicked");
                                            if !this.popover_open {
                                                let at = this.popover_at.unwrap_or_default();
                                                this.open_popover(at, window, cx);
                                            }
                                        },
                                    )))
                                    .child(recorder(&self.trigger_slot)),
                            )
                            .content(content)
                            .on_dismiss({
                                let this = cx.entity().downgrade();
                                move |window, cx| {
                                    this.update(cx, |this, cx| {
                                        say("gpui popover dismissed");
                                        this.popover_open = false;
                                        this.popover_dismissed += 1;
                                        window.focus(&this.root_focus, cx);
                                        cx.notify();
                                    })
                                    .ok();
                                }
                            }),
                    )
            });

            let hover = self.hover_at.map(|at| {
                let built = self.tooltips_built.clone();
                div()
                    .id("probe-hover-target")
                    .absolute()
                    .left(at.x - graph_origin.x)
                    .top(at.y - graph_origin.y)
                    .size(px(28.))
                    .rounded(px(14.))
                    .border_2()
                    .border_color(theme.accent)
                    .when(occlude, |this| this.occlude())
                    .tooltip(move |window, cx| {
                        built.set(built.get() + 1);
                        say("gpui hover tooltip built");
                        (Tooltip::text("Hover tooltip over the page", None))(window, cx)
                    })
            });

            let hovered = self.menu_hovered.clone();
            let menu = self.menu.clone().map(|(menu, at)| {
                deferred(
                    anchored().position(at).child(
                        div()
                            .id("probe-menu")
                            .relative()
                            .on_hover(move |over, _, _| hovered.set(*over))
                            .when(occlude, |this| this.occlude())
                            .child(menu)
                            .child(recorder(&self.menu_slot)),
                    ),
                )
                .with_priority(2)
            });

            let tooltip = self.tooltip.clone().map(|(view, at)| {
                deferred(
                    anchored().position(at).child(
                        div()
                            .relative()
                            .child(view)
                            .child(recorder(&self.tooltip_slot)),
                    ),
                )
                .with_priority(3)
            });

            let _ = window;
            typography::BODY
                .apply(div())
                .track_focus(&self.root_focus)
                .size_full()
                .flex()
                .flex_col()
                .bg(theme.deep)
                .text_color(theme.text)
                .child(self.toolbar(cx))
                .child(
                    div()
                        .flex_1()
                        .relative()
                        .child(self.surface.clone())
                        .child(recorder(&self.graph_slot))
                        .children(popover)
                        .children(hover),
                )
                .children(menu)
                .children(tooltip)
        }
    }

    // The automatic run.

    /// Facts read from the window between steps.
    struct Env {
        win: Id,
        content_height: f32,
        window_number: isize,
    }

    async fn wait(cx: &mut AsyncWindowContext, ms: u64) {
        cx.background_executor()
            .timer(Duration::from_millis(ms))
            .await;
    }

    fn base(env: &Env, p: Point<Pixels>) -> Pt {
        let (x, y) = super::to_window_base(f32::from(p.x), f32::from(p.y), env.content_height);
        Pt { x, y }
    }

    async fn click(env: &Env, p: Point<Pixels>, cx: &mut AsyncWindowContext) {
        let at = base(env, p);
        // SAFETY: the window is live while the probe runs, and no update is running.
        unsafe { appkit::mouse(env.win, appkit::LEFT_DOWN, at) };
        wait(cx, 60).await;
        unsafe { appkit::mouse(env.win, appkit::LEFT_UP, at) };
        wait(cx, 400).await;
    }

    async fn right_click(env: &Env, p: Point<Pixels>, cx: &mut AsyncWindowContext) {
        let at = base(env, p);
        // SAFETY: as in `click`.
        unsafe { appkit::mouse(env.win, appkit::RIGHT_DOWN, at) };
        wait(cx, 60).await;
        unsafe { appkit::mouse(env.win, appkit::RIGHT_UP, at) };
        wait(cx, 500).await;
    }

    async fn hover(env: &Env, p: Point<Pixels>, cx: &mut AsyncWindowContext) {
        for dx in [-6., -3., 0., 1., 2.] {
            let at = base(env, point(p.x + px(dx), p.y));
            // SAFETY: as in `click`.
            unsafe { appkit::mouse(env.win, appkit::MOVED, at) };
            wait(cx, 40).await;
        }
    }

    /// Key codes and characters for the keys the probe types.
    fn key_of(name: &str) -> (&'static str, u16) {
        match name {
            "a" => ("a", 0),
            "b" => ("b", 11),
            "c" => ("c", 8),
            "d" => ("d", 2),
            "x" => ("x", 7),
            "y" => ("y", 16),
            "z" => ("z", 6),
            "down" => ("\u{F701}", 125),
            "enter" => ("\r", 36),
            "escape" => ("\u{1b}", 53),
            other => panic!("the probe has no key {other}"),
        }
    }

    async fn press(env: &Env, keys: &[&str], cx: &mut AsyncWindowContext) {
        for name in keys {
            let (chars, code) = key_of(name);
            // SAFETY: as in `click`.
            unsafe { appkit::key(env.win, appkit::KEY_DOWN, chars, code) };
            wait(cx, 30).await;
            unsafe { appkit::key(env.win, appkit::KEY_UP, chars, code) };
            wait(cx, 60).await;
        }
        wait(cx, 300).await;
    }

    fn shoot(options: &ProbeOptions, env: &Env, name: &str) {
        let Some(dir) = &options.shots else {
            return;
        };
        let path = dir.join(format!("{name}.png"));
        let status = std::process::Command::new("screencapture")
            .arg("-x")
            .arg("-o")
            .arg(format!("-l{}", env.window_number))
            .arg(&path)
            .status();
        match status {
            Ok(s) if s.success() => say(format!("shot {}", path.display())),
            other => say(format!("shot {name} failed: {other:?}")),
        }
    }

    type This = WeakEntity<Probe>;

    async fn env(this: &This, cx: &mut AsyncWindowContext) -> Option<Env> {
        this.update_in(cx, |_, window, _| {
            let win = appkit::ns_window(window)?;
            Some(Env {
                win,
                content_height: f32::from(window.viewport_size().height),
                // SAFETY: `win` is this live window.
                window_number: unsafe { appkit::window_number(win) },
            })
        })
        .ok()
        .flatten()
    }

    /// The automatic run. Returns the exit code.
    async fn script(this: This, cx: &mut AsyncWindowContext) -> i32 {
        macro_rules! with {
            ($body:expr) => {
                match this.update_in(cx, $body) {
                    Ok(value) => value,
                    Err(err) => {
                        say(format!("FAIL the probe window went away: {err}"));
                        return 1;
                    }
                }
            };
        }

        // Wait for the page to draw the graph.
        let mut waited = 0;
        while !with!(|this: &mut Probe, _, _| this.rendered) {
            wait(cx, 100).await;
            waited += 100;
            if waited > 20_000 {
                say("FAIL the page did not render");
                return 1;
            }
        }
        with!(|_, window: &mut Window, _| window.activate_window());
        wait(cx, 500).await;
        let Some(mut env) = env(&this, cx).await else {
            say("FAIL no NSWindow");
            return 1;
        };
        let options = with!(|this: &mut Probe, _, _| this.options.clone());

        // SAFETY: the window is live.
        let Some(web) = (unsafe { appkit::find_web_view(env.win) }) else {
            say("FAIL no WKWebView in the window");
            return 1;
        };
        unsafe { appkit::evaluate(web, PAGE_SCRIPT) };
        let mut waited = 0;
        while !with!(|this: &mut Probe, _, _| this.page.installed) {
            wait(cx, 100).await;
            waited += 100;
            if waited > 5_000 {
                say("FAIL the page probe script did not report");
                return 1;
            }
        }
        let (scale, display) = with!(|_, window: &mut Window, cx: &mut Context<Probe>| (
            window.scale_factor(),
            window
                .display(cx)
                .map(|d| format!("{:?} {:?}", d.id(), d.bounds()))
        ));
        say(format!(
            "window number={} content_height={} scale={scale} display={display:?}",
            env.window_number, env.content_height,
        ));
        shoot(&options, &env, "00-graph");
        // SAFETY: the window is live.
        let accepted = unsafe { appkit::accept_mouse_moves(env.win) };
        say(format!(
            "window acceptsMouseMovedEvents was {accepted}; set for the probe's mouse moves"
        ));

        // Controls: with no popup open, the page gets a click and, once clicked, keys.
        // These show the probe can see input reach the page at all.
        let empty = with!(|this: &mut Probe, _, _| this.at(0.9, 0.9));
        let before = with!(|this: &mut Probe, _, _| this.snapshot());
        click(&env, empty, cx).await;
        let got = with!(|this: &mut Probe, _, _| this.page_pressed_since(&before));
        with!(|this: &mut Probe, _, _| this.find(
            "control-page-gets-click",
            got,
            format!("a click on the bare page reached the page: {got}")
        ));
        let before = with!(|this: &mut Probe, _, _| this.snapshot());
        press(&env, &["x"], cx).await;
        let keys = with!(|this: &mut Probe, _, _| this.page_keys_since(&before));
        with!(|this: &mut Probe, _, _| this.find(
            "control-page-gets-keys",
            keys == ["x"],
            format!("after the click, the page received keys {keys:?}")
        ));

        // The way the app will open a menu over the graph: a right click reaches the
        // page, the page reports it, and the app opens the GPUI menu at that point.
        let spot = with!(|this: &mut Probe, _, _| this.at(0.3, 0.4));
        right_click(&env, spot, cx).await;
        let (opened, slot) = with!(|this: &mut Probe, _, _| (
            this.menu.as_ref().map(|(_, at)| *at),
            this.menu_slot.get()
        ));
        let near = opened.is_some_and(|at| {
            (f32::from(at.x) - f32::from(spot.x)).abs() <= 2.
                && (f32::from(at.y) - f32::from(spot.y)).abs() <= 2.
        });
        with!(|this: &mut Probe, _, _| {
            this.find(
            "menu-opens-from-page-right-click",
            near && slot.is_some(),
            format!("a right click at {spot:?} reached the page, which reported it; the GPUI menu opened at {opened:?}, laid out at {slot:?}")
        )
        });
        shoot(&options, &env, "05-menu-from-right-click");
        press(&env, &["escape"], cx).await;

        for occlude in [false, true] {
            let tag = if occlude { "occluded" } else { "plain" };
            with!(move |this: &mut Probe, _, cx: &mut Context<Probe>| {
                this.occlude = occlude;
                say(format!(
                    "--- round {tag}: popups {} wrapped in occlude()",
                    if occlude { "are" } else { "are not" }
                ));
                cx.notify();
            });
            if let Some(code) = menu_round(&this, &env, &options, tag, cx).await {
                return code;
            }
            if let Some(code) = popover_round(&this, &env, &options, tag, cx).await {
                return code;
            }
            if let Some(code) = tooltip_round(&this, &env, &options, tag, cx).await {
                return code;
            }
        }

        // Resize with popups open: a programmatic resize in steps, not a drag.
        let at = with!(|this: &mut Probe, _, _| this.at(0.55, 0.2));
        with!(
            move |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| {
                this.occlude = true;
                this.open_popover(at, window, cx);
                let tip = this.at(0.4, 0.6);
                this.open_tooltip(tip, window, cx);
            }
        );
        wait(cx, 400).await;
        // SAFETY: the window is live.
        let start = unsafe { appkit::frame(env.win) };
        let mut kept = true;
        for (step, (dw, dh)) in [(-120., -80.), (-240., -160.), (80., 40.)]
            .into_iter()
            .enumerate()
        {
            let rect = Rect {
                origin: Pt {
                    x: start.origin.x,
                    y: start.origin.y - dh,
                },
                size: Sz {
                    w: start.size.w + dw,
                    h: start.size.h + dh,
                },
            };
            unsafe { appkit::set_frame(env.win, rect) };
            wait(cx, 350).await;
            let (open, focused, input, panel, tip, graph) = with!(
                |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| (
                    this.popover_open,
                    this.input_focused(window, cx),
                    this.input_slot.get(),
                    this.panel_slot.get(),
                    this.tooltip_slot.get(),
                    this.graph_slot.get()
                )
            );
            say(format!(
                "resize step {step}: popover open={open} input focused={focused} panel={panel:?} input={input:?} tooltip={tip:?} graph={graph:?}"
            ));
            kept &= open && focused && panel.is_some() && tip.is_some();
            shoot(&options, &env, &format!("40-resize-{step}"));
        }
        let before = with!(|this: &mut Probe, _, _| this.snapshot());
        press(&env, &["z"], cx).await;
        let (text, keys) = with!(|this: &mut Probe, _, cx: &mut Context<Probe>| (
            this.input.read(cx).text().to_string(),
            this.page_keys_since(&before)
        ));
        with!(|this: &mut Probe, _, _| {
            this.find(
            "resize-popups-stay",
            kept && text.ends_with('z') && keys.is_empty(),
            format!("over three programmatic resizes the popover stayed open and focused and the tooltip drawn: {kept}; a key after them went to the input (text {text:?}), page keys {keys:?}")
        )
        });
        unsafe { appkit::set_frame(env.win, start) };
        with!(
            |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| {
                this.popover_open = false;
                this.tooltip = None;
                window.focus(&this.root_focus, cx);
                cx.notify();
            }
        );
        wait(cx, 400).await;

        // A second display, if there is one.
        let screens = appkit::screen_frames();
        // SAFETY: the window is live.
        let now = unsafe { appkit::frame(env.win) };
        let other = screens.iter().find(|s| !s.contains(now.centre())).copied();
        say(format!("screens={} window on {:?}", screens.len(), now));
        match other {
            None => with!(|this: &mut Probe, _, _| this.find(
                "second-display",
                false,
                "NOT RUN: only one display is attached"
            )),
            Some(screen) => {
                let target = Rect {
                    origin: Pt {
                        x: screen.origin.x + (screen.size.w - now.size.w).max(0.) / 2.,
                        y: screen.origin.y + (screen.size.h - now.size.h).max(0.) / 2.,
                    },
                    size: now.size,
                };
                unsafe { appkit::set_frame(env.win, target) };
                wait(cx, 1200).await;
                let Some(moved) = self::env(&this, cx).await else {
                    say("FAIL no NSWindow after the move");
                    return 1;
                };
                env = moved;
                let (display, scale) = with!(|_, window: &mut Window, cx: &mut Context<Probe>| (
                    window
                        .display(cx)
                        .map(|d| format!("{:?} {:?}", d.id(), d.bounds())),
                    window.scale_factor()
                ));
                say(format!(
                    "moved to screen {screen:?}: display={display:?} scale={scale}"
                ));
                shoot(&options, &env, "50-display2-graph");
                with!(|this: &mut Probe, _, cx: &mut Context<Probe>| {
                    this.occlude = true;
                    say("--- round second display: popups wrapped in occlude()");
                    cx.notify();
                });
                if let Some(code) = menu_round(&this, &env, &options, "display2", cx).await {
                    return code;
                }
                if let Some(code) = popover_round(&this, &env, &options, "display2", cx).await {
                    return code;
                }
                if let Some(code) = tooltip_round(&this, &env, &options, "display2", cx).await {
                    return code;
                }
            }
        }

        let findings = with!(|this: &mut Probe, _, _| this.findings.clone());
        let (good, bad, unknown) = tally(&findings);
        say(format!(
            "summary as-needed={good} not-as-needed={bad} unknown={unknown}"
        ));
        for finding in &findings {
            say(finding.line());
        }
        say("DONE");
        0
    }

    macro_rules! step {
        ($this:expr, $cx:expr, $body:expr) => {
            match $this.update_in($cx, $body) {
                Ok(value) => value,
                Err(err) => {
                    say(format!("FAIL the probe window went away: {err}"));
                    return Some(1);
                }
            }
        };
    }

    /// The context menu: draws, keys, a click on an item, a click outside on the page.
    async fn menu_round(
        this: &This,
        env: &Env,
        options: &ProbeOptions,
        tag: &'static str,
        cx: &mut AsyncWindowContext,
    ) -> Option<i32> {
        let name = |what: &str| format!("menu-{tag}-{what}");
        // Someone may have used another window meanwhile; the checks want this one key.
        step!(this, cx, |_, window: &mut Window, _| window
            .activate_window());
        wait(cx, 300).await;

        // Open, as a right click over a node would, with the page holding the keyboard.
        // That first click on the bare page is also this round's control: if it does
        // not reach the page, a closing click that does not reach it proves nothing.
        let empty = step!(this, cx, |this: &mut Probe, _, _| this.at(0.9, 0.9));
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, empty, cx).await;
        let page_hears = step!(this, cx, |this: &mut Probe, _, _| this
            .page_pressed_since(&before));
        let open = |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| {
            this.menu_picked.set(None);
            let at = this.at(0.25, 0.3);
            this.open_menu(at, window, cx);
        };
        step!(this, cx, open);
        wait(cx, 400).await;
        let (slot, focus) = step!(
            this,
            cx,
            |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| (
                this.menu_slot.get(),
                this.focus_owner(window, cx)
            )
        );
        let graph = step!(this, cx, |this: &mut Probe, _, _| this.graph_slot.get());
        let over_page = slot
            .zip(graph)
            .is_some_and(|(m, g)| g.contains(&m.origin) && g.contains(&m.bottom_right()));
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("drawn-over-page"),
            over_page,
            format!("menu laid out at {slot:?}, inside the page's slot {graph:?}: {over_page}; GPUI focus on {focus}. Drawing order: see the capture")
        )
        });
        shoot(options, env, &format!("10-menu-{tag}"));

        // Keys: Down, Down, Enter picks the second item, and the page sees none of them.
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        press(env, &["down", "down", "enter"], cx).await;
        let (picked, keys) = step!(this, cx, |this: &mut Probe, _, _| (
            this.menu_picked.get(),
            this.page_keys_since(&before)
        ));
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("keys"),
            picked == Some(1) && keys.is_empty(),
            format!("Down Down Enter picked item {picked:?} (want Some(1)); page keys {keys:?}")
        ));

        // A click on the first item.
        step!(this, cx, open);
        wait(cx, 400).await;
        let slot = step!(this, cx, |this: &mut Probe, _, _| this.menu_slot.get());
        let Some(slot) = slot else {
            say("FAIL the menu was not laid out");
            return Some(1);
        };
        let item = point(slot.origin.x + px(60.), slot.origin.y + px(4. + 13.));
        // The pointer over an item: GPUI must see it there to highlight the item.
        hover(env, item, cx).await;
        wait(cx, 300).await;
        let hovered = step!(this, cx, |this: &mut Probe, _, _| this.menu_hovered.get());
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("hover-reaches-items"),
            hovered,
            format!("mouse moves made in process over a menu item over the page reached GPUI, so the item can show its hover highlight: {hovered}")
        )
        });
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, item, cx).await;
        let (picked, open_now, through, focus) = step!(
            this,
            cx,
            |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| (
                this.menu_picked.get(),
                this.menu.is_some(),
                this.page_pressed_since(&before),
                this.focus_owner(window, cx)
            )
        );
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("click-item"),
            picked == Some(0) && !open_now,
            format!("a click on item 0 picked {picked:?}, menu still open: {open_now}")
        ));
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("click-item-not-on-page"),
            !through,
            format!(
                "the same click also reached the page: {through}; GPUI focus after it: {focus}"
            )
        ));

        // A click outside the menu, on the page.
        step!(this, cx, open);
        wait(cx, 400).await;
        let dismissed = step!(this, cx, |this: &mut Probe, _, _| this.menu_dismissed);
        let empty = step!(this, cx, |this: &mut Probe, _, _| this.at(0.9, 0.9));
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, empty, cx).await;
        let (closed, through) = step!(this, cx, |this: &mut Probe, _, _| (
            this.menu.is_none() && this.menu_dismissed > dismissed,
            this.page_pressed_since(&before)
        ));
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("outside-click-on-page-dismisses"),
            closed,
            format!("a click on the page outside the menu closed it: {closed}; the page also received that click: {through}")
        )
        });
        // Decided (ADR-0011): that click only closes the menu.
        step!(this, cx, |this: &mut Probe, _, _| {
            this.record(
            name("outside-click-not-on-page"),
            page_hears.then_some(closed && !through),
            format!("the click that closed the menu reached the page (a mousedown, canvasClick or nodeClick): {through}; control: a click on the bare page in this round reached it: {page_hears}")
        )
        });

        // Escape.
        step!(this, cx, open);
        wait(cx, 400).await;
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        press(env, &["escape"], cx).await;
        let (closed, keys) = step!(this, cx, |this: &mut Probe, _, _| (
            this.menu.is_none(),
            this.page_keys_since(&before)
        ));
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("escape-dismisses"),
            closed && keys.is_empty(),
            format!("Escape closed the menu: {closed}; page keys {keys:?}")
        ));
        None
    }

    /// The popover with a text input: draws, typing, a click into the input, a click
    /// outside on the page, Escape.
    async fn popover_round(
        this: &This,
        env: &Env,
        options: &ProbeOptions,
        tag: &'static str,
        cx: &mut AsyncWindowContext,
    ) -> Option<i32> {
        let name = |what: &str| format!("popover-{tag}-{what}");
        step!(this, cx, |_, window: &mut Window, _| window
            .activate_window());
        wait(cx, 300).await;
        // The first click on the bare page is this round's control, as in the menu's.
        let empty = step!(this, cx, |this: &mut Probe, _, _| this.at(0.9, 0.9));
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, empty, cx).await;
        let page_hears = step!(this, cx, |this: &mut Probe, _, _| this
            .page_pressed_since(&before));
        let open = |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| {
            let at = this.at(0.55, 0.2);
            this.input.update(cx, |input, cx| {
                *input = TextInput::new(cx).placeholder("Property value");
            });
            this.open_popover(at, window, cx);
        };
        step!(this, cx, open);
        wait(cx, 400).await;
        let (panel, focus, graph) = step!(
            this,
            cx,
            |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| (
                this.panel_slot.get(),
                this.focus_owner(window, cx),
                this.graph_slot.get()
            )
        );
        let over_page = panel
            .zip(graph)
            .is_some_and(|(p, g)| g.contains(&p.origin) && g.contains(&p.bottom_right()));
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("drawn-over-page"),
            over_page,
            format!("panel laid out at {panel:?}, inside the page's slot: {over_page}; GPUI focus on {focus}. Drawing order: see the capture")
        )
        });
        let trigger = step!(this, cx, |this: &mut Probe, _, _| this.trigger_slot.get());
        let visible = panel.zip(trigger).is_some_and(|(p, t)| !p.intersects(&t));
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("trigger-visible"),
            visible,
            format!(
                "the panel at {panel:?} leaves its trigger at {trigger:?} uncovered: {visible}"
            )
        ));

        // Typing.
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        press(env, &["a", "b", "c"], cx).await;
        let (text, keys) = step!(this, cx, |this: &mut Probe, _, cx: &mut Context<Probe>| (
            this.input.read(cx).text().to_string(),
            this.page_keys_since(&before)
        ));
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("typing"),
            text == "abc" && keys.is_empty(),
            format!("typed a b c: input holds {text:?}; page keys {keys:?}")
        ));
        shoot(options, env, &format!("20-popover-{tag}"));

        // A click into the input, then a key.
        let input = step!(this, cx, |this: &mut Probe, _, _| this.input_slot.get());
        let Some(input) = input else {
            say("FAIL the input was not laid out");
            return Some(1);
        };
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, input.center(), cx).await;
        let (through, focus) = step!(
            this,
            cx,
            |this: &mut Probe, window: &mut Window, cx: &mut Context<Probe>| (
                this.page_pressed_since(&before),
                this.focus_owner(window, cx)
            )
        );
        press(env, &["d"], cx).await;
        let (text, keys, still_open) =
            step!(this, cx, |this: &mut Probe, _, cx: &mut Context<Probe>| (
                this.input.read(cx).text().to_string(),
                this.page_keys_since(&before),
                this.popover_open
            ));
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("click-into-input-keeps-keys"),
            !through && text.ends_with('d') && keys.is_empty(),
            format!("a click in the input reached the page: {through}; GPUI focus after it: {focus}; then d: input {text:?}, page keys {keys:?}, popover open: {still_open}")
        )
        });

        // A click outside, on the page.
        step!(this, cx, |this: &mut Probe,
                         window: &mut Window,
                         cx: &mut Context<Probe>| {
            if !this.popover_open {
                let at = this.at(0.55, 0.2);
                this.open_popover(at, window, cx);
            }
        });
        wait(cx, 300).await;
        let dismissed = step!(this, cx, |this: &mut Probe, _, _| this.popover_dismissed);
        let empty = step!(this, cx, |this: &mut Probe, _, _| this.at(0.9, 0.9));
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, empty, cx).await;
        let (closed, through) = step!(this, cx, |this: &mut Probe, _, _| (
            !this.popover_open && this.popover_dismissed > dismissed,
            this.page_pressed_since(&before)
        ));
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("outside-click-on-page-dismisses"),
            closed,
            format!("a click on the page outside the popover closed it: {closed}; the page also received that click: {through}")
        )
        });
        step!(this, cx, |this: &mut Probe, _, _| {
            this.record(
            name("outside-click-not-on-page"),
            page_hears.then_some(closed && !through),
            format!("the click that closed the popover reached the page (a mousedown, canvasClick or nodeClick): {through}; control: a click on the bare page in this round reached it: {page_hears}")
        )
        });

        // Escape with the focus in the input.
        step!(this, cx, open);
        wait(cx, 300).await;
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        press(env, &["escape"], cx).await;
        let (closed, keys) = step!(this, cx, |this: &mut Probe, _, _| (
            !this.popover_open,
            this.page_keys_since(&before)
        ));
        step!(this, cx, |this: &mut Probe, _, _| this.find(
            name("escape-dismisses"),
            closed && keys.is_empty(),
            format!("Escape in the input closed the popover: {closed}; page keys {keys:?}")
        ));
        step!(this, cx, |this: &mut Probe,
                         window: &mut Window,
                         cx: &mut Context<Probe>| {
            this.popover_at = None;
            this.popover_open = false;
            window.focus(&this.root_focus, cx);
            cx.notify();
        });
        None
    }

    /// The tooltip: shown by the app at a point, as a page hover would ask for, and
    /// GPUI's own hover tooltip on an element over the page.
    async fn tooltip_round(
        this: &This,
        env: &Env,
        options: &ProbeOptions,
        tag: &'static str,
        cx: &mut AsyncWindowContext,
    ) -> Option<i32> {
        let name = |what: &str| format!("tooltip-{tag}-{what}");
        step!(this, cx, |_, window: &mut Window, _| window
            .activate_window());
        wait(cx, 300).await;
        step!(this, cx, |this: &mut Probe,
                         window: &mut Window,
                         cx: &mut Context<Probe>| {
            let at = this.at(0.4, 0.6);
            this.open_tooltip(at, window, cx);
        });
        wait(cx, 400).await;
        let (tip, graph) = step!(this, cx, |this: &mut Probe, _, _| (
            this.tooltip_slot.get(),
            this.graph_slot.get()
        ));
        let over_page = tip
            .zip(graph)
            .is_some_and(|(t, g)| g.contains(&t.origin) && g.contains(&t.bottom_right()));
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("drawn-over-page"),
            over_page,
            format!("tooltip laid out at {tip:?}, inside the page's slot: {over_page}. Drawing order: see the capture")
        )
        });
        shoot(options, env, &format!("30-tooltip-{tag}"));

        // A click on the tooltip should fall through to the page: it is not interactive.
        let Some(tip) = tip else {
            say("FAIL the tooltip was not laid out");
            return Some(1);
        };
        let before = step!(this, cx, |this: &mut Probe, _, _| this.snapshot());
        click(env, tip.center(), cx).await;
        let through = step!(this, cx, |this: &mut Probe, _, _| this
            .page_pressed_since(&before));
        // SAFETY: the window is live.
        let key = unsafe { appkit::is_key(env.win) };
        step!(this, cx, |this: &mut Probe, _, _| {
            this.find(
            name("click-falls-through"),
            through,
            format!("a click on the tooltip reached the page beneath: {through}; the window was the key window: {key}")
        )
        });
        step!(this, cx, |this: &mut Probe, _, cx: &mut Context<Probe>| {
            this.tooltip = None;
            cx.notify();
        });

        // Control: GPUI's hover tooltip on an element off the page, in the toolbar.
        // If this one does not show either, the probe's mouse moves do not drive
        // GPUI's hover at all, and the check over the page says nothing.
        let (control, built) = step!(this, cx, |this: &mut Probe, _, _| (
            this.control_slot.get(),
            this.tooltips_built.get()
        ));
        let mut control_shown = false;
        if let Some(control) = control {
            hover(env, control.center(), cx).await;
            wait(cx, 1200).await;
            control_shown = step!(this, cx, |this: &mut Probe, _, _| this.tooltips_built.get()
                > built);
            step!(this, cx, |this: &mut Probe, _, _| {
                this.record(
                name("hover-control-off-page"),
                control_shown.then_some(true),
                format!("control: mouse moves made in process over a GPUI element off the page showed its hover tooltip: {control_shown}")
            )
            });
            let away = step!(this, cx, |this: &mut Probe, _, _| this.at(0.9, 0.1));
            hover(env, away, cx).await;
            wait(cx, 300).await;
        }

        // GPUI's hover tooltip on an element over the page.
        step!(this, cx, |this: &mut Probe, _, cx: &mut Context<Probe>| {
            this.hover_at = Some(this.at(0.15, 0.8));
            cx.notify();
        });
        wait(cx, 300).await;
        let (target, built) = step!(this, cx, |this: &mut Probe, _, _| (
            this.hover_at,
            this.tooltips_built.get()
        ));
        let target = target.unwrap_or_default();
        hover(env, point(target.x + px(14.), target.y + px(14.)), cx).await;
        wait(cx, 1200).await;
        shoot(options, env, &format!("31-hover-tooltip-{tag}"));
        let shown = step!(this, cx, |this: &mut Probe, _, _| this.tooltips_built.get()
            > built);
        // Without a working control, a tooltip that did not show proves nothing.
        let verdict = (control_shown || shown).then_some(shown);
        step!(this, cx, |this: &mut Probe, _, _| {
            this.record(
            name("hover-shows"),
            verdict,
            format!("mouse moves made in process over a GPUI element over the page showed its hover tooltip: {shown}; the control showed: {control_shown}")
        )
        });
        // Move away, so the hover tooltip goes before the next round.
        let away = step!(this, cx, |this: &mut Probe, _, cx: &mut Context<Probe>| {
            this.hover_at = None;
            cx.notify();
            this.at(0.9, 0.1)
        });
        hover(env, away, cx).await;
        wait(cx, 300).await;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(flags: &[&str]) -> Result<ProbeOptions, String> {
        let mut options = ProbeOptions::default();
        let mut rest = flags.iter().map(|f| f.to_string());
        while let Some(flag) = rest.next() {
            options.parse_flag(&flag, &mut rest)?;
        }
        Ok(options)
    }

    #[test]
    fn probe_flags_parse() {
        assert_eq!(parse(&["--popup-probe"]), Ok(ProbeOptions::default()));
        assert_eq!(
            parse(&[
                "--popup-probe",
                "--popup-probe-manual",
                "--popup-probe-shots",
                "shots"
            ]),
            Ok(ProbeOptions {
                manual: true,
                shots: Some(PathBuf::from("shots")),
            })
        );
        assert!(parse(&["--popup-probe-shots"]).is_err());
        assert!(parse(&["--popup-probe-everything"]).is_err());
    }

    #[test]
    fn page_reports_parse() {
        assert_eq!(
            parse_page_event(r#"probe:{"ev":"keydown","key":"x"}"#),
            Some(PageEvent::Keydown { key: "x".into() })
        );
        assert_eq!(
            parse_page_event(r#"probe:{"ev":"mousedown","x":10,"y":20.5,"button":0}"#),
            Some(PageEvent::Mousedown {
                x: 10.,
                y: 20.5,
                button: 0
            })
        );
        assert_eq!(
            parse_page_event(r#"probe:{"ev":"installed","focused":false}"#),
            Some(PageEvent::Installed { focused: false })
        );
        assert_eq!(
            parse_page_event(r#"probe:{"ev":"blur"}"#),
            Some(PageEvent::Blur)
        );
        // Real page errors are not probe reports.
        assert_eq!(parse_page_event("ReferenceError: x is not defined"), None);
        assert_eq!(parse_page_event("probe:not json"), None);
    }

    #[test]
    fn the_page_script_reports_through_the_error_channel_with_the_prefix() {
        assert!(PAGE_SCRIPT.contains("t: 'error', message: "));
        // The bridge reads it as its own error message, prefix and all.
        let raw = serde_json::json!({ "t": "error", "message": "probe:{\"ev\":\"blur\"}" });
        let crate::graph::bridge::FromPage::Error { message } =
            crate::graph::bridge::parse(&raw.to_string())
        else {
            panic!("a probe report is a bridge error message");
        };
        assert_eq!(parse_page_event(&message), Some(PageEvent::Blur));
        assert!(PAGE_SCRIPT.contains(&format!("'{PAGE_PREFIX}'")));
        for event in [
            "mousedown",
            "mouseup",
            "keydown",
            "contextmenu",
            "installed",
        ] {
            assert!(PAGE_SCRIPT.contains(event), "{event}");
        }
    }

    #[test]
    fn window_points_flip_to_appkit_base_coordinates() {
        assert_eq!(to_window_base(10., 0., 700.), (10., 700.));
        assert_eq!(to_window_base(10., 700., 700.), (10., 0.));
        assert_eq!(to_window_base(0., 200., 700.), (0., 500.));
    }

    #[test]
    fn findings_are_tallied_and_printed() {
        let findings = vec![
            Finding {
                name: "a".into(),
                as_needed: Some(true),
                detail: "fine".into(),
            },
            Finding {
                name: "b".into(),
                as_needed: Some(false),
                detail: "not fine".into(),
            },
            Finding {
                name: "c".into(),
                as_needed: None,
                detail: "cannot tell".into(),
            },
        ];
        assert_eq!(tally(&findings), (1, 1, 1));
        assert_eq!(findings[0].line(), "check a as-needed=yes fine");
        assert_eq!(findings[1].line(), "check b as-needed=NO not fine");
        assert_eq!(findings[2].line(), "check c as-needed=unknown cannot tell");
    }
}
