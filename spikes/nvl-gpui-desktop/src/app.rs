//! The GPUI side: sidebar, inspector, graph slot, message pump and the self-test stage machine.
use crate::Config;
use crate::assets;
use crate::bridge::{FromJs, ToJs};
use crate::host::{self, GraphHost, HostOptions};
use futures::{StreamExt as _, channel::mpsc};
use gpui::{
    Bounds, Context, Pixels, SharedString, Task, Window, canvas, div, prelude::*, px, rgb,
};
use serde_json::json;
use std::cell::Cell;
use std::io::Write as _;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    Ready,
    Rendered,
    NodeClick,
    Inspector,
    AddAck,
    FitAck,
    Moved,
    Resize,
    DrawOn,
    DrawOff,
    Offline,
    Done,
}

pub struct GraphApp {
    cfg: Config,
    host: Box<dyn GraphHost>,
    sidebar_wide: bool,
    /// Real-input pass: a GPUI focus target, to check that focus can be taken back from the web view.
    sidebar_focus: gpui::FocusHandle,
    draw_mode: bool,
    inspector: String,
    events: Vec<String>,
    next_req: u64,
    /// Commands wait here until the page has posted `ready` (nvlBridge exists).
    ready: bool,
    outbox: Vec<ToJs>,
    added: u64,
    selected: Option<String>,
    /// Graph-slot bounds recorded by a canvas() probe each frame (logical px).
    slot: Rc<Cell<Option<Bounds<Pixels>>>>,
    page_size: Option<(f64, f64)>,
    // self-test
    stage: Rc<Cell<Stage>>,
    sent_at: Option<Instant>,
    resize_from_w: f64,
    resize_recheck: Option<Task<()>>,
    _pump: Task<()>,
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

impl GraphApp {
    pub fn new(cfg: Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = mpsc::unbounded::<String>();
        let init_script = format!(
            "window.__RELATITOR = {};",
            json!({ "selftest": cfg.selftest, "sabotage": cfg.sabotage, "mode": format!("{:?}", cfg.host).to_lowercase() })
        );
        let host = host::create(
            HostOptions { kind: cfg.host, init_script, devtools: cfg!(debug_assertions) },
            tx,
            window,
            cx,
        )
        .expect("create graph host");
        println!("host={} url={}", host.name(), assets::start_url());

        let pump = cx.spawn(async move |this, cx| {
            while let Some(raw) = rx.next().await {
                if this.update(cx, |this, cx| this.on_message(&raw, cx)).is_err() {
                    break;
                }
            }
        });

        if cfg.demo {
            let b = window.bounds();
            println!("DEMO window x={} y={} w={} h={}", f64::from(b.origin.x), f64::from(b.origin.y), f64::from(b.size.width), f64::from(b.size.height));
            cx.spawn(async move |this, cx| {
                let ex = cx.background_executor().clone();
                let wait = |ms| ex.timer(Duration::from_millis(ms));
                wait(3000).await;
                println!("DEMO idle");
                wait(1500).await;
                this.update(cx, |this, cx| { this.add_node_and_rel(); this.add_node_and_rel(); this.fit(); cx.notify(); }).ok();
                wait(1500).await;
                println!("DEMO added");
                wait(1500).await;
                this.update(cx, |this, cx| { this.sidebar_wide = true; cx.notify(); }).ok();
                wait(1500).await;
                println!("DEMO widened");
                let _ = std::io::stdout().flush();
                wait(1500).await;
                std::process::exit(0);
            })
            .detach();
        }

        let stage = Rc::new(Cell::new(Stage::Ready));
        if cfg.selftest {
            let timeout = cfg.timeout;
            let stage = stage.clone();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(timeout).await;
                fail(2, format!("timeout at stage={:?} after {:?}", stage.get(), timeout));
            })
            .detach();
        }

