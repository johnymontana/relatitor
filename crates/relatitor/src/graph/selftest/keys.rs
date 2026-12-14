//! In-process keyboard and click probes for the native graph surface.

use super::*;
use crate::graph::host::{KEY_C, KEY_J, KEY_K, KEY_V, KEY_Z, SyntheticKey as Key};
use gpui::Focusable as _;

/// The key stages (ADR-0010). Every key and click is an NSEvent posted to the app's
/// own event queue (in-process input, see `host::NativeHost::post_key`): it takes the
/// path a real key takes once AppKit has it, but it is not a key from the keyboard,
/// and input methods are not involved. The lines say so.
impl SelfTest {
    pub(super) fn run_key_stages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ready = self.before_key_probes(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if ready.await.is_err() {
                return;
            }
            st(format!(
                "preflight stage=Keys ({})",
                preflight::key_window_report()
            ));

            page_keys(&this, cx).await;
            field_keys(&this, cx).await;
            context_menu(&this, cx).await;
            focus_transfer(&this, cx).await;
            gpui_field(&this, cx).await;
            control_shortcut(&this, cx).await;
            st("keys ok");
            this.update(cx, |this, _| this.finish()).ok();
        })
        .detach();
    }

    /// Sends `body` and returns the page's acknowledgement detail when it comes.
    fn page_call(
        &mut self,
        body: ToPage,
        cx: &mut Context<Self>,
    ) -> futures::channel::oneshot::Receiver<Value> {
        let (tx, rx) = futures::channel::oneshot::channel();
        self.waiting.push((body.name(), tx));
        self.surface.update(cx, |surface, _| surface.send(body));
        rx
    }
}

fn cmd(code: u16, chars: &'static str) -> Key {
    Key::letter(code, chars).with_command()
}

async fn page_keys(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) {
    // The page takes the keyboard, as a click on the graph gives it.
    this.update_in(cx, |this, window, cx| {
        this.surface
            .update(cx, |surface, cx| surface.focus_page(window, cx))
    })
    .ok();
    pause(cx, 400).await;
    let (gpui_says, appkit_says) = this
        .update_in(cx, |this, window, cx| {
            (
                this.surface.read(cx).page_has_focus(window, cx),
                this.host_check(cx, |h| h.page_is_first_responder()),
            )
        })
        .unwrap_or_default();
    if !gpui_says || !appkit_says {
        fail(
            exit::KEYS,
            format!(
                "keys: the page did not take the keyboard (GPUI focus={gpui_says}, AppKit first responder={appkit_says})"
            ),
        );
    }
    st("keys page has the keyboard gpuiFocus=true firstResponder=page input=in-process");

    // 1. Backspace in the page fires no GPUI action.
    call(
        this,
        cx,
        ToPage::KeyProbe {
            field: false,
            prevent_default: false,
        },
    )
    .await;
    let before = counts(this, cx);
    press(this, cx, Key::BACKSPACE);
    pause(cx, 700).await;
    let report = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    let erased = after.erase - before.erase;
    st(format!(
        "keys page backspace pageSaw={} unhandledKey={} gpuiGotItBack={} gpuiActions={erased}",
        page_saw(&report, "Backspace"),
        after.unhandled.len() > before.unhandled.len(),
        after.blocked.len() > before.blocked.len(),
    ));
    if !page_saw(&report, "Backspace") {
        fail(
            exit::KEYS,
            format!("keys: the page never saw Backspace: {report}"),
        );
    }
    if erased != 0 {
        fail(
            exit::KEYS,
            "keys: Backspace in the page fired a GPUI action",
        );
    }

    // 2. A command shortcut from the page reaches GPUI.
    let before = counts(this, cx);
    press(this, cx, cmd(KEY_J, "j"));
    pause(cx, 700).await;
    let report = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    let fired = after.shortcut - before.shortcut;
    st(format!(
        "keys page cmd-j gpuiActions={fired} pageSaw={}",
        page_saw(&report, "j")
    ));
    if fired != 1 {
        fail(
            exit::KEYS,
            format!("keys: Cmd-J from the page fired {fired} GPUI actions, not 1"),
        );
    }

    // 3. Open item: does preventDefault in the page keep a key from GPUI?
    call(
        this,
        cx,
        ToPage::KeyProbe {
            field: false,
            prevent_default: true,
        },
    )
    .await;
    let before = counts(this, cx);
    press(this, cx, Key::X);
    pause(cx, 700).await;
    press(this, cx, cmd(KEY_J, "j"));
    pause(cx, 700).await;
    let report = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    st(format!(
        "keys finding preventDefault plain: pagePrevented={} gpuiGotItBack={}",
        page_prevented(&report, "x"),
        after.blocked.len() > before.blocked.len(),
    ));
    st(format!(
        "keys finding preventDefault command: pageSaw={} pagePrevented={} gpuiAction={}",
        page_saw(&report, "j"),
        page_prevented(&report, "j"),
        after.shortcut > before.shortcut,
    ));
}

