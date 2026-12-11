//! Hosting the NVL web view in a GPUI window.
//! - `NativeHost` (macOS only): wry builds the WKWebView, we detach it and hand it to
//!   `gpui::NativeView`, which owns its frame and composites it beneath GPUI content.
//! - `ChildHost` (all platforms): a plain wry child view, positioned with `set_bounds`
//!   from a `canvas()` prepaint callback. GPUI overlays are hidden under it.
use crate::assets;
use futures::channel::mpsc::UnboundedSender;
use gpui::{AnyElement, App, Bounds, Pixels, Window, canvas, prelude::*};
use std::cell::Cell;
use std::rc::Rc;

pub trait GraphHost {
    /// Deliver a script (normally `window.nvlBridge.receive(<json>)`) to the page.
    fn post(&self, js: &str) -> anyhow::Result<()>;
    /// The element to place in the graph slot.
    fn element(&self) -> AnyElement;
    fn name(&self) -> &'static str;
    /// The web view's actual frame read back from the OS view, in window-relative logical
    /// pixels (top-left origin), plus whether the OS view is visible. `None` if unavailable
    /// (not implemented off macOS).
    fn frame(&self) -> Option<ViewFrame>;
}

#[derive(Clone, Copy, Debug)]
pub struct ViewFrame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub visible: bool,
}

/// Installed through `with_initialization_script`, i.e. before any page markup is parsed,
/// so errors and CSP violations caused by static markup in index.html are reported too.
/// Messages are buffered until wry's `window.ipc` exists.
const GUARDS_JS: &str = r#"
(() => {
  window.__RELATITOR_GUARDS = true;
  const q = [];
  const flush = () => {
    if (!(window.ipc && window.ipc.postMessage)) return setTimeout(flush, 20);
    while (q.length) window.ipc.postMessage(q.shift());
  };
  const post = (m) => { q.push(JSON.stringify(m)); flush(); };
  window.addEventListener('error', (e) => post({ t: 'error', msg: `${e.message} @${e.filename}:${e.lineno}` }));
  document.addEventListener('securitypolicyviolation', (e) => post({ t: 'error', msg: `CSP blocked ${e.violatedDirective}: ${e.blockedURI}` }));
  window.addEventListener('unhandledrejection', (e) => post({ t: 'error', msg: `unhandledrejection: ${e.reason}` }));
})();
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HostKind {
    Native,
    Child,
}

pub struct HostOptions {
    pub kind: HostKind,
    pub init_script: String,
    pub devtools: bool,
}

fn builder(opts: &HostOptions, tx: UnboundedSender<String>) -> wry::WebViewBuilder<'static> {
    wry::WebViewBuilder::new()
        .with_custom_protocol(assets::SCHEME.into(), |_id, req| assets::handle(req))
        .with_ipc_handler(move |req| {
            tx.unbounded_send(req.into_body()).ok();
        })
        .with_initialization_script(format!("{}\n{GUARDS_JS}", opts.init_script))
        .with_navigation_handler(|url| assets::allow_navigation(&url))
        .with_devtools(opts.devtools)
        .with_url(assets::start_url())
}

pub fn create(
    opts: HostOptions,
    tx: UnboundedSender<String>,
    window: &mut Window,
    cx: &mut App,
) -> anyhow::Result<Box<dyn GraphHost>> {
    match opts.kind {
        #[cfg(target_os = "macos")]
        HostKind::Native => Ok(Box::new(NativeHost::new(&opts, tx, window, cx)?)),
        #[cfg(not(target_os = "macos"))]
        HostKind::Native => anyhow::bail!("--host native needs gpui::NativeView, which is macOS only"),
        HostKind::Child => {
            let _ = cx;
            Ok(Box::new(ChildHost::new(&opts, tx, window)?))
        }
    }
}

// ---------------------------------------------------------------------------
#[cfg(target_os = "macos")]
pub struct NativeHost {
    // Field order is drop order: drop GPUI's NativeView attachment before wry's WebView,
    // whose Drop calls removeFromSuperview on a view GPUI owns.
    view: gpui::NativeView,
    web: wry::WebView, // kept alive for evaluate_script; never call its geometry methods
}

#[cfg(target_os = "macos")]
impl NativeHost {
    fn new(opts: &HostOptions, tx: UnboundedSender<String>, window: &mut Window, cx: &mut App) -> anyhow::Result<Self> {
        use wry::WebViewExtMacOS as _;
        let web = builder(opts, tx).build_as_child(&*window)?;
        let wk = web.webview();
        let view = unsafe {
            // NativeView wants an NSView that is not in another hierarchy.
            let _: () = objc2::msg_send![&*wk, removeFromSuperview];
            let ptr = std::ptr::NonNull::from(&*wk).cast::<std::ffi::c_void>();
            gpui::NativeView::new(ptr, window, cx)?
        };
        view.set_background(gpui::rgb(0xffffff), cx);
        Ok(Self { view, web })
    }
}

