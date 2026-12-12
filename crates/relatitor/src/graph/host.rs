//! The macOS host: a WKWebView built by wry and handed to GPUI's `NativeView`.
//!
//! GPUI then owns the view's frame, composites it beneath GPUI content, and hides it
//! whenever its element is not painted, as when its tab is not shown. This is the
//! spike's `--host native` path (`spikes/nvl-gpui-desktop/src/host.rs`).

use std::path::PathBuf;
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

/// Whether the app handles a stage of a drag over the web view, which blocks WebKit's
/// default for it. Always: WebKit's default for a dropped file is to navigate the page
/// to it, and the page has nothing that takes a drop (no file input, and NVL uses
/// pointer events, not HTML drag and drop). The paths of a drop go to the owner.
fn drop_handled(_event: &wry::DragDropEvent) -> bool {
    true
}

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
    /// Page messages go to `tx`; the paths of each file drop on the view go to `drops`.
    pub fn new(
        init_script: &str,
        background: (u8, u8, u8, u8),
        tx: UnboundedSender<String>,
        drops: UnboundedSender<Vec<PathBuf>>,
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
            // Runs on the main thread, for every stage of a drag over the view.
            .with_drag_drop_handler(move |event| {
                if let wry::DragDropEvent::Drop { paths, .. } = &event {
                    drops.unbounded_send(paths.clone()).ok();
                }
                drop_handled(&event)
            })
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

    /// Whether AppKit's first responder is the web view or a view inside it: whether
    /// the page has the keyboard as AppKit sees it.
    pub fn page_is_first_responder(&self) -> bool {
        use objc2::msg_send;
        use objc2::runtime::{AnyObject, Bool};
        use wry::WebViewExtMacOS as _;

        let wk = self.web.webview();
        // SAFETY: `wk` is live; every selector exists on NSView, NSWindow or
        // NSObject and returns the declared type. Null results are checked.
        unsafe {
            let window: *mut AnyObject = msg_send![&*wk, window];
            if window.is_null() {
                return false;
            }
            let responder: *mut AnyObject = msg_send![window, firstResponder];
            if responder.is_null() {
                return false;
            }
            let is_view: Bool = msg_send![responder, isKindOfClass: objc2::class!(NSView)];
            if !is_view.as_bool() {
                return false;
            }
            let inside: Bool = msg_send![responder, isDescendantOf: &*wk];
            inside.as_bool()
        }
    }

    /// Whether the window holding the web view is the key window, which AppKit sends
    /// key events to.
    pub fn window_is_key(&self) -> bool {
        use objc2::msg_send;
        use objc2::runtime::{AnyObject, Bool};
        use wry::WebViewExtMacOS as _;

        let wk = self.web.webview();
        // SAFETY: as above.
        unsafe {
            let window: *mut AnyObject = msg_send![&*wk, window];
            if window.is_null() {
                return false;
            }
            let key: Bool = msg_send![window, isKeyWindow];
            key.as_bool()
        }
    }

    /// Posts a key press and its release to the app's own event queue, for the
    /// self-test (ADR-0010). AppKit routes them as it routes a key from the keyboard
    /// once it reaches the app: key equivalents first, then the key window's first
    /// responder. Nothing is posted outside this process.
    pub fn post_key(&self, key: SyntheticKey) -> Result<(), String> {
        let (_, number) = self.window()?;
        for down in [true, false] {
            let event = key_event(key, down, number)?;
            post_event(event);
        }
        Ok(())
    }

    /// Posts a right mouse press and release at the centre of the web view to the
    /// app's own event queue, for the self-test.
    pub fn post_right_click(&self) -> Result<(), String> {
        let (_, number) = self.window()?;
        let frame = self
            .window_base_rect()
            .ok_or("the web view has no window")?;
        let at = Pt(frame.0.0 + frame.1.0 / 2., frame.0.1 + frame.1.1 / 2.);
        for down in [true, false] {
            let event = right_mouse_event(at, down, number)?;
            post_event(event);
        }
        Ok(())
    }

    fn window(&self) -> Result<(*mut objc2::runtime::AnyObject, isize), String> {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use wry::WebViewExtMacOS as _;

        let wk = self.web.webview();
        // SAFETY: `wk` is live; `window` and `windowNumber` exist on NSView and
        // NSWindow.
        unsafe {
            let window: *mut AnyObject = msg_send![&*wk, window];
            if window.is_null() {
                return Err("the web view has no window".into());
            }
            let number: isize = msg_send![window, windowNumber];
            Ok((window, number))
        }
    }

    /// The web view's bounds in window base coordinates (origin bottom left).
    fn window_base_rect(&self) -> Option<Rect> {
        use objc2::msg_send;
        use objc2::runtime::AnyObject;
        use wry::WebViewExtMacOS as _;

        let wk = self.web.webview();
        // SAFETY: `wk` is live; the selectors exist on NSView.
        unsafe {
            let window: *mut AnyObject = msg_send![&*wk, window];
            if window.is_null() {
                return None;
            }
            let bounds: Rect = msg_send![&*wk, bounds];
            Some(msg_send![&*wk, convertRect: bounds, toView: std::ptr::null_mut::<AnyObject>()])
        }
    }
}

/// A key the self-test posts: its macOS virtual key code, the characters it types,
/// and whether Command or Control is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyntheticKey {
    pub key_code: u16,
    pub chars: &'static str,
    pub command: bool,
    pub control: bool,
}

impl SyntheticKey {
    /// A letter key, by its virtual key code on the ANSI layout.
    pub const fn letter(key_code: u16, chars: &'static str) -> Self {
        Self {
            key_code,
            chars,
            command: false,
            control: false,
        }
    }

