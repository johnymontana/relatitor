//! The Windows host: a WebView2 built by wry as a child window of the GPUI window.
//!
//! gpui 0.3.0 has no `NativeView` on Windows (`NativeView::new` fails on every
//! platform but macOS), but its `Window` gives wry the window's raw handle, so the
//! web view is a child window of it, as in the spike's `--host child` path
//! (`spikes/nvl-gpui-desktop/src/host.rs`). GPUI knows nothing of it, so the host
//! places it on the surface's slot after each paint and hides it when a frame is
//! drawn without the surface; [`super::child_frame`] makes both decisions.
//!
//! The page is served from `https://relatitor.localhost/` here (see
//! [`super::origin`]).
//!
//! Built and tested in CI, never run (issue #37). Not known yet, until a person runs
//! it on Windows: whether the child window stays above GPUI's DirectComposition
//! content (gpui creates its composition target with `topmost` false, which should
//! put child windows above it), how it follows a DPI change between monitors, and
//! how keyboard focus moves between it and GPUI (#329). Popups over the graph are
//! #330.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{Bounds, Pixels, Window};

use super::assets::AssetLog;
use super::child_frame::{ChildFrame, PhysicalRect};
use super::web_view;

pub struct ChildHost {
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
        drops: UnboundedSender<Vec<PathBuf>>,
        window: &mut Window,
    ) -> Result<Self, String> {
        use wry::WebViewBuilderExtWindows as _;

        let assets = Arc::new(AssetLog::default());
        let web = web_view::builder(init_script, background, assets.clone(), tx, drops)
            // Serve the scheme from https://relatitor.localhost/, a secure origin.
            .with_https_scheme(true)
            .with_visible(false)
            .build_as_child(&*window)
            .map_err(|err| format!("could not create the graph web view: {err}"))?;
        Ok(Self {
            web,
            assets,
            frame: RefCell::new(ChildFrame::default()),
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
        let change = self.frame.borrow_mut().paint(bounds, scale);
        if let Some(rect) = change.bounds
            && let Err(err) = self.web.set_bounds(wry_rect(rect))
        {
            log::warn!("graph surface: could not place the web view: {err}");
        }
        if change.show
            && let Err(err) = self.web.set_visible(true)
        {
            log::warn!("graph surface: could not show the web view: {err}");
        }
    }

    /// A frame was drawn without the surface: hides the child window.
    pub fn hide(&self) {
        if self.frame.borrow_mut().hide()
            && let Err(err) = self.web.set_visible(false)
        {
            log::warn!("graph surface: could not hide the web view: {err}");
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