#[cfg(target_os = "macos")]
impl GraphHost for NativeHost {
    fn post(&self, js: &str) -> anyhow::Result<()> {
        Ok(self.web.evaluate_script(js)?)
    }
    fn element(&self) -> AnyElement {
        self.view.clone().into_any_element()
    }
    fn name(&self) -> &'static str {
        "native"
    }
    fn frame(&self) -> Option<ViewFrame> {
        use wry::WebViewExtMacOS as _;
        macos_frame(&*self.web.webview())
    }
}

/// Read an NSView's frame in window coordinates and flip it to GPUI's top-left logical px.
#[cfg(target_os = "macos")]
fn macos_frame<T: objc2::Message>(view: &T) -> Option<ViewFrame> {
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Pt(f64, f64);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Sz(f64, f64);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect(Pt, Sz);
    unsafe impl Encode for Pt {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Sz {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Pt::ENCODING, Sz::ENCODING]);
    }
    unsafe {
        let window: *mut AnyObject = msg_send![view, window];
        if window.is_null() {
            return None;
        }
        let content: *mut AnyObject = msg_send![window, contentView];
        if content.is_null() {
            return None;
        }
        let content_frame: Rect = msg_send![content, frame];
        let bounds: Rect = msg_send![view, bounds];
        // toView:nil converts to window base coordinates (bottom-left origin).
        let r: Rect = msg_send![view, convertRect: bounds, toView: std::ptr::null_mut::<AnyObject>()];
        let hidden: Bool = msg_send![view, isHiddenOrHasHiddenAncestor];
        let top = content_frame.1.1 - (r.0.1 + r.1.1);
        Some(ViewFrame { x: r.0.0, y: top, w: r.1.0, h: r.1.1, visible: !hidden.as_bool() })
    }
}

// ---------------------------------------------------------------------------
pub struct ChildHost {
    web: Rc<wry::WebView>,
    /// Last applied (bounds, scale factor). The scale factor is part of the key because wry
    /// converts logical to physical pixels at call time (WebView2: HWND DPI), so a DPI change
    /// with unchanged logical bounds must still re-apply.
    last: Rc<Cell<Option<(Bounds<Pixels>, f32)>>>,
}

impl ChildHost {
    fn new(opts: &HostOptions, tx: UnboundedSender<String>, window: &mut Window) -> anyhow::Result<Self> {
        #[cfg(target_os = "linux")]
        {
            // TODO(linux): GPUI exposes an XcbWindowHandle; wry's X11 child path wants Xlib, bounds in
            // device pixels (wry scales by GDK's factor), and the GTK main loop pumped from GPUI.
            // See gpui-kit crates/webview/src/linux.rs (X11Parent, device_bounds). Wayland-native is
            // unsupported for embedded child web views (XWayland only).
            let _ = (opts, tx, window);
            todo!("Linux ChildHost: Xcb->Xlib handle conversion, device-pixel bounds, GTK pumping");
        }
        #[cfg(not(target_os = "linux"))]
        {
            let web = builder(opts, tx).build_as_child(&*window)?;
            Ok(Self { web: Rc::new(web), last: Rc::new(Cell::new(None)) })
        }
    }
}

impl GraphHost for ChildHost {
    fn post(&self, js: &str) -> anyhow::Result<()> {
        Ok(self.web.evaluate_script(js)?)
    }
    fn element(&self) -> AnyElement {
        let web = self.web.clone();
        let last = self.last.clone();
        canvas(
            move |b: Bounds<Pixels>, window: &mut Window, _cx| {
                // Window-relative logical pixels, every frame. Only touch wry when they change.
                let key = (b, window.scale_factor());
                if last.get() != Some(key) {
                    last.set(Some(key));
                    let _ = web.set_bounds(wry::Rect {
                        position: wry::dpi::LogicalPosition::new(f64::from(b.origin.x), f64::from(b.origin.y)).into(),
                        size: wry::dpi::LogicalSize::new(f64::from(b.size.width), f64::from(b.size.height)).into(),
                    });
                    let _ = web.set_visible(true);
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
        .into_any_element()
    }
    fn name(&self) -> &'static str {
        "child"
    }
    #[cfg(target_os = "macos")]
    fn frame(&self) -> Option<ViewFrame> {
        use wry::WebViewExtMacOS as _;
        macos_frame(&*self.web.webview())
    }
    #[cfg(not(target_os = "macos"))]
    fn frame(&self) -> Option<ViewFrame> {
        None // TODO: read back wry::WebView::bounds() (physical on WebView2) and convert.
    }
}