async fn field_keys(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) {
    // 4. Typing, deletion, and the six field shortcuts. Both fields use
    // the run's private clipboard, leaving the system clipboard untouched.
    call(
        this,
        cx,
        ToPage::KeyProbe {
            field: true,
            prevent_default: false,
        },
    )
    .await;
    pause(cx, 300).await;
    let before = counts(this, cx);
    for key in [Key::A, Key::B, Key::BACKSPACE] {
        press(this, cx, key);
        pause(cx, 300).await;
    }
    pause(cx, 400).await;
    let typed = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    st(format!(
        "keys field typing value={} gpuiActions={} gpuiGotKeysBack={} unhandledKey={}",
        typed["field"],
        after.erase - before.erase,
        after.blocked.len() - before.blocked.len(),
        after.unhandled.len() - before.unhandled.len(),
    ));
    if after.erase != before.erase {
        fail(
            exit::KEYS,
            "keys: Backspace in an in-page text field fired a GPUI action",
        );
    }
    if typed["field"] != "a"
        || typed["fieldSettings"]
            != serde_json::json!({
                "autocorrect": "off", "autocapitalize": "off", "spellcheck": false
            })
    {
        fail(
            exit::KEYS,
            "keys: unexpected typed value or autocorrection enabled",
        );
    }
    edit_sequence(this, cx, true).await;

    // A bound command shortcut typed in the field.
    let before = counts(this, cx);
    press(this, cx, cmd(KEY_J, "j"));
    pause(cx, 700).await;
    let report = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    let fired = after.shortcut - before.shortcut;
    st(format!(
        "keys field cmd-j gpuiActions={fired} pageSaw={} gpuiSaw={}",
        page_saw(&report, "j"),
        after.gpui[before.gpui.len()..].join(","),
    ));
    if fired != 1 {
        fail(
            exit::KEYS,
            format!("keys: Cmd-J in an in-page text field fired {fired} GPUI actions, not 1"),
        );
    }
}

