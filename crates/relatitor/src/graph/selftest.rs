//! The graph surface self-test: `relatitor --selftest`.
//!
//! A port of the spike's self-test (`spikes/nvl-gpui-desktop`). It opens a window with
//! a side panel and a [`GraphSurface`], drives the page through the bridge, prints one
//! `SELFTEST` line per stage and exits. It needs a GUI session: the window must be on
//! screen, so it cannot run headless or in CI.
//!
//! Exit codes, as in the spike:
//!
//! | Code | Meaning |
//! |---|---|
//! | 0 | `SELFTEST PASS` |
//! | 2 | timeout |
//! | 3 | a page error, including a content security policy violation |
//! | 4 | blank render |
//! | 5 | the web view is not aligned with its slot, or not hidden or shown with it |
//! | 6 | a bad acknowledgement |
//! | 7 | the offline check failed |
//! | 8 | the real drag handler did not fire |
//!
//! The spike's inspector and draw-mode stages are not ported: the app has no inspector
//! yet, and drawing relationships belongs to editing. Stages added here: a window
//! resize, a theme switch in both directions, and hiding and showing the surface.

use std::io::Write as _;
use std::time::{Duration, Instant};

use gpui::{
    App, Bounds, Context, Entity, IntoElement, Render, Subscription, Task, TaskExt as _,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};

use super::bridge::{FromJs, ToJs};
use super::{GraphSurface, SelfTestOptions as Options, SurfaceOptions};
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
}

/// How far the web view may be from its slot, in logical pixels.
pub const TOLERANCE: f64 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Ready,
    Rendered,
    NodeClick,
    AddAck,
    FitAck,
    Moved,
    PanelResize,
    WindowResize,
    ThemeOther,
    ThemeBack,
    Hidden,
    Shown,
    Offline,
    Done,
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

