//! The graph page, embedded in the binary and served over the `relatitor` scheme.
//!
//! `build.rs` checks that `web/dist` has been built. Only the two files below are
//! served; any other request is refused and counted, and so is any navigation away
//! from the page's origin. The self-test reads the counts to prove the page made no
//! request of its own.
//!
//! The origin differs by platform (see [`super::origin`]): `relatitor://localhost/`
//! on macOS and Linux, `https://relatitor.localhost/` on Windows. Requests are served by path,
//! so both forms reach the same files.

use std::borrow::Cow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use wry::http::{Request, Response, StatusCode, header::CONTENT_TYPE};

use super::origin::PagePlatform;

static INDEX_HTML: &[u8] =
    include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/web/dist/index.html"));
static NVL_BUNDLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/web/dist/nvl-bundle.js"
));

pub use super::origin::SCHEME;

/// This build's platform. The module is compiled only where the page is hosted.
const PLATFORM: PagePlatform = match PagePlatform::CURRENT {
    Some(platform) => platform,
    None => panic!("the graph page is hosted on macOS, Linux and Windows only"),
};

/// Where the page starts, as this platform's web view sees it.
pub fn start_url() -> String {
    PLATFORM.start_url()
}

/// Every URL the page may load or navigate to on this platform starts with this.
pub fn origin_prefix() -> String {
    PLATFORM.origin_prefix()
}

/// The body and content type for a path, if it is one of ours.
fn asset(path: &str) -> Option<(&'static [u8], &'static str)> {
    match path {
        "/" | "/index.html" => Some((INDEX_HTML, "text/html; charset=utf-8")),
        "/nvl-bundle.js" => Some((NVL_BUNDLE, "text/javascript; charset=utf-8")),
        _ => None,
    }
}

/// What one web view asked for.
#[derive(Debug, Default)]
pub struct AssetLog {
    served: Mutex<Vec<String>>,
    not_found: AtomicUsize,
    blocked_navigations: AtomicUsize,
}

impl AssetLog {
    /// Every path served, in order.
    pub fn served(&self) -> Vec<String> {
        self.served.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Requests for anything that is not one of the page's files.
    pub fn not_found(&self) -> usize {
        self.not_found.load(Ordering::SeqCst)
    }

    /// Navigations away from the page's origin, all refused.
    pub fn blocked_navigations(&self) -> usize {
        self.blocked_navigations.load(Ordering::SeqCst)
    }

    /// Answers a request on the custom scheme.
    pub fn handle(&self, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
        let path = req.uri().path().to_string();
        let Some((body, mime)) = asset(&path) else {
            self.not_found.fetch_add(1, Ordering::SeqCst);
            log::warn!("graph page: refused a request for {}", req.uri());
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(CONTENT_TYPE, "text/plain")
                .body(Cow::Borrowed(&b"not found"[..]))
                .expect("a static response builds");
        };
        if let Ok(mut served) = self.served.lock() {
            served.push(path);
        }
        Response::builder()
            .header(CONTENT_TYPE, mime)
            .body(Cow::Borrowed(body))
            .expect("a static response builds")
    }

    /// Allows navigation within the page's origin only.
    pub fn allow_navigation(&self, url: &str) -> bool {
        if PLATFORM.allows(url) {
            true
        } else {
            self.blocked_navigations.fetch_add(1, Ordering::SeqCst);
            log::warn!("graph page: blocked a navigation to {url}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(log: &AssetLog, url: &str) -> Response<Cow<'static, [u8]>> {
        log.handle(&Request::get(url).body(Vec::new()).unwrap())
    }

    #[test]
    fn the_page_and_its_bundle_are_served() {
        let log = AssetLog::default();
        let page = get(&log, &start_url());
        assert_eq!(page.status(), StatusCode::OK);
        assert!(
            page.headers()[CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        let html = String::from_utf8_lossy(page.body());
        assert!(html.contains("Content-Security-Policy"));
        assert!(html.contains("connect-src 'none'"));
        assert!(html.contains("nvl-bundle.js"));

        let bundle = get(&log, "relatitor://localhost/nvl-bundle.js");
        assert_eq!(bundle.status(), StatusCode::OK);
        assert!(!bundle.body().is_empty());
        assert_eq!(log.served(), ["/index.html", "/nvl-bundle.js"]);
        assert_eq!(log.not_found(), 0);
    }

    #[test]
    fn anything_else_is_refused_and_counted() {
        let log = AssetLog::default();
        assert_eq!(
            get(&log, "relatitor://localhost/nvl-bundle.js.map").status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(&log, "relatitor://localhost/../Cargo.toml").status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(log.not_found(), 2);
        assert!(log.served().is_empty());
    }

    #[test]
    fn navigation_stays_on_the_page_origin() {
        let log = AssetLog::default();
        assert!(log.allow_navigation(&start_url()));
        assert!(!log.allow_navigation("https://example.com/"));
        assert!(!log.allow_navigation("relatitor://elsewhere/index.html"));
        assert_eq!(log.blocked_navigations(), 2);
    }

    #[test]
    fn both_platforms_request_forms_reach_the_same_files() {
        // wry undoes its Windows rewrite before the handler sees a request, but
        // serving by path makes either form safe.
        for platform in [
            PagePlatform::MacOs,
            PagePlatform::Linux,
            PagePlatform::Windows,
        ] {
            let log = AssetLog::default();
            let prefix = platform.origin_prefix();
            assert_eq!(get(&log, &platform.start_url()).status(), StatusCode::OK);
            assert_eq!(
                get(&log, &format!("{prefix}nvl-bundle.js")).status(),
                StatusCode::OK
            );
            assert_eq!(
                get(&log, &format!("{prefix}nvl-bundle.js.map")).status(),
                StatusCode::NOT_FOUND
            );
            assert_eq!(
                log.served(),
                ["/index.html", "/nvl-bundle.js"],
                "{platform:?}"
            );
            assert_eq!(log.not_found(), 1);
        }
    }
}