        Self {
            cfg,
            host,
            sidebar_wide: false,
            sidebar_focus: cx.focus_handle(),
            draw_mode: false,
            inspector: "(click a node)".into(),
            events: Vec::new(),
            next_req: 1,
            ready: false,
            outbox: Vec::new(),
            added: 0,
            selected: None,
            slot: Rc::new(Cell::new(None)),
            page_size: None,
            stage,
            sent_at: None,
            resize_from_w: 0.0,
            resize_recheck: None,
            _pump: pump,
        }
    }

    fn send(&mut self, msg: ToJs) {
        if !self.ready {
            println!("queued until ready: {msg:?}");
            self.outbox.push(msg);
            return;
        }
        if let Err(e) = self.host.post(&msg.script()) {
            println!("post failed: {e:#}");
        }
    }

    fn req(&mut self) -> u64 {
        let r = self.next_req;
        self.next_req += 1;
        r
    }

    fn log_event(&mut self, s: String) {
        println!("rx {s}");
        self.events.push(s);
        if self.events.len() > 50 {
            self.events.remove(0);
        }
    }

    fn add_node_and_rel(&mut self) {
        self.added += 1;
        let id = format!("n{}", self.added);
        let from = self.selected.clone().unwrap_or_else(|| "p1".into());
        let req_id = self.req();
        self.send(ToJs::AddNodeAndRel {
            id: id.clone(),
            node: json!({ "id": id, "labels": ["New"], "properties": { "name": format!("New {}", self.added) } }),
            rel: json!({ "id": format!("e{}", self.added), "from": from, "to": id, "type": "LINKS_TO" }),
            req_id,
        });
    }

    fn fit(&mut self) {
        let req_id = self.req();
        self.send(ToJs::Fit { req_id });
    }

    fn selftest(&self) -> bool {
        self.cfg.selftest
    }

    fn on_message(&mut self, raw: &str, cx: &mut Context<Self>) {
        let msg: FromJs = match serde_json::from_str(raw) {
            Ok(m) => m,
            Err(e) => {
                println!("bad message ({e}): {raw}");
                return;
            }
        };
        let stage = self.stage.get();
        match msg {
            FromJs::Ready { w, h, webgl2, href } => {
                self.page_size = Some((w, h));
                self.log_event(format!("ready {w}x{h} webgl2={webgl2} href={href}"));
                if self.ready {
                    // Spike limit: page state (graph, positions) is not replayed after a reload.
                    println!("WARNING page posted ready again (reload/crash?): page-side graph state was lost");
                }
                self.ready = true;
                for m in std::mem::take(&mut self.outbox) {
                    self.send(m);
                }
                if self.selftest() && stage == Stage::Ready {
                    st(format!("ready webgl2={webgl2} page={w}x{h} t={}ms", self.cfg.started.elapsed().as_millis()));
                    self.stage.set(Stage::Rendered);
                }
            }
            FromJs::Rendered { node_count, rel_count, non_blank, colours, why } => {
                self.log_event(format!("rendered nodes={node_count} rels={rel_count} nonBlank={non_blank} colours={colours} via={why}"));
                if self.selftest() && stage == Stage::Rendered {
                    st(format!("rendered nodes={node_count} rels={rel_count} nonBlank={non_blank} colours={colours} via={why} t={}ms", self.cfg.started.elapsed().as_millis()));
                    if !non_blank {
                        fail(4, "blank render");
                    }
                    self.stage.set(Stage::NodeClick);
                }
            }
            FromJs::NodeClick { id, labels, properties, synthetic } => {
                self.selected = Some(id.clone());
                self.inspector = serde_json::to_string_pretty(&json!({ "nodeClick": { "id": id, "labels": labels, "properties": properties, "synthetic": synthetic } })).unwrap();
                self.log_event(format!("nodeClick id={id} synthetic={synthetic}"));
                if self.selftest() && stage == Stage::NodeClick {
                    st(format!("rx nodeClick id={id} synthetic={synthetic}"));
                    self.stage.set(Stage::Inspector);
                }
            }
            FromJs::CanvasClick => {
                self.selected = None;
                self.log_event("canvasClick".into());
            }
            FromJs::NodesMoved { positions, synthetic } => {
                self.inspector = serde_json::to_string_pretty(&json!({ "nodesMoved": { "positions": positions, "synthetic": synthetic } })).unwrap();
                let ids: Vec<_> = positions.iter().map(|p| p.id.as_str()).collect();
                self.log_event(format!("nodesMoved {ids:?} synthetic={synthetic}"));
                if self.selftest() && stage == Stage::Moved {
                    st(format!("rx nodesMoved ids={ids:?} path={synthetic}"));
                    if synthetic != "dom-events" && !self.cfg.allow_drag_fallback {
                        fail(8, format!("drag: real DragNodeInteraction onDragEnd did not fire (path={synthetic}); pass --selftest-allow-drag-fallback to accept"));
                    }
                    // Stage 7: change GPUI layout and check the page follows it.
                    self.resize_from_w = self.page_size.map(|p| p.0).unwrap_or(0.0);
                    self.sidebar_wide = !self.sidebar_wide;
                    self.stage.set(Stage::Resize);
                }
            }
            FromJs::Key { key, meta, ctrl, shift, alt } => {
                self.log_event(format!("page key {key:?} meta={meta} ctrl={ctrl} shift={shift} alt={alt}"));
            }
            FromJs::DrawEnded { rel, node } => {
                self.inspector = serde_json::to_string_pretty(&json!({ "drawEnded": { "rel": rel, "node": node } })).unwrap();
                self.log_event(format!("drawEnded rel={rel} node={node}"));
            }
            FromJs::Resized { w, h } => {
                self.page_size = Some((w, h));
                self.log_event(format!("resized {w}x{h} slot={:?}", self.slot.get().map(|b| b.size)));
                if self.selftest() && stage == Stage::Resize && (w - self.resize_from_w).abs() > 2.0 {
                    self.check_resize(false, cx);
                }
            }
            FromJs::Ack { cmd, req_id, ok, detail } => {
                let rtt = self.sent_at.take().map(|t| t.elapsed().as_secs_f64() * 1000.0);
                self.log_event(format!("ack {cmd} req={req_id:?} ok={ok} {detail}"));
                if cmd == "mode" && ok {
                    self.draw_mode = detail["mode"] == "draw";
                }
                if !self.selftest() {
                    if !ok {
                        println!("command {cmd} failed: {detail}");
                    }
                } else if (stage == Stage::DrawOn || stage == Stage::DrawOff) && cmd == "mode" {
                    let want = if stage == Stage::DrawOn { "draw" } else { "select" };
                    if !ok || detail["mode"] != want {
                        fail(6, format!("mode {want} ack not ok: {detail}"));
                    }
                    st(format!("ack mode {want} ok layout={} draw={} drag={} rtt_ms={:.2}", detail["layout"], detail["draw"], detail["drag"], rtt.unwrap_or(-1.0)));
                    if stage == Stage::DrawOn {
                        self.stage.set(Stage::DrawOff);
                        self.sent_at = Some(Instant::now());
                        let req_id = self.req();
                        self.send(ToJs::Mode { value: "select".into(), req_id });
                    } else {
                        self.stage.set(Stage::Offline);
                        self.send(ToJs::OfflineReport);
                    }
                } else if stage == Stage::AddAck && cmd == "addNodeAndRel" {
                    if !ok {
                        fail(6, format!("addNodeAndRel ack not ok: {detail}"));
                    }
                    st(format!("ack addNodeAndRel ok nodes={} rels={} rtt_ms={:.2}", detail["nodes"], detail["rels"], rtt.unwrap_or(-1.0)));
                    st("tx fit");
                    self.stage.set(Stage::FitAck);
                    self.sent_at = Some(Instant::now());
                    self.fit();
                } else if stage == Stage::FitAck && cmd == "fit" {
                    st(format!("ack fit ok rtt_ms={:.2}", rtt.unwrap_or(-1.0)));
                    self.stage.set(Stage::Moved);
                    // Give fit's zoom animation a moment before the synthetic drag.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(700)).await;
                        this.update(cx, |this, _| {
                            let req_id = this.req();
                            this.send(ToJs::SelftestDrag { req_id });
                        })
                        .ok();
                    })
                    .detach();
                }
            }
            FromJs::Resources { origin, names } => {
                self.log_event(format!("resources origin={origin} {names:?}"));
                if self.selftest() && stage == Stage::Offline {
                    let prefix = assets::origin_prefix();
                    let foreign: Vec<_> = names.iter().filter(|n| !n.starts_with(&prefix)).collect();
                    let (e404, blocked) = (assets::ASSET_404S.load(Ordering::SeqCst), assets::BLOCKED_NAVS.load(Ordering::SeqCst));
                    let served = assets::SERVED.lock().unwrap().clone();
                    let served_ok = served.iter().any(|p| p == "/index.html") && served.iter().any(|p| p == "/nvl-bundle.js");
                    if !origin.starts_with(&prefix) || !foreign.is_empty() || e404 > 0 || blocked > 0 || !served_ok {
                        fail(7, format!("offline check: origin={origin} foreign={foreign:?} served={served:?} asset404={e404} blockedNav={blocked}"));
                    }
                    st(format!("offline ok origin={origin} served={served:?} asset404=0 blockedNav=0 cspViolations=0 perfResources(uninformative in WKWebView)={names:?}"));
                    self.stage.set(Stage::Done);
                    let rss = std::process::Command::new("ps")
                        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                        .output()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                        .unwrap_or_default();
                    st(format!("stats host={} total_ms={} rss_kb={rss}", self.host.name(), self.cfg.started.elapsed().as_millis()));
                    st("PASS");
                    std::process::exit(0);
                }
            }
            FromJs::Error { msg } => {
                self.log_event(format!("JS error: {msg}"));
                if self.selftest() {
                    fail(3, format!("js error at stage={stage:?}: {msg}"));
                }
            }
        }
        cx.notify();
    }

    fn check_resize(&mut self, final_try: bool, cx: &mut Context<Self>) {
        let Some((w, h)) = self.page_size else { return };
        let Some(slot) = self.slot.get() else { return };
        let (sx, sy) = (f64::from(slot.origin.x), f64::from(slot.origin.y));
        let (sw, sh) = (f64::from(slot.size.width), f64::from(slot.size.height));
        let near = |a: f64, b: f64| (a - b).abs() <= 2.0;
        // Page size must match the slot, and the OS view's actual frame (read back from the
        // view hierarchy, not from what we asked for) must match the slot's position and size.
        let frame = self.host.frame();
        let frame_ok = match frame {
            Some(f) => f.visible && near(f.x, sx) && near(f.y, sy) && near(f.w, sw) && near(f.h, sh),
            None => true, // not available on this platform; reported as unchecked below
        };
        let frame_s = match frame {
            Some(f) => format!("view={}x{}@{},{} visible={}", f.w, f.h, f.x, f.y, f.visible),
            None => "view=unchecked(no frame readback on this platform)".into(),
        };
        if near(w, sw) && near(h, sh) && frame_ok {
            self.resize_recheck = None;
            st(format!("resize ok page={w}x{h} slot={sw}x{sh}@{sx},{sy} {frame_s} (was w={})", self.resize_from_w));
            // Stage 7b: draw mode wiring (DrawInteraction attach/destroy, layout read back).
            self.stage.set(Stage::DrawOn);
            self.sent_at = Some(Instant::now());
            let req_id = self.req();
            self.send(ToJs::Mode { value: "draw".into(), req_id });
        } else if final_try {
            fail(5, format!("misaligned page={w}x{h} slot={sw}x{sh}@{sx},{sy} {frame_s}"));
        } else if self.resize_recheck.is_none() {
            self.resize_recheck = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1000)).await;
                this.update(cx, |this, cx| this.check_resize(true, cx)).ok();
            }));
        }
    }
}

