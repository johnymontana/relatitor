//! The bridge transport: how the typed messages of `relatitor_core::graph::bridge`
//! reach the page and come back (ADR-0009).
//!
//! The page posts [`FromPage`] messages with `window.ipc.postMessage(JSON)`. Rust runs
//! [`script`] with `evaluate_script` to deliver a [`Command`]. [`Link`] holds what does
//! not depend on the web view: request ids, the queue of commands sent before the page
//! is ready, the version check, and the resend after a reload. It is unit-tested on
//! every platform.

pub use relatitor_core::graph::bridge::{BRIDGE_VERSION, Command, FromPage, ToPage};

/// The script that delivers `cmd`. It is wrapped so that a failure inside the page,
/// including a page with no bridge yet, comes back to Rust as a [`FromPage::Error`]
/// instead of being dropped by `evaluate_script`.
pub fn script(cmd: &Command) -> String {
    // JSON is a JavaScript expression (since ES2019 it may hold U+2028 and U+2029), so
    // text inside a command stays text.
    let json = serde_json::to_string(cmd).expect("a bridge command serializes");
    format!(
        "try{{window.nvlBridge.receive({json})}}catch(e){{window.ipc.postMessage(JSON.stringify({{t:'error',message:'bridge eval: '+((e&&e.message)||e)}}))}}"
    )
}

/// Reads a page message. An unreadable one becomes an error message, so it surfaces
/// like any other page failure.
pub fn parse(raw: &str) -> FromPage {
    serde_json::from_str(raw).unwrap_or_else(|err| FromPage::Error {
        // Both the raw message and the parser's error can include field
        // selections. Only report the category and location to the log.
        message: format!(
            "unreadable page message ({:?} at line {}, column {})",
            err.classify(),
            err.line(),
            err.column()
        ),
    })
}

/// The Rust end of the bridge, apart from the web view itself.
#[derive(Debug, Default)]
pub struct Link {
    ready: bool,
    /// How many times the page has reported ready: more than once means it reloaded.
    loads: u32,
    outbox: Vec<Command>,
    last_req: u64,
}

// `is_ready` and `queued` are for owners and tests; the surface itself does not ask.
#[allow(dead_code)]
impl Link {
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the page takes commands now.
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    /// How many times the page has loaded.
    pub fn loads(&self) -> u32 {
        self.loads
    }

    /// Commands waiting for the page.
    pub fn queued(&self) -> &[Command] {
        &self.outbox
    }

    /// Gives `body` a fresh request id. Returns the command to deliver now, or none if
    /// it was queued until the page is ready.
    pub fn send(&mut self, body: ToPage) -> (u64, Option<Command>) {
        self.last_req += 1;
        let cmd = Command {
            req_id: Some(self.last_req),
            body,
        };
        if self.ready {
            (self.last_req, Some(cmd))
        } else {
            self.outbox.push(cmd);
            (self.last_req, None)
        }
    }

    /// The page is about to reload: queue commands until it is ready again.
    pub fn reloading(&mut self) {
        self.ready = false;
    }

    /// The page reported ready. Returns the commands to deliver now, in order: after a
    /// reload, first the current state from `state` (theme, style and a full snapshot
    /// of the graph), then anything queued. A page of another bridge version is
    /// refused and stays not ready.
    pub fn on_ready(
        &mut self,
        version: u32,
        state: impl FnOnce() -> Vec<ToPage>,
    ) -> Result<Vec<Command>, String> {
        if version != BRIDGE_VERSION {
            self.ready = false;
            return Err(format!(
                "the graph page speaks bridge version {version}, the app {BRIDGE_VERSION}; rebuild the web bundle"
            ));
        }
        self.loads += 1;
        self.ready = true;
        let mut out = Vec::new();
        if self.loads > 1 {
            for body in state() {
                self.last_req += 1;
                out.push(Command {
                    req_id: Some(self.last_req),
                    body,
                });
            }
        }
        out.append(&mut self.outbox);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use relatitor_core::graph::{GraphModel, Selection};
    use serde_json::{Value, json};

    use super::*;

    fn names(cmds: &[Command]) -> Vec<&'static str> {
        cmds.iter().map(|c| c.body.name()).collect()
    }

