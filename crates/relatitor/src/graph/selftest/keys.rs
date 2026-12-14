//! In-process keyboard and click probes for the native graph surface.

use super::*;

/// The key stages (ADR-0010). Every key and click is an NSEvent posted to the app's
/// own event queue (in-process input, see `host::NativeHost::post_key`): it takes the
/// path a real key takes once AppKit has it, but it is not a key from the keyboard,
/// and input methods are not involved. The lines say so.
impl SelfTest {
    pub(super) fn run_key_stages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::graph::host::{KEY_C, KEY_J, KEY_K, KEY_V, KEY_Z, SyntheticKey as Key};

        let ready = self.before_key_probes(window, cx);
        let cmd = |code, chars| Key::letter(code, chars).with_command();
        cx.spawn_in(window, async move |this, cx| {
            if ready.await.is_err() {
                return;
            }
            st(format!("preflight stage=Keys ({})", preflight::key_window_report()));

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
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            press(&this, cx, Key::BACKSPACE);
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let erased = after.erase - before.erase;
            st(format!(
                "keys page backspace pageSaw={} unhandledKey={} gpuiGotItBack={} gpuiActions={erased}",
                page_saw(&report, "Backspace"),
                after.unhandled.len() > before.unhandled.len(),
                after.blocked.len() > before.blocked.len(),
            ));
            if !page_saw(&report, "Backspace") {
                fail(exit::KEYS, format!("keys: the page never saw Backspace: {report}"));
            }
            if erased != 0 {
                fail(exit::KEYS, "keys: Backspace in the page fired a GPUI action");
            }

            // 2. A command shortcut from the page reaches GPUI.
            let before = counts(&this, cx);
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            let fired = after.shortcut - before.shortcut;
            st(format!(
                "keys page cmd-j gpuiActions={fired} pageSaw={}",
                page_saw(&report, "j")
            ));
            if fired != 1 {
                fail(exit::KEYS, format!("keys: Cmd-J from the page fired {fired} GPUI actions, not 1"));
            }

            // 3. Open item: does preventDefault in the page keep a key from GPUI?
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: true }).await;
            let before = counts(&this, cx);
            press(&this, cx, Key::X);
            pause(cx, 700).await;
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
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

            // 4. Open items: typing, Backspace, Cmd-Z, Cmd-C and Cmd-V in an in-page
            // text field. The caret is collapsed for Cmd-C, so nothing is copied, and
            // the page cancels the paste, so the clipboard is neither read nor changed.
            call(&this, cx, ToPage::KeyProbe { field: true, prevent_default: false }).await;
            pause(cx, 300).await;
            let before = counts(&this, cx);
            for key in [Key::A, Key::B, Key::BACKSPACE] {
                press(&this, cx, key);
                pause(cx, 300).await;
            }
            pause(cx, 400).await;
            let typed = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
            st(format!(
                "keys field typing value={} gpuiActions={} gpuiGotKeysBack={} unhandledKey={}",
                typed["field"],
                after.erase - before.erase,
                after.blocked.len() - before.blocked.len(),
                after.unhandled.len() - before.unhandled.len(),
            ));
            if after.erase != before.erase {
                fail(exit::KEYS, "keys: Backspace in an in-page text field fired a GPUI action");
            }
            for (key, letter) in [
                (cmd(KEY_Z, "z"), "z"),
                (cmd(KEY_C, "c"), "c"),
                (cmd(KEY_V, "v"), "v"),
            ] {
                call(&this, cx, ToPage::KeyProbe { field: true, prevent_default: false }).await;
                // The field starts empty again: type into it, so undo has something.
                press(&this, cx, Key::A);
                pause(cx, 300).await;
                let typed = call(&this, cx, ToPage::KeyReport).await;
                let skip = typed["events"].as_array().map_or(0, Vec::len);
                let before = counts(&this, cx);
                press(&this, cx, key);
                pause(cx, 700).await;
                let report = call(&this, cx, ToPage::KeyReport).await;
                let after = counts(&this, cx);
                st(format!(
                    "keys finding field cmd-{letter}: valueBefore={} valueAfter={} pageSaw={} newEvents={} gpuiSaw={}",
                    typed["field"],
                    report["field"],
                    page_saw(&report, letter),
                    events_after(&report, skip),
                    after.gpui[before.gpui.len()..].join(","),
                ));
            }

            // A bound command shortcut typed in the field.
            let before = counts(&this, cx);
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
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

            // 5. Open item: a right click on the graph.
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            this.update(cx, |this, cx| {
                if let Some(host) = this.surface.read(cx).host()
                    && let Err(err) = host.post_right_click()
                {
                    fail(exit::KEYS, format!("keys: could not post a right click: {err}"));
                }
            })
            .ok();
            pause(cx, 800).await;
            let after = counts(&this, cx);
            st(format!(
                "keys finding right click: contextMenu={} input=in-process",
                after.context_menus > before.context_menus
            ));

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
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            press(&this, cx, Key::BACKSPACE);
            pause(cx, 500).await;
            press(&this, cx, cmd(KEY_J, "j"));
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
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

            // 7. Control with a letter (ADR-0010, issue #123): a plain key on macOS.
            // With the GPUI element focused, Control-K fires its binding once.
            let ctrl_k = Key::letter(KEY_K, "k").with_control();
            let before = counts(&this, cx);
            press(&this, cx, ctrl_k);
            pause(cx, 700).await;
            let after = counts(&this, cx);
            let from_gpui = after.control - before.control;
            // With the page focused, the guard keeps it from GPUI's bindings.
            this.update_in(cx, |this, window, cx| {
                this.surface
                    .update(cx, |surface, cx| surface.focus_page(window, cx))
            })
            .ok();
            pause(cx, 400).await;
            call(&this, cx, ToPage::KeyProbe { field: false, prevent_default: false }).await;
            let before = counts(&this, cx);
            press(&this, cx, ctrl_k);
            pause(cx, 700).await;
            let report = call(&this, cx, ToPage::KeyReport).await;
            let after = counts(&this, cx);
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
                    format!("keys: Control-K with a GPUI element focused fired {from_gpui} GPUI actions, not 1"),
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

/// The page's editing events after the first `skip`, as `type:detail` words.
fn events_after(report: &Value, skip: usize) -> String {
    let words: Vec<String> = report["events"]
        .as_array()
        .map(|events| {
            events
                .iter()
                .skip(skip)
                .map(|e| {
                    let kind = e["type"].as_str().unwrap_or_default();
                    match e["detail"].as_str().unwrap_or_default() {
                        "" => kind.to_string(),
                        detail => format!("{kind}:{detail}"),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if words.is_empty() {
        "none".into()
    } else {
        words.join(",")
    }
}
