//! The typed bridge between Rust and the graph page (ADR-0009).
//!
//! The page posts [`FromJs`] messages with `window.ipc.postMessage(JSON.stringify(msg))`.
//! Rust sends [`ToJs`] commands with `evaluate_script`, through [`ToJs::script`].
//!
//! The message set is what the graph surface and its self-test need, no more. It is an
//! internal API, versioned with the app; `web/src/main.js` is the other half.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::page::{PageNode, PageRel, PageTheme};

/// A message from the page.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "t", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum FromJs {
    /// The page has loaded and `window.nvlBridge` exists. Commands may be sent.
    Ready {
        w: f64,
        h: f64,
        webgl2: bool,
        href: String,
    },
    /// NVL has drawn the graph. `non_blank` is false if its canvases came out empty.
    Rendered {
        node_count: usize,
        rel_count: usize,
        non_blank: bool,
        colours: usize,
        why: String,
    },
    NodeClick {
        id: String,
        labels: Vec<String>,
        properties: Value,
        /// `false` for a real click, or the path a synthetic one took.
        synthetic: Value,
    },
    CanvasClick,
    NodesMoved {
        positions: Vec<Pos>,
        synthetic: Value,
    },
    /// The page's graph container changed size, in CSS pixels.
    Resized {
        w: f64,
        h: f64,
    },
    /// The answer to a command that carries a `req_id`.
    Ack {
        cmd: String,
        req_id: Option<u64>,
        ok: bool,
        detail: Value,
    },
    /// The answer to [`ToJs::OfflineReport`].
    Resources {
        origin: String,
        names: Vec<String>,
    },
    /// A script error, a content security policy violation or an unhandled rejection.
    Error {
        msg: String,
    },
}

/// A node position in graph coordinates.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Pos {
    pub id: String,
    pub x: f64,
    pub y: f64,
}

/// A command to the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ToJs {
    /// Add one node and a relationship to it. Rust has already added both to its graph.
    AddNodeAndRel {
        node: PageNode,
        rel: PageRel,
        req_id: u64,
    },
    /// Zoom to fit every node.
    Fit { req_id: u64 },
    /// Recolour the page: canvas, text and label fills.
    Theme { theme: PageTheme, req_id: u64 },
    /// Self-test only: drag the first node with synthetic DOM mouse events.
    SelftestDrag { req_id: u64 },
    /// Self-test only: report the page origin and the resources it loaded.
    OfflineReport,
}

impl ToJs {
    /// The script that delivers this command. It is wrapped so that a failure inside
    /// the page (no `nvlBridge` yet, or after a reload) comes back to Rust as an
    /// [`FromJs::Error`] instead of being dropped by `evaluate_script`.
    pub fn script(&self) -> String {
        let json = serde_json::to_string(self).expect("a bridge command serializes");
        format!(
            "try{{window.nvlBridge.receive({json})}}catch(e){{window.ipc.postMessage(JSON.stringify({{t:'error',msg:'bridge eval: '+((e&&e.message)||e)}}))}}"
        )
    }