/// Start with "a". The same native key events exercise the GPUI input
/// and the graph page. Check each result so a pair of no-ops cannot pass.
async fn edit_sequence(
    this: &gpui::WeakEntity<SelfTest>,
    cx: &mut gpui::AsyncWindowContext,
    page: bool,
) {
    let target = if page { "page" } else { "gpui" };
    for (step, key, expected, clip) in [
        ("select-all", Key::A.with_command(), "a", None),
        ("copy", cmd(KEY_C, "c"), "a", Some("a")),
        ("replace", Key::B, "b", Some("a")),
        ("select-again", Key::A.with_command(), "b", Some("a")),
        ("cut", Key::X.with_command(), "", Some("b")),
        ("paste", cmd(KEY_V, "v"), "b", Some("b")),
        ("undo", cmd(KEY_Z, "z"), "", Some("b")),
        ("redo", cmd(KEY_Z, "Z").with_shift(), "b", Some("b")),
    ] {
        press(this, cx, key);
        pause(cx, 300).await;
        let read = if page {
            let report = call(this, cx, ToPage::KeyReport).await;
            if step.starts_with("select") && report["selected"] != expected {
                fail(
                    exit::KEYS,
                    format!("keys: {target} {step} did not select the text"),
                );
            }
            report["field"].as_str().unwrap_or_default().to_owned()
        } else {
            this.read_with(cx, |s, cx| s.input.read(cx).text().to_owned())
                .unwrap()
        };
        let copied = this
            .read_with(cx, |_, cx| crate::ui::text_clipboard::read(cx))
            .unwrap();
        if read != expected || clip.is_some() && copied.as_deref() != clip {
            fail(
                exit::KEYS,
                format!(
                    "keys: {target} {step} did not yield the expected field and private clipboard"
                ),
            );
        }
    }
    st(format!(
        "keys {target} edit ok select-all copy cut paste undo redo clipboard=private"
    ));
}

async fn gpui_field(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) {
    this.update_in(cx, |s, window, cx| {
        window.focus(&s.input.read(cx).focus_handle(cx), cx);
    })
    .ok();
    pause(cx, 300).await;
    press(this, cx, Key::A);
    pause(cx, 300).await;
    edit_sequence(this, cx, false).await;
    let before = counts(this, cx);
    press(this, cx, cmd(KEY_J, "j"));
    pause(cx, 300).await;
    if counts(this, cx).shortcut - before.shortcut != 1 {
        fail(exit::KEYS, "keys: Cmd-J from a GPUI field must fire once");
    }
    this.update_in(cx, |s, window, cx| window.focus(&s.probe_focus, cx))
        .ok();
    pause(cx, 300).await;
}

async fn context_menu(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) {
    // 5. Open item: a right click on the graph.
    call(
        this,
        cx,
        ToPage::KeyProbe {
            field: false,
            prevent_default: false,
        },
    )
    .await;
    let before = counts(this, cx);
    this.update(cx, |this, cx| {
        if let Some(host) = this.surface.read(cx).host()
            && let Err(err) = host.post_right_click()
        {
            fail(
                exit::KEYS,
                format!("keys: could not post a right click: {err}"),
            );
        }
    })
    .ok();
    pause(cx, 800).await;
    let after = counts(this, cx);
    st(format!(
        "keys finding right click: contextMenu={} input=in-process",
        after.context_menus > before.context_menus
    ));
}

async fn focus_transfer(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) {
    // 6. A GPUI element takes the keyboard back: the same binding fires.
    this.update_in(cx, |this, window, cx| window.focus(&this.probe_focus, cx))
        .ok();
    pause(cx, 400).await;
    let (page_focus, first_responder) = this
        .update_in(cx, |this, window, cx| {
            (
                this.surface.read(cx).page_has_focus(window, cx),
                this.host_check(cx, |h| h.page_is_first_responder()),
            )
        })
        .unwrap_or((true, true));
    if page_focus || first_responder {
        fail(
            exit::KEYS,
            format!(
                "keys: the GPUI element did not take the keyboard back (page focus={page_focus}, first responder={first_responder})"
            ),
        );
    }
    call(
        this,
        cx,
        ToPage::KeyProbe {
            field: false,
            prevent_default: false,
        },
    )
    .await;
    let before = counts(this, cx);
    press(this, cx, Key::BACKSPACE);
    pause(cx, 500).await;
    press(this, cx, cmd(KEY_J, "j"));
    pause(cx, 700).await;
    let report = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    let page_keys = report["keys"].as_array().map_or(0, Vec::len);
    st(format!(
        "keys gpui element backspace gpuiActions={} cmd-j gpuiActions={} pageSawKeys={page_keys}",
        after.erase - before.erase,
        after.shortcut - before.shortcut,
    ));
    if after.erase - before.erase != 1 || after.shortcut - before.shortcut != 1 {
        fail(
            exit::KEYS,
            "keys: with a GPUI element focused, Backspace and Cmd-J must each fire their binding once",
        );
    }
}

