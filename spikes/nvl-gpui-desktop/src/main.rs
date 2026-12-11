mod app;
mod assets;
mod bridge;
mod host;

use gpui::{App, Bounds, KeyBinding, Menu, MenuItem, TaskExt as _, WindowBounds, WindowOptions, actions, prelude::*, px, size};

// Real-input pass: Quit is in the app menu; Undo and DeleteSelection are key bindings only.
actions!(spike, [Quit, Undo, DeleteSelection]);
use host::HostKind;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Config {
    pub selftest: bool,
    pub sabotage: bool,
    /// Accept the setNodePositions fallback in the drag stage (otherwise it fails, exit 8).
    pub allow_drag_fallback: bool,
    /// Scripted, timed UI actions (add, fit, widen) for unattended screenshots.
    pub demo: bool,
    pub timeout: Duration,
    pub host: HostKind,
    pub started: Instant,
}

fn parse_args() -> Config {
    let mut cfg = Config {
        selftest: false,
        sabotage: false,
        allow_drag_fallback: false,
        demo: false,
        timeout: Duration::from_secs(30),
        host: if cfg!(target_os = "macos") { HostKind::Native } else { HostKind::Child },
        started: Instant::now(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--selftest" => cfg.selftest = true,
            "--selftest-sabotage" => cfg.sabotage = true,
            "--selftest-allow-drag-fallback" => cfg.allow_drag_fallback = true,
            "--demo" => cfg.demo = true,
            "--selftest-timeout" => {
                let v = args.next().expect("--selftest-timeout N");
                cfg.timeout = Duration::from_secs(v.parse().expect("seconds"));
            }
            "--host" => match args.next().as_deref() {
                Some("native") => cfg.host = HostKind::Native,
                Some("child") => cfg.host = HostKind::Child,
                other => panic!("--host native|child, got {other:?}"),
            },
            other => panic!("unknown argument {other}"),
        }
    }
    cfg
}

fn main() {
    let cfg = parse_args();
    println!("start host={:?} selftest={} sabotage={} timeout={:?}", cfg.host, cfg.selftest, cfg.sabotage, cfg.timeout);
    gpui_platform::application().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-z", Undo, None),
            KeyBinding::new("backspace", DeleteSelection, None),
        ]);
        cx.on_action(|_: &Quit, cx| {
            println!("gpui action Quit");
            cx.quit();
        });
        cx.on_action(|_: &Undo, _| println!("gpui action Undo"));
        cx.on_action(|_: &DeleteSelection, _| println!("gpui action DeleteSelection"));
        cx.set_menus([Menu { name: "RelatitorSpike".into(), items: vec![MenuItem::action("Quit", Quit)], disabled: false }]);
        cx.observe_keystrokes(|ev, _, _| println!("gpui keystroke {:?}", ev.keystroke)).detach();
        let bounds = Bounds::centered(None, size(px(1100.), px(700.)), cx);
        let cfg = cfg.clone();
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            move |window, cx| cx.new(|cx| app::GraphApp::new(cfg, window, cx)),
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