fn button(id: &'static str, label: impl Into<SharedString>) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_3()
        .py_2()
        .rounded_md()
        .bg(rgb(0xd9e2ec))
        .hover(|s| s.bg(rgb(0xbcccdc)))
        .cursor_pointer()
        .child(label.into())
}

impl Render for GraphApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Self-test stage 3b: a paint probe placed inside the inspector, after its text, fires
        // only when GPUI actually paints that element in a frame that contains the nodeClick text.
        let inspector_probe = (self.selftest() && self.stage.get() == Stage::Inspector && self.inspector.contains("\"nodeClick\"")).then(|| {
            let weak = cx.entity().downgrade();
            let stage = self.stage.clone();
            canvas(|_, _, _| {}, move |b, _, _, cx| {
                if stage.get() != Stage::Inspector {
                    return;
                }
                stage.set(Stage::AddAck);
                st(format!("inspector updated (painted at y={})", f64::from(b.origin.y)));
                cx.defer(move |cx| {
                    weak.update(cx, |this, _| {
                        st("tx addNodeAndRel");
                        this.sent_at = Some(Instant::now());
                        this.add_node_and_rel();
                    })
                    .ok();
                });
            })
            .w_full()
            .h(px(1.))
        });

        let slot = self.slot.clone();
        let sidebar_w = if self.sidebar_wide { px(340.) } else { px(220.) };
        let sidebar = div()
            .track_focus(&self.sidebar_focus)
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                println!("gpui sidebar mouse down: taking focus");
                window.focus(&this.sidebar_focus, cx);
            }))
            .flex_none()
            .w(sidebar_w)
            .h_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .bg(rgb(0xf0f4f8))
            .border_r_1()
            .border_color(rgb(0xbcccdc))
            .child(div().text_sm().font_weight(gpui::FontWeight::BOLD).child(format!("Relatitor spike ({})", self.host.name())))
            .child(button("add", "Add node + rel").on_click(cx.listener(|this, _, _, cx| {
                this.add_node_and_rel();
                cx.notify();
            })))
            .child(button("fit", "Zoom to fit").on_click(cx.listener(|this, _, _, cx| {
                this.fit();
                cx.notify();
            })))
            .child(button("draw", if self.draw_mode { "Draw mode: ON" } else { "Toggle draw mode" }).on_click(cx.listener(|this, _, _, cx| {
                let value = if this.draw_mode { "select" } else { "draw" }.to_string();
                let req_id = this.req();
                this.send(ToJs::Mode { value, req_id });
                cx.notify();
            })))
            .child(button("widen", if self.sidebar_wide { "Narrow sidebar" } else { "Widen sidebar" }).on_click(cx.listener(|this, _, _, cx| {
                this.sidebar_wide = !this.sidebar_wide;
                cx.notify();
            })))
            .child(div().text_xs().text_color(rgb(0x52606d)).child("Inspector (read-only)"))
            .child(
                div()
                    .id("inspector")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(0xffffff))
                    .border_1()
                    .border_color(rgb(0xbcccdc))
                    .font_family("Menlo")
                    .text_xs()
                    .child(self.inspector.clone())
                    .children(inspector_probe)
                    .child(div().mt_2().text_color(rgb(0x7b8794)).child(self.events.iter().rev().take(12).cloned().collect::<Vec<_>>().join("\n"))),
            );

        let graph_slot = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .child(self.host.element())
            .child(
                canvas(move |b, _, _| slot.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            );

        div()
            .size_full()
            .flex()
            .text_color(rgb(0x1f2933))
            .bg(rgb(0xffffff))
            .child(sidebar)
            .child(graph_slot)
    }
}
