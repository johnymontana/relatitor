//! NVL page assets, embedded in the binary and served over the `relatitor` custom scheme.
use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use wry::http::{Request, Response, StatusCode, header::CONTENT_TYPE};

static INDEX_HTML: &[u8] = include_bytes!("../web/dist/index.html");
static NVL_BUNDLE: &[u8] = include_bytes!("../web/dist/nvl-bundle.js");

pub const SCHEME: &str = "relatitor";

/// Counters the self-test reads to prove nothing unexpected was requested.
pub static ASSET_404S: AtomicUsize = AtomicUsize::new(0);
pub static BLOCKED_NAVS: AtomicUsize = AtomicUsize::new(0);
/// Every path the custom protocol served, in order.
pub static SERVED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Start URL. wry maps custom schemes to `http://<scheme>.<host>` on Windows.
pub fn start_url() -> String {
    if cfg!(windows) {
        format!("http://{SCHEME}.localhost/index.html")
    } else {
        format!("{SCHEME}://localhost/index.html")
    }
}

pub fn origin_prefix() -> String {
    if cfg!(windows) { format!("http://{SCHEME}.localhost/") } else { format!("{SCHEME}://localhost/") }
}

pub fn handle(req: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path().to_string();
    let (body, mime): (&'static [u8], &str) = match path.as_str() {
        "/" | "/index.html" => (INDEX_HTML, "text/html; charset=utf-8"),
        "/nvl-bundle.js" => (NVL_BUNDLE, "text/javascript; charset=utf-8"),
        _ => {
            ASSET_404S.fetch_add(1, Ordering::SeqCst);
            println!("asset 404 {}", req.uri());
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header(CONTENT_TYPE, "text/plain")
                .body(Cow::Borrowed(&b"not found"[..]))
                .unwrap();
        }
    };
    SERVED.lock().unwrap().push(path.clone());
    println!("asset 200 {path} ({} bytes)", body.len());
    Response::builder().header(CONTENT_TYPE, mime).body(Cow::Borrowed(body)).unwrap()
}

/// Allow only our own scheme; log and block everything else.
pub fn allow_navigation(url: &str) -> bool {
    if url.starts_with(&origin_prefix()) {
        true
    } else {
        BLOCKED_NAVS.fetch_add(1, Ordering::SeqCst);
        println!("blocked navigation {url}");
        false
    }
}
