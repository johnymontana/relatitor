//! The settings every graph web view is built with, on macOS and Windows: the page
//! served from the binary, the navigation allow-list, the bridge's message handler,
//! the drop handler, the error guards and the background colour. Each host adds what
//! its platform needs and builds the view (`host.rs`, `child_host.rs`).

use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;

use super::assets::{self, AssetLog};

/// The native slot can show a file hover. Both hosts deliver drops,
/// including empty ones so a lost pasteboard still ends the hover.
#[derive(Debug, PartialEq, Eq)]
pub enum Drag {
    Hover(bool),
    Drop(Vec<std::path::PathBuf>),
}

fn file_drag(event: wry::DragDropEvent, track_hover: bool) -> Option<Drag> {
    use wry::DragDropEvent::{Drop, Enter, Leave};
    match event {
        Drop { paths, .. } => Some(Drag::Drop(paths)),
        Enter { paths, .. } if track_hover => Some(Drag::Hover(!paths.is_empty())),
        Leave if track_hover => Some(Drag::Hover(false)),
        _ => None,
    }
}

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

/// Whether the app handles a stage of a drag over the web view, which blocks the web
/// view's default for it. Always: a web view's default for a dropped file is to
/// navigate the page to it, and the page has nothing that takes a drop (no file input, and NVL uses pointer events, not HTML drag and drop). The
/// paths of a drop go to the owner.
fn drop_handled(_event: &wry::DragDropEvent) -> bool {
    true
}

/// A web view builder with the settings every host shares. `init_script` runs before
/// the page, ahead of the guards. Page messages go to `tx`; the paths of each file
/// drop on the view go to `drops`. What the page asks for is counted in `assets`.
pub fn builder(
    init_script: &str,
    background: (u8, u8, u8, u8),
    assets: Arc<AssetLog>,
    tx: UnboundedSender<String>,
    drops: UnboundedSender<Drag>,
) -> wry::WebViewBuilder<'static> {
    let protocol_log = assets.clone();
    let navigation_log = assets;
    wry::WebViewBuilder::new()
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
            let handled = drop_handled(&event);
            if let Some(drag) = file_drag(event, cfg!(target_os = "macos")) {
                drops.unbounded_send(drag).ok();
            }
            handled
        })
        .with_devtools(cfg!(debug_assertions))
        .with_background_color(background)
        .with_url(assets::start_url())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn every_stage_of_a_drag_is_kept_from_the_web_view() {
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

    #[test]
    fn native_hover_and_drop_only_hosts_translate_the_same_file_drag() {
        use wry::DragDropEvent::{Drop, Enter, Leave, Over};
        let paths = vec![PathBuf::from("/data/basic")];
        let position = (10, 20);
        for hover in [true, false] {
            let enter = Enter {
                position,
                paths: paths.clone(),
            };
            assert_eq!(file_drag(enter, hover), hover.then_some(Drag::Hover(true)));
            assert_eq!(file_drag(Over { position }, hover), None);
            assert_eq!(file_drag(Leave, hover), hover.then_some(Drag::Hover(false)));
            let text = Enter {
                position,
                paths: Vec::new(),
            };
            assert_eq!(file_drag(text, hover), hover.then_some(Drag::Hover(false)));
            for paths in [paths.clone(), Vec::new()] {
                let drop = Drop {
                    position,
                    paths: paths.clone(),
                };
                assert_eq!(file_drag(drop, hover), Some(Drag::Drop(paths)));
            }
        }
    }
}