async fn control_shortcut(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) {
    // 7. Control with a letter (ADR-0010, issue #123): a plain key on macOS.
    // With the GPUI element focused, Control-K fires its binding once.
    let ctrl_k = Key::letter(KEY_K, "k").with_control();
    let before = counts(this, cx);
    press(this, cx, ctrl_k);
    pause(cx, 700).await;
    let after = counts(this, cx);
    let from_gpui = after.control - before.control;
    // With the page focused, the guard keeps it from GPUI's bindings.
    this.update_in(cx, |this, window, cx| {
        this.surface
            .update(cx, |surface, cx| surface.focus_page(window, cx))
    })
    .ok();
    pause(cx, 400).await;
    call(
        this,
        cx,
        ToPage::KeyProbe {
            field: false,
            prevent_default: false,
        },
    )
    .await;
    let before = counts(this, cx);
    press(this, cx, ctrl_k);
    pause(cx, 700).await;
    let report = call(this, cx, ToPage::KeyReport).await;
    let after = counts(this, cx);
    let from_page = after.control - before.control;
    let kept = after.blocked[before.blocked.len()..]
        .iter()
        .any(|key| key == "ctrl-k");
    st(format!(
        "keys ctrl-k gpui element gpuiActions={from_gpui} page gpuiActions={from_page} pageSaw={} gpuiKeptIt={kept}",
        page_saw(&report, "k"),
    ));
    if from_gpui != 1 {
        fail(
            exit::KEYS,
            format!(
                "keys: Control-K with a GPUI element focused fired {from_gpui} GPUI actions, not 1"
            ),
        );
    }
    if from_page != 0 || !kept {
        fail(
            exit::KEYS,
            format!(
                "keys: Control-K in the page must be a plain key on macOS (gpuiActions={from_page}, kept from bindings={kept})"
            ),
        );
    }
}

async fn pause(cx: &mut gpui::AsyncWindowContext, ms: u64) {
    cx.background_executor()
        .timer(Duration::from_millis(ms))
        .await;
}

fn counts(this: &gpui::WeakEntity<SelfTest>, cx: &mut gpui::AsyncWindowContext) -> KeyCounts {
    this.read_with(cx, |this, _| this.keys.clone())
        .unwrap_or_default()
}

fn press(
    this: &gpui::WeakEntity<SelfTest>,
    cx: &mut gpui::AsyncWindowContext,
    key: crate::graph::host::SyntheticKey,
) {
    this.update(cx, |this, cx| {
        if let Some(host) = this.surface.read(cx).host()
            && let Err(err) = host.post_key(key)
        {
            fail(exit::KEYS, format!("keys: could not post {key:?}: {err}"));
        }
    })
    .ok();
}

async fn call(
    this: &gpui::WeakEntity<SelfTest>,
    cx: &mut gpui::AsyncWindowContext,
    body: ToPage,
) -> Value {
    let name = body.name();
    let Ok(rx) = this.update(cx, |this, cx| this.page_call(body, cx)) else {
        fail(
            exit::KEYS,
            format!("keys: the self-test went away before {name}"),
        );
    };
    rx.await
        .unwrap_or_else(|_| fail(exit::KEYS, format!("keys: no answer to {name}")))
}

/// Whether the page's key log has a key down for `key`.
fn page_saw(report: &Value, key: &str) -> bool {
    page_key(report, key).is_some()
}

/// Whether the page's key down for `key` was stopped with `preventDefault`.
fn page_prevented(report: &Value, key: &str) -> bool {
    page_key(report, key).is_some_and(|k| k["prevented"] == true)
}

fn page_key<'a>(report: &'a Value, key: &str) -> Option<&'a Value> {
    report["keys"].as_array()?.iter().find(|k| {
        k["key"]
            .as_str()
            .is_some_and(|k| k.eq_ignore_ascii_case(key))
    })
}
