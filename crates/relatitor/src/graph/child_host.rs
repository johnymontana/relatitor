//! The Windows and Linux hosts: a WebView2 or WebKitGTK child of a GPUI window.
//!
//! gpui 0.3.0 has no `NativeView` on Windows or Linux (`NativeView::new` fails on every
//! platform but macOS), but its `Window` gives wry the window's raw handle, so the
//! web view is a child window of it, as in the spike's `--host child` path
//! (`spikes/nvl-gpui-desktop/src/host.rs`). GPUI knows nothing of it, so the host
//! places it on the surface's slot after each paint and hides it when a frame is
//! drawn without the surface; [`super::child_frame`] makes both decisions.
//!
//! See the platform-specific URL policy in [super::origin] and Linux's
//! parent handle adapter in linux.rs.
//!
//! Windows is built and tested in CI, never run (issue #37). Not known yet, until a person runs
//! it on Windows: whether the child window stays above GPUI's DirectComposition
//! content (gpui creates its composition target with `topmost` false, which should
//! put child windows above it), how it follows a DPI change between monitors, and
//! how keyboard focus moves between it and GPUI (#329). Popups over the graph are
//! #330.

use std::cell::RefCell;
use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{Bounds, Pixels, Window};

#[cfg(target_os = "linux")]
use gtk::prelude::WidgetExt as _;
#[cfg(target_os = "linux")]
use wry::WebViewExtUnix as _;

use super::assets::AssetLog;
use super::child_frame::{ChildFrame, PhysicalRect};
use super::web_view;

pub struct ChildHost {
    #[cfg(target_os = "linux")]
    pub keyboard: super::linux::keyboard::Keyboard,
    web: wry::WebView,
    assets: Arc<AssetLog>,
    /// The bounds and visibility last applied to the child window.
    frame: RefCell<ChildFrame>,
}

impl ChildHost {
    /// Builds the web view as a child of `window`, hidden until the surface is first
    /// painted. `init_script` runs before the page, ahead of the guards. Page
    /// messages go to `tx`; the paths of each file drop on the view go to `drops`.
    pub fn new(
        init_script: &str,
        background: (u8, u8, u8, u8),
        tx: UnboundedSender<String>,
        drops: UnboundedSender<super::FileDrag>,
        window: &mut Window,
        #[cfg(target_os = "linux")] cx: &mut gpui::Context<super::GraphSurface>,
    ) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        use wry::WebViewBuilderExtWindows as _;