    #[test]
    fn scripts_are_wrapped_so_page_failures_come_back() {
        let cmd = Command {
            req_id: Some(1),
            body: ToPage::Fit { nodes: vec![] },
        };
        let script = script(&cmd);
        assert!(script.starts_with("try{window.nvlBridge.receive({"));
        assert!(script.contains(r#""cmd":"fit""#));
        assert!(script.contains("catch(e){window.ipc.postMessage("));
        assert!(script.contains("t:'error',message:"));
    }

    #[test]
    fn text_in_a_command_cannot_break_out_of_the_script() {
        let mut model = GraphModel::new();
        let mut node = crate::graph::page::sample_graph().nodes()[0].clone();
        node.caption = "})}catch(e){alert(1)}//\u{2028}".into();
        let body = model.add(vec![node], vec![]).unwrap();
        let cmd = Command {
            req_id: Some(1),
            body,
        };
        let script = script(&cmd);
        // The argument is exactly the command's JSON, so the caption stays a string.
        let json = serde_json::to_string(&cmd).unwrap();
        let start = "try{window.nvlBridge.receive(".len();
        assert_eq!(&script[start..start + json.len()], json);
        assert!(script[start + json.len()..].starts_with(")}catch(e){window.ipc"));
        let back: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            back["nodes"][0]["caption"],
            "})}catch(e){alert(1)}//\u{2028}"
        );
    }

    #[test]
    fn page_messages_parse_and_bad_ones_become_errors() {
        assert_eq!(
            parse(r#"{"t":"canvasClick","modifiers":{"shift":false,"ctrl":false,"alt":false,"meta":true}}"#)
                .name(),
            "canvasClick"
        );
        let FromPage::Error { message } = parse(r#"{"t":"teleport"}"#) else {
            panic!("an unknown message is an error");
        };
        assert!(!message.contains("teleport"), "{message}");
        assert!(message.contains("line 1, column"), "{message}");
        assert!(matches!(parse("not json"), FromPage::Error { .. }));
    }

    #[test]
    fn malformed_edit_replies_keep_field_contents_out_of_diagnostics() {
        for raw in [
            r#"{"t":"ack","cmd":"editField","reqId":"private-id","ok":true,"detail":"private-value"}"#,
            r#"{"t":"ack","cmd":"editField","reqId":3,"ok":true,"detail":"private-value\ud800"}"#,
        ] {
            let FromPage::Error { message } = parse(raw) else {
                panic!("invalid reply")
            };
            assert!(message.starts_with("unreadable page message"));
            assert!(!message.contains("private"), "{message}");
        }
    }

    #[test]
    fn commands_wait_until_the_page_is_ready() {
        let mut link = Link::new();
        let (first, now) = link.send(ToPage::Fit { nodes: vec![] });
        assert!(now.is_none());
        let (second, _) = link.send(ToPage::Zoom { scale: 2. });
        assert_eq!((first, second), (1, 2));
        assert_eq!(link.queued().len(), 2);

        let out = link
            .on_ready(BRIDGE_VERSION, || panic!("no resend on the first load"))
            .unwrap();
        assert_eq!(names(&out), ["fit", "zoom"]);
        assert_eq!(out[0].req_id, Some(1));
        assert!(link.queued().is_empty());
        assert!(link.is_ready());

        let (third, now) = link.send(ToPage::Fit { nodes: vec![] });
        assert_eq!(third, 3);
        assert_eq!(now.unwrap().req_id, Some(3));
    }

    #[test]
    fn a_second_ready_resends_the_state_then_the_queue() {
        let mut model = GraphModel::new();
        model
            .add(crate::graph::page::sample_graph().nodes().to_vec(), vec![])
            .unwrap();
        model.select(Selection::of_nodes(["c1"]));
        let mut link = Link::new();
        link.on_ready(BRIDGE_VERSION, Vec::new).unwrap();
        link.reloading();
        assert!(!link.is_ready());
        let (_, now) = link.send(ToPage::Fit { nodes: vec![] });
        assert!(now.is_none(), "queued while the page reloads");

        let out = link
            .on_ready(BRIDGE_VERSION, || vec![model.snapshot()])
            .unwrap();
        assert_eq!(names(&out), ["setGraph", "fit"]);
        assert_eq!(link.loads(), 2);
        let snapshot = serde_json::to_value(&out[0]).unwrap();
        assert_eq!(
            snapshot["selection"],
            json!({ "nodes": ["c1"], "relationships": [] })
        );
        assert_eq!(snapshot["nodes"].as_array().unwrap().len(), 5);
        // Request ids stay unique across the resend.
        let ids: Vec<Option<u64>> = out.iter().map(|c| c.req_id).collect();
        assert_eq!(ids, [Some(2), Some(1)]);
    }

    #[test]
    fn a_page_of_another_version_is_refused() {
        let mut link = Link::new();
        link.send(ToPage::Fit { nodes: vec![] });
        let err = link.on_ready(BRIDGE_VERSION + 1, Vec::new).unwrap_err();
        assert!(err.contains("bridge version"), "{err}");
        assert!(!link.is_ready());
        assert_eq!(
            link.queued().len(),
            1,
            "the queue waits for a page that fits"
        );
    }
}