    pub const BACKSPACE: Self = Self::letter(51, "\u{7f}");
    pub const A: Self = Self::letter(0, "a");
    pub const B: Self = Self::letter(11, "b");
    pub const X: Self = Self::letter(7, "x");

    /// The same key with Command held.
    pub const fn with_command(self) -> Self {
        Self {
            command: true,
            ..self
        }
    }

    /// The same key with Control held.
    pub const fn with_control(self) -> Self {
        Self {
            control: true,
            ..self
        }
    }
}

/// The virtual key codes of the letters the self-test presses with Command.
pub const KEY_C: u16 = 8;
pub const KEY_J: u16 = 38;
pub const KEY_K: u16 = 40;
pub const KEY_V: u16 = 9;
pub const KEY_Z: u16 = 6;

/// NSEventType values.
const KEY_DOWN: usize = 10;
const KEY_UP: usize = 11;
const RIGHT_MOUSE_DOWN: usize = 3;
const RIGHT_MOUSE_UP: usize = 4;
/// NSEventModifierFlagCommand.
const COMMAND_FLAG: usize = 1 << 20;
/// NSEventModifierFlagControl.
const CONTROL_FLAG: usize = 1 << 18;

fn ns_string(text: &str) -> Result<*mut objc2::runtime::AnyObject, String> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let text = std::ffi::CString::new(text).map_err(|err| err.to_string())?;
    // SAFETY: `stringWithUTF8String:` copies the NUL-terminated UTF-8 it is given
    // and returns an autoreleased NSString, or nil.
    let string: *mut AnyObject =
        unsafe { msg_send![objc2::class!(NSString), stringWithUTF8String: text.as_ptr()] };
    if string.is_null() {
        Err("could not make an NSString".into())
    } else {
        Ok(string)
    }
}

fn uptime() -> f64 {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    // SAFETY: NSProcessInfo's shared instance and its `systemUptime` always exist.
    unsafe {
        let info: *mut AnyObject = msg_send![objc2::class!(NSProcessInfo), processInfo];
        msg_send![info, systemUptime]
    }
}

fn key_event(
    key: SyntheticKey,
    down: bool,
    window_number: isize,
) -> Result<*mut objc2::runtime::AnyObject, String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};

    let chars = ns_string(key.chars)?;
    let flags =
        if key.command { COMMAND_FLAG } else { 0 } | if key.control { CONTROL_FLAG } else { 0 };
    let kind = if down { KEY_DOWN } else { KEY_UP };
    // SAFETY: the arguments have the types NSEvent's factory method declares.
    let event: *mut AnyObject = unsafe {
        msg_send![
            objc2::class!(NSEvent),
            keyEventWithType: kind,
            location: Pt(0., 0.),
            modifierFlags: flags,
            timestamp: uptime(),
            windowNumber: window_number,
            context: std::ptr::null_mut::<AnyObject>(),
            characters: chars,
            charactersIgnoringModifiers: chars,
            isARepeat: Bool::NO,
            keyCode: key.key_code
        ]
    };
    if event.is_null() {
        Err("NSEvent refused the key event".into())
    } else {
        Ok(event)
    }
}

fn right_mouse_event(
    at: Pt,
    down: bool,
    window_number: isize,
) -> Result<*mut objc2::runtime::AnyObject, String> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let kind = if down {
        RIGHT_MOUSE_DOWN
    } else {
        RIGHT_MOUSE_UP
    };
    // SAFETY: the arguments have the types NSEvent's factory method declares.
    let event: *mut AnyObject = unsafe {
        msg_send![
            objc2::class!(NSEvent),
            mouseEventWithType: kind,
            location: at,
            modifierFlags: 0usize,
            timestamp: uptime(),
            windowNumber: window_number,
            context: std::ptr::null_mut::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: 1isize,
            pressure: if down { 1.0f32 } else { 0.0f32 }
        ]
    };
    if event.is_null() {
        Err("NSEvent refused the mouse event".into())
    } else {
        Ok(event)
    }
}

/// Puts `event` at the end of the app's own event queue.
fn post_event(event: *mut objc2::runtime::AnyObject) {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};
    // SAFETY: `event` is a live NSEvent; NSApplication's shared instance exists once
    // the app runs.
    unsafe {
        let app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, postEvent: event, atStart: Bool::NO];
    }
}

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
unsafe impl objc2::encode::Encode for Pt {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl objc2::encode::Encode for Sz {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
}
unsafe impl objc2::encode::Encode for Rect {
    const ENCODING: objc2::encode::Encoding =
        objc2::encode::Encoding::Struct("CGRect", &[Pt::ENCODING, Sz::ENCODING]);
}

/// Reads an NSView's frame in window coordinates and flips it to GPUI's top-left
/// logical pixels.
fn macos_frame<T: objc2::Message>(view: &T) -> Option<ViewFrame> {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stage_of_a_drag_is_kept_from_webkit() {
        let paths = vec![PathBuf::from("/data/basic.rl")];
        let events = [
            wry::DragDropEvent::Enter {
                paths: paths.clone(),
                position: (10, 20),
            },
            wry::DragDropEvent::Over { position: (11, 21) },
            wry::DragDropEvent::Drop {
                paths,
                position: (12, 22),
            },
            wry::DragDropEvent::Enter {
                paths: Vec::new(),
                position: (0, 0),
            },
            wry::DragDropEvent::Leave,
        ];
        for event in &events {
            assert!(drop_handled(event), "{event:?}");
        }
    }
}