/// Opens the self-test window. The process exits when the test ends.
pub fn open_window(options: Options, cx: &mut App) {
    let started = Instant::now();
    println!(
        "SELFTEST start sabotage={} timeout={:?}",
        options.sabotage, options.timeout
    );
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
    recheck: Option<Task<()>>,
    _events: Subscription,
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
        };
        let surface = cx.new(|cx| GraphSurface::new(surface_options, window, cx));
        let events = cx.subscribe_in(&surface, window, |this, _, msg, window, cx| {
            this.on_message(msg, window, cx)
        });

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

        Self {
            options,
            started,
            surface,
            stage: Stage::Ready,
            panel_wide: false,
            graph_shown: true,
            sent_at: None,
            resize_from: (0., 0.),
            recheck: None,
            _events: events,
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

    fn on_message(&mut self, msg: &FromJs, window: &mut Window, cx: &mut Context<Self>) {
        let stage = self.stage;
        match msg {
            FromJs::Error { msg } => fail(
                exit::PAGE_ERROR,
                format!("js error at stage={stage:?}: {msg}"),
            ),
            FromJs::Ready { w, h, webgl2, .. } if stage == Stage::Ready => {
                st(format!(
                    "ready webgl2={webgl2} page={w}x{h} t={}ms",
                    self.ms()
                ));
                self.stage = Stage::Rendered;
            }
            FromJs::Rendered {
                node_count,
                rel_count,
                non_blank,
                colours,
                why,
            } if stage == Stage::Rendered => {
                st(format!(
                    "rendered nodes={node_count} rels={rel_count} nonBlank={non_blank} colours={colours} via={why} t={}ms",
                    self.ms()
                ));
                if !non_blank {
                    fail(exit::BLANK, "blank render");
                }
                let expected = self.surface.read(cx).graph().nodes.len();
                if *node_count != expected {
                    fail(
                        exit::BAD_ACK,
                        format!("the page drew {node_count} nodes, Rust holds {expected}"),
                    );
                }
                self.stage = Stage::NodeClick;
            }
            FromJs::NodeClick { id, synthetic, .. } if stage == Stage::NodeClick => {
                st(format!("rx nodeClick id={id} synthetic={synthetic}"));
                st("tx addNodeAndRel");
                self.stage = Stage::AddAck;
                self.sent_at = Some(Instant::now());
                let from = id.clone();
                self.surface
                    .update(cx, |surface, _| surface.add_node_and_rel(&from));
            }
            FromJs::Ack {
                cmd, ok, detail, ..
            } => self.on_ack(cmd, *ok, detail, window, cx),
            FromJs::NodesMoved {
                positions,
                synthetic,
            } if stage == Stage::Moved => {
                let ids: Vec<&str> = positions.iter().map(|p| p.id.as_str()).collect();
                st(format!("rx nodesMoved ids={ids:?} path={synthetic}"));
                if synthetic != "dom-events" && !self.options.allow_drag_fallback {
                    fail(
                        exit::NO_DRAG,
                        format!(
                            "drag: the real DragNodeInteraction onDragEnd did not fire (path={synthetic}); pass --selftest-allow-drag-fallback to accept"
                        ),
                    );
                }
                // Change the GPUI layout: the side panel widens, the slot narrows.
                self.resize_from = self.surface.read(cx).page_size().unwrap_or_default();
                self.panel_wide = true;
                self.stage = Stage::PanelResize;
                cx.notify();
            }
            FromJs::Resized { w, h }
                if matches!(stage, Stage::PanelResize | Stage::WindowResize)
                    && (!near(*w, self.resize_from.0) || !near(*h, self.resize_from.1)) =>
            {
                self.check_alignment(false, window, cx);
            }
            FromJs::Resources { origin, names } if stage == Stage::Offline => {
                self.check_offline(origin, names, cx)
            }
            _ => {}
        }
    }

    fn on_ack(
        &mut self,
        cmd: &str,
        ok: bool,
        detail: &serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (self.stage, cmd) {
            (Stage::AddAck, "addNodeAndRel") => {
                if !ok {
                    fail(exit::BAD_ACK, format!("addNodeAndRel ack not ok: {detail}"));
                }
                let held = self.surface.read(cx).graph().nodes.len();
                if detail["nodes"] != held {
                    fail(
                        exit::BAD_ACK,
                        format!(
                            "the page holds {} nodes, Rust holds {held}",
                            detail["nodes"]
                        ),
                    );
                }
                st(format!(
                    "ack addNodeAndRel ok nodes={} rels={} rtt_ms={:.2}",
                    detail["nodes"],
                    detail["rels"],
                    self.rtt()
                ));
                st("tx fit");
                self.stage = Stage::FitAck;
                self.sent_at = Some(Instant::now());
                self.surface.update(cx, |surface, _| surface.fit());
            }
            (Stage::FitAck, "fit") => {
                if !ok {
                    fail(exit::BAD_ACK, format!("fit ack not ok: {detail}"));
                }
                st(format!("ack fit ok rtt_ms={:.2}", self.rtt()));
                self.stage = Stage::Moved;
                // Let fit's zoom animation settle before the synthetic drag.
                self.after(Duration::from_millis(700), window, cx, |this, _, cx| {
                    this.surface.update(cx, |surface, _| {
                        let req_id = surface.next_req();
                        surface.send(ToJs::SelftestDrag { req_id });
                    });
                });
            }
            (Stage::ThemeOther | Stage::ThemeBack, "theme") => {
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
                    self.after(
                        Duration::from_millis(500),
                        window,
                        cx,
                        |this, window, cx| this.check_hidden(window, cx),
                    );
                }
            }
            _ => {}
        }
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
        let frame_ok = frame.is_some_and(|f| {
            f.visible && near(f.x, sx) && near(f.y, sy) && near(f.w, sw) && near(f.h, sh)
        });
        let frame_s = frame.map_or("view=unreadable".to_string(), |f| {
            format!("view={}x{}@{},{} visible={}", f.w, f.h, f.x, f.y, f.visible)
        });
        let what = match self.stage {
            Stage::PanelResize => "resize panel",
            Stage::WindowResize => "resize window",
            _ => "shown",
        };
        if near(w, sw) && near(h, sh) && frame_ok {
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
                self.stage = Stage::Offline;
                self.surface
                    .update(cx, |surface, _| surface.send(ToJs::OfflineReport));
            }
            _ => {}
        }
    }

    fn check_hidden(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frame = self.surface.read(cx).view_frame();
        match frame {
            Some(f) if !f.visible => st("hidden ok view visible=false"),
            other => fail(
                exit::MISALIGNED,
                format!("the web view is still shown after its surface was hidden: {other:?}"),
            ),
        }
        self.resize_from = self.surface.read(cx).page_size().unwrap_or_default();
        self.stage = Stage::Shown;
        self.graph_shown = true;
        cx.notify();
        self.after(
            Duration::from_millis(500),
            window,
            cx,
            |this, window, cx| this.check_alignment(false, window, cx),
        );
    }

    fn check_offline(&mut self, origin: &str, names: &[String], cx: &mut Context<Self>) {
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
            .child(format!("Graph surface self-test: {:?}", self.stage));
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
    fn exit_codes_match_the_spike() {
        assert_eq!(
            [
                exit::PASS,
                exit::TIMEOUT,
                exit::PAGE_ERROR,
                exit::BLANK,
                exit::MISALIGNED,
                exit::BAD_ACK,
                exit::OFFLINE,
                exit::NO_DRAG
            ],
            [0, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn alignment_tolerance_is_two_pixels() {
        assert!(near(100., 102.));
        assert!(near(100., 98.));
        assert!(!near(100., 102.5));
    }
}
