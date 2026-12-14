//! Where the graph page is served from on each platform, and which URLs it may load
//! or navigate to.
//!
//! The page is embedded in the binary and served over wry's custom protocol,
//! `relatitor` ([`SCHEME`]). The URL the web view sees depends on the platform:
//!
//! - macOS (WKWebView) and Linux (WebKitGTK) serve the scheme as it is: `relatitor://localhost/`.
//! - Windows (WebView2) cannot serve a custom scheme, so wry serves it under
//!   `http(s)://relatitor.localhost/` and rewrites a `relatitor://localhost/` URL
//!   given to `with_url`. The host asks for `https` (wry's
//!   `WebViewBuilderExtWindows::with_https_scheme`), so the page has a secure
//!   origin. The navigation handler sees the rewritten URL, which is why the
//!   allow-list is per platform.
//!
//! Requests reach the asset handler with wry's rewrite undone on all platforms, so
//! `assets.rs` serves by path alone.
//!
//! This module has no wry dependency and compiles everywhere, so all platforms'
//! rules are unit-tested on macOS, Windows and Linux.

/// The custom scheme the page is served from.
pub const SCHEME: &str = "relatitor";

/// A platform that hosts the graph page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PagePlatform {
    /// WKWebView in a GPUI `NativeView`.
    MacOs,
    /// A WebKitGTK child window on X11 or XWayland.
    Linux,
    /// A WebView2 child window of the GPUI window.
    Windows,
}

impl PagePlatform {
    /// The platform this build hosts the page on, if it hosts one.
    pub const CURRENT: Option<PagePlatform> = if cfg!(target_os = "macos") {
        Some(PagePlatform::MacOs)
    } else if cfg!(target_os = "windows") {
        Some(PagePlatform::Windows)
    } else if cfg!(target_os = "linux") {
        Some(PagePlatform::Linux)
    } else {
        None
    };

    /// Every URL the page may load or navigate to starts with this.
    pub fn origin_prefix(self) -> String {
        match self {
            PagePlatform::MacOs | PagePlatform::Linux => format!("{SCHEME}://localhost/"),
            PagePlatform::Windows => format!("https://{SCHEME}.localhost/"),
        }
    }

    /// Where the page starts, as the web view sees it.
    pub fn start_url(self) -> String {
        format!("{}index.html", self.origin_prefix())
    }

    /// Whether the page may load or navigate to `url`: only within its own origin.
    pub fn allows(self, url: &str) -> bool {
        url.starts_with(&self.origin_prefix())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [PagePlatform; 3] = [
        PagePlatform::MacOs,
        PagePlatform::Linux,
        PagePlatform::Windows,
    ];

    #[test]
    fn webkit_keeps_the_relatitor_scheme() {
        assert_eq!(
            PagePlatform::Linux.start_url(),
            "relatitor://localhost/index.html"
        );
        assert_eq!(
            PagePlatform::MacOs.start_url(),
            "relatitor://localhost/index.html"
        );
        assert_eq!(
            PagePlatform::MacOs.origin_prefix(),
            "relatitor://localhost/"
        );
    }

    #[test]
    fn windows_uses_the_https_origin_wry_serves_the_scheme_under() {
        assert_eq!(
            PagePlatform::Windows.start_url(),
            "https://relatitor.localhost/index.html"
        );
        assert_eq!(
            PagePlatform::Windows.origin_prefix(),
            "https://relatitor.localhost/"
        );
    }

    #[test]
    fn the_start_url_and_the_bundle_are_inside_the_origin() {
        for platform in ALL {
            assert!(platform.allows(&platform.start_url()), "{platform:?}");
            let bundle = format!("{}nvl-bundle.js", platform.origin_prefix());
            assert!(platform.allows(&bundle), "{platform:?}");
        }
    }

    #[test]
    fn anything_outside_the_origin_is_refused() {
        let outside = [
            "https://example.com/",
            "http://example.com/index.html",
            "relatitor://elsewhere/index.html",
            "https://relatitor.localhost.evil.com/index.html",
            "https://relatitor.localhostx/index.html",
            "https://evil.com/https://relatitor.localhost/",
            "file:///C:/Windows/index.html",
            "about:blank",
            "",
        ];
        for platform in ALL {
            for url in outside {
                assert!(!platform.allows(url), "{platform:?} allowed {url:?}");
            }
        }
    }

    #[test]
    fn each_platform_refuses_the_others_origin() {
        assert!(!PagePlatform::MacOs.allows("https://relatitor.localhost/index.html"));
        assert!(!PagePlatform::Windows.allows("relatitor://localhost/index.html"));
        // https was asked for: wry's default http form is not the page's origin.
        assert!(!PagePlatform::Windows.allows("http://relatitor.localhost/index.html"));
    }

    #[test]
    fn the_current_platform_matches_the_build() {
        let want = if cfg!(target_os = "macos") {
            Some(PagePlatform::MacOs)
        } else if cfg!(target_os = "windows") {
            Some(PagePlatform::Windows)
        } else if cfg!(target_os = "linux") {
            Some(PagePlatform::Linux)
        } else {
            None
        };
        assert_eq!(PagePlatform::CURRENT, want);
    }
}