        let assets = Arc::new(AssetLog::default());
        let builder = web_view::builder(init_script, background, assets.clone(), tx, drops)
            .with_visible(false);
        #[cfg(target_os = "windows")]
        let web = builder.with_https_scheme(true).build_as_child(&*window);
        #[cfg(target_os = "linux")]
        let web = builder.build_as_child(&super::linux::Parent(window));
        let web = web.map_err(|err| format!("could not create the graph web view: {err}"))?;
        let host = Self {
            #[cfg(target_os = "linux")]
            keyboard: super::linux::keyboard::Keyboard::install(&web, window, cx)?,
            web,
            assets,
            frame: RefCell::new(ChildFrame::default()),
        };
        // Wry initially hides the widget before attaching its foreign X
        // window. Hide that too until the first nonempty slot is painted.
        #[cfg(target_os = "linux")]
        host.set_visible(false);
        Ok(host)
    }

    /// Read back the real child geometry for the self-test. Wry returns X11
    /// pixel coordinates tagged as logical. Undo GPUI's scale exactly once.
    #[cfg(target_os = "linux")]
    pub fn frame(&self) -> Option<super::ViewFrame> {
        let bounds = self.web.bounds().ok()?;
        let origin = bounds.position.to_logical::<f64>(1.);
        let size = bounds.size.to_logical::<f64>(1.);
        let scale = f64::from(self.frame.borrow().scale()?);
        Some(super::ViewFrame {
            x: origin.x / scale,
            y: origin.y / scale,
            w: size.width / scale,
            h: size.height / scale,
            visible: self.web.webview().is_mapped(),
        })
    }

    /// Runs a script in the page.
    pub fn post(&self, js: &str) -> Result<(), String> {
        self.web
            .evaluate_script(js)
            .map_err(|err| format!("evaluate_script: {err}"))
    }

    /// Sets the colour the web view shows before the page paints.
    pub fn set_background(&self, rgba: (u8, u8, u8, u8)) {
        if let Err(err) = self.web.set_background_color(rgba) {
            log::warn!("graph surface: could not set the web view's background: {err}");
        }
    }

    /// What the page has asked the app for.
    pub fn assets(&self) -> &AssetLog {
        &self.assets
    }

    /// The surface was painted in `bounds`, window-relative logical pixels, at the
    /// window's `scale` factor: moves and shows the child window as needed.
    pub fn painted(&self, bounds: Bounds<Pixels>, scale: f32) {
        // X11 rejects a zero-sized child. A collapsed slot must disappear,
        // even if GPUI paints the canvas with empty bounds.
        #[cfg(target_os = "linux")]
        {
            let rect = super::child_frame::physical(bounds, scale);
            if rect.width == 0 || rect.height == 0 {
                self.hide();
                return;
            }
        }
        let change = self.frame.borrow_mut().paint(bounds, scale);
        #[cfg(target_os = "linux")]
        if change.show {
            self.set_visible(true);
        }
        #[cfg(target_os = "windows")]
        let bounds = change.bounds;
        #[cfg(target_os = "linux")]
        let bounds = change.bounds.or_else(|| {
            change
                .show
                .then(|| super::child_frame::physical(bounds, scale))
        });
        if let Some(rect) = bounds {
            if let Err(err) = self.web.set_bounds(wry_rect(rect)) {
                log::warn!("graph surface: could not place the web view: {err}");
            }
            #[cfg(target_os = "linux")]
            {
                // GTK can reset the page to its natural size on show even
                // when the X child has the correct bounds. Size both.
                let widget = self.web.webview();
                let gtk_scale = widget.scale_factor();
                // GPUI may use a fractional Xft scale while GTK's scale is
                // integral. Keep one CSS pixel equal to one GPUI logical pixel.
                if let Err(err) = self.web.zoom(f64::from(scale) / f64::from(gtk_scale)) {
                    log::warn!("graph surface: could not scale the web view: {err}");
                }
                let width = (rect.width / gtk_scale).max(1);
                let height = (rect.height / gtk_scale).max(1);
                let allocation = gtk::Allocation::new(0, 0, width, height);
                widget.set_size_request(width, height);
                widget.size_allocate(&allocation);
            }
        }
        #[cfg(target_os = "windows")]
        if change.show {
            self.set_visible(true);
        }
    }

    #[cfg(target_os = "windows")]
    fn set_visible(&self, visible: bool) {
        if let Err(err) = self.web.set_visible(visible) {
            log::warn!("graph surface: could not set visibility: {err}");
        }
    }

    /// wry hosts the child inside a foreign GDK window. Hiding its GTK
    /// toplevel and showing it again tries to freeze a missing frame clock.
    /// Map the X child and the page without remapping GTK's toplevel.
    #[cfg(target_os = "linux")]
    fn set_visible(&self, visible: bool) {
        let page = self.web.webview();
        if let Some(child) = page.toplevel().and_then(|top| top.window()) {
            if visible {
                child.show_unraised();
                page.show_all();
                self.keyboard.show();
            } else {
                self.keyboard.release();
                page.hide();
                child.hide();
            }
        }
    }

    /// A frame was drawn without the surface: hides the child window.
    pub fn hide(&self) {
        if self.frame.borrow_mut().hide() {
            self.set_visible(false);
        }
    }
}

fn wry_rect(rect: PhysicalRect) -> wry::Rect {
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(rect.x, rect.y).into(),
        size: wry::dpi::PhysicalSize::new(rect.width.max(0) as u32, rect.height.max(0) as u32)
            .into(),
    }
}