    /// The command name the page acknowledges with.
    pub fn name(&self) -> &'static str {
        match self {
            Self::AddNodeAndRel { .. } => "addNodeAndRel",
            Self::Fit { .. } => "fit",
            Self::Theme { .. } => "theme",
            Self::SelftestDrag { .. } => "selftestDrag",
            Self::OfflineReport => "offlineReport",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn page_messages_parse() {
        let ready: FromJs = serde_json::from_str(
            r#"{"t":"ready","w":800,"h":600,"webgl2":true,"href":"relatitor://localhost/index.html"}"#,
        )
        .unwrap();
        assert_eq!(
            ready,
            FromJs::Ready {
                w: 800.,
                h: 600.,
                webgl2: true,
                href: "relatitor://localhost/index.html".into()
            }
        );

        let rendered: FromJs = serde_json::from_str(
            r#"{"t":"rendered","nodeCount":6,"relCount":6,"nonBlank":true,"colours":40,"why":"layoutDone"}"#,
        )
        .unwrap();
        assert!(matches!(
            rendered,
            FromJs::Rendered {
                node_count: 6,
                non_blank: true,
                ..
            }
        ));

        let ack: FromJs = serde_json::from_str(
            r#"{"t":"ack","cmd":"fit","reqId":3,"ok":true,"detail":{"nodes":6}}"#,
        )
        .unwrap();
        assert_eq!(
            ack,
            FromJs::Ack {
                cmd: "fit".into(),
                req_id: Some(3),
                ok: true,
                detail: json!({ "nodes": 6 })
            }
        );

        let moved: FromJs = serde_json::from_str(
            r#"{"t":"nodesMoved","positions":[{"id":"p1","x":1.5,"y":-2}],"synthetic":"dom-events"}"#,
        )
        .unwrap();
        assert_eq!(
            moved,
            FromJs::NodesMoved {
                positions: vec![Pos {
                    id: "p1".into(),
                    x: 1.5,
                    y: -2.
                }],
                synthetic: json!("dom-events")
            }
        );

        assert_eq!(
            serde_json::from_str::<FromJs>(r#"{"t":"canvasClick"}"#).unwrap(),
            FromJs::CanvasClick
        );
    }

    #[test]
    fn unknown_messages_are_refused() {
        assert!(serde_json::from_str::<FromJs>(r#"{"t":"teleport"}"#).is_err());
        assert!(serde_json::from_str::<FromJs>(r#"{"w":1}"#).is_err());
    }

    #[test]
    fn commands_serialize_in_the_shape_the_page_reads() {
        assert_eq!(
            serde_json::to_value(ToJs::Fit { req_id: 7 }).unwrap(),
            json!({ "cmd": "fit", "reqId": 7 })
        );
        assert_eq!(
            serde_json::to_value(ToJs::OfflineReport).unwrap(),
            json!({ "cmd": "offlineReport" })
        );
        assert_eq!(
            serde_json::to_value(ToJs::SelftestDrag { req_id: 1 }).unwrap()["cmd"],
            "selftestDrag"
        );
    }

    #[test]
    fn every_command_names_itself_as_it_serializes() {
        let theme = PageTheme::from_theme(&crate::theme::Theme::dark());
        let sample = super::super::page::PageGraph::sample();
        for cmd in [
            ToJs::AddNodeAndRel {
                node: sample.nodes[0].clone(),
                rel: sample.rels[0].clone(),
                req_id: 1,
            },
            ToJs::Fit { req_id: 2 },
            ToJs::Theme { theme, req_id: 3 },
            ToJs::SelftestDrag { req_id: 4 },
            ToJs::OfflineReport,
        ] {
            assert_eq!(serde_json::to_value(&cmd).unwrap()["cmd"], cmd.name());
        }
    }

    #[test]
    fn scripts_are_wrapped_so_page_failures_come_back() {
        let script = ToJs::Fit { req_id: 1 }.script();
        assert!(script.starts_with("try{window.nvlBridge.receive({"));
        assert!(script.contains(r#""cmd":"fit""#));
        assert!(script.contains("catch(e){window.ipc.postMessage("));
        assert!(script.contains("t:'error'"));
    }

    #[test]
    fn text_in_a_command_cannot_break_out_of_the_script() {
        let mut node = super::super::page::PageGraph::sample().nodes[0].clone();
        node.caption = "})}catch(e){alert(1)}//\u{2028}".into();
        let rel = super::super::page::PageGraph::sample().rels[0].clone();
        let cmd = ToJs::AddNodeAndRel {
            node,
            rel,
            req_id: 1,
        };
        let script = cmd.script();
        // The argument is exactly the command's JSON, which is a JavaScript expression
        // (JSON is a subset of JavaScript since ES2019), so the caption stays a string.
        let json = serde_json::to_string(&cmd).unwrap();
        let start = "try{window.nvlBridge.receive(".len();
        assert_eq!(&script[start..start + json.len()], json);
        assert!(script[start + json.len()..].starts_with(")}catch(e){window.ipc"));
        let back: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(back["node"]["caption"], "})}catch(e){alert(1)}//\u{2028}");
    }
}
