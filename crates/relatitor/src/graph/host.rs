//! The macOS host: a WKWebView built by wry and handed to GPUI's `NativeView`.
//!
//! GPUI then owns the view's frame, composites it beneath GPUI content, and hides it
//! whenever its element is not painted, as when its tab is not shown. This is the
//! spike's `--host native` path (`spikes/nvl-gpui-desktop/src/host.rs`).

use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, Hsla, NativeView, Window};

use super::assets::{self, AssetLog};

/// Installed with `with_initialization_script`, so it runs before any page markup is
/// parsed: errors and policy violations caused by `index.html` itself are reported
/// too. Messages wait until wry's `window.ipc` exists.
const GUARDS_JS: &str = r#"
(() => {
  window.__RELATITOR_GUARDS = true;
  const q = [];
  const flush = () => {
    if (!(window.ipc && window.ipc.postMessage)) return setTimeout(flush, 20);
    while (q.length) window.ipc.postMessage(q.shift());
  };
  const post = (m) => { q.push(JSON.stringify(m)); flush(); };
  window.addEventListener('error', (e) => post({ t: 'error', message: `${e.message} @${e.filename}:${e.lineno}` }));
  document.addEventListener('securitypolicyviolation', (e) => post({ t: 'error', message: `CSP blocked ${e.violatedDirective}: ${e.blockedURI}` }));
  window.addEventListener('unhandledrejection', (e) => post({ t: 'error', message: `unhandledrejection: ${e.reason}` }));
})();
"#;

/// The web view's frame as AppKit reports it, in window-relative logical pixels with
/// a top-left origin, and whether it is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewFrame {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub visible: bool,
}

pub struct NativeHost {
    // Field order is drop order: GPUI's attachment goes before wry's WebView, whose
    // Drop calls removeFromSuperview on a view GPUI owns.
    view: NativeView,
    /// Kept for `evaluate_script`. Its geometry methods are never called: GPUI owns
    /// the frame.
    web: wry::WebView,
    assets: Arc<AssetLog>,
}

impl NativeHost {
    /// Builds the web view. `init_script` runs before the page, ahead of the guards.
    pub fn new(
        init_script: &str,
        background: (u8, u8, u8, u8),
        tx: UnboundedSender<String>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Self, String> {
        use wry::WebViewExtMacOS as _;

        let assets = Arc::new(AssetLog::default());
        let protocol_log = assets.clone();
        let navigation_log = assets.clone();
        let web = wry::WebViewBuilder::new()
            .with_custom_protocol(assets::SCHEME.into(), move |_id, req| {
                protocol_log.handle(&req)
            })
            .with_ipc_handler(move |req| {
                tx.unbounded_send(req.into_body()).ok();
            })
            .with_initialization_script(format!("{init_script}\n{GUARDS_JS}"))
            .with_navigation_handler(move |url| navigation_log.allow_navigation(&url))
            .with_devtools(cfg!(debug_assertions))
            .with_background_color(background)
            .with_url(assets::start_url())
            .build_as_child(&*window)
            .map_err(|err| format!("could not create the graph web view: {err}"))?;
        let wk = web.webview();
        // SAFETY: `wk` is the live WKWebView wry just built. NativeView needs a view
        // outside any hierarchy, so it is taken out of the one wry put it in first.
        // From here on GPUI owns its frame, visibility and order.
        let view = unsafe {
            let _: () = objc2::msg_send![&*wk, removeFromSuperview];
            let ptr = std::ptr::NonNull::from(&*wk).cast::<std::ffi::c_void>();
            NativeView::new(ptr, window, cx)
        }
        .map_err(|err| format!("could not host the graph web view: {err:#}"))?;
        Ok(Self { view, web, assets })
    }

    /// Runs a script in the page.
    pub fn post(&self, js: &str) -> Result<(), String> {
        self.web
            .evaluate_script(js)
            .map_err(|err| format!("evaluate_script: {err}"))
    }

    /// The element that shows the web view. Its parent decides its bounds.
    pub fn view(&self) -> NativeView {
        self.view.clone()
    }

    /// Sets the colour GPUI shows where the view has not yet caught up with its slot.
    pub fn set_background(&self, colour: impl Into<Hsla>, cx: &mut App) {
        self.view.set_background(colour, cx);
    }

    /// What the page has asked the app for.
    pub fn assets(&self) -> &AssetLog {
        &self.assets
    }

    /// The web view's actual frame, read back from AppKit.
    pub fn frame(&self) -> Option<ViewFrame> {
        use wry::WebViewExtMacOS as _;
        macos_frame(&*self.web.webview())
    }
}

/// Reads an NSView's frame in window coordinates and flips it to GPUI's top-left
/// logical pixels.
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
    // SAFETY: the layouts match CoreGraphics' CGPoint, CGSize and CGRect on 64-bit.
    unsafe impl Encode for Pt {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Sz {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Rect {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Pt::ENCODING, Sz::ENCODING]);
    }

    // SAFETY: `view` is a live NSView; every selector below exists on NSView or
    // NSWindow and returns the declared type. Null results are checked.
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
        // toView:nil converts to window base coordinates, origin bottom left.
        let r: Rect =
            msg_send![view, convertRect: bounds, toView: std::ptr::null_mut::<AnyObject>()];
        let hidden: Bool = msg_send![view, isHiddenOrHasHiddenAncestor];
        let top = content_frame.1.1 - (r.0.1 + r.1.1);
        Some(ViewFrame {
            x: r.0.0,
            y: top,
            w: r.1.0,
            h: r.1.1,
            visible: !hidden.as_bool(),
        })
    }
}
