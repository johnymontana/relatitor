//! Quit is a decision about every writer lease, even from Fleet (#683).
use super::Shell;
use crate::{
    theme::{ActiveTheme, with_alpha},
    typography::{HEADING, SMALL},
    ui::{
        self,
        button::{Button, ButtonKind},
        popover::popover_panel,
    },
};
use gpui::{AnyElement, Context, FocusHandle, Window, deferred, div, prelude::*, px};
use relatitor_core::shell::{DatabaseId, QuitCheck, check_quit};

pub(super) struct Dialog {
    check: QuitCheck,
    previous: FocusHandle,
    first: FocusHandle,
    cancel: FocusHandle,
}

impl Shell {
    fn quit_check(&self) -> QuitCheck {
        check_quit(self.route.workspace().iter().filter_map(|db| {
            let id = db.id();
            Some((id, self.edits.stage(id)?, self.edits.busy(id)))
        }))
    }

    pub(crate) fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit.is_some() {
            return;
        }
        let check = self.quit_check();
        if check == QuitCheck::Ready {
            cx.quit();
            return;
        }
        let dialog = Dialog {
            check,
            previous: window
                .focused(cx)
                .unwrap_or_else(|| self.focus_handle.clone()),
            first: cx.focus_handle(),
            cancel: cx.focus_handle(),
        };
        window.focus(&dialog.cancel, cx);
        self.quit = Some(dialog);
        cx.notify();
    }

    /// A failed commit retains its stage. A successful one may have been
    /// the last dirty database. Never retry the commit itself.
    pub(super) fn resume_quit(&mut self, cx: &mut Context<Self>) {
        let check = self.quit_check();
        let Some(dialog) = &mut self.quit else { return };
        if dialog.check == QuitCheck::Waiting {
            dialog.check = check;
            if dialog.check == QuitCheck::Ready {
                cx.quit();
            }
            cx.notify();
        }
    }

    fn cancel_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.quit.take() {
            window.focus(&dialog.previous, cx);
            cx.notify();
        }
    }

    fn review_before_quit(&mut self, id: DatabaseId, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit.is_none()
            || !matches!(self.quit_check(), QuitCheck::Staged(dirty) if dirty.iter().any(|&(target, _)| target == id))
        {
            return;
        }
        self.quit = None;
        window.focus(&self.focus_handle, cx);
        self.activate_database(id, cx);
        self.open_review(id, cx);
    }

    fn discard_and_quit(&mut self, reviewed: &QuitCheck, cx: &mut Context<Self>) {
        let check = self.quit_check();
        let Some(dialog) = &mut self.quit else { return };
        if matches!(check, QuitCheck::Staged(_)) && &check == reviewed {
            // Only the regular app shutdown hook releases the editors.
            dialog.check = QuitCheck::Ready;
            cx.quit();
        }
        cx.notify();
    }

    pub(super) fn quit_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.quit.as_ref()?;
        if dialog.check == QuitCheck::Ready {
            return None;
        }
        let check = self.quit_check();
        let theme = cx.theme().clone();
        let has_rows = matches!(check, QuitCheck::Staged(_));
        let mut panel = popover_panel(&theme)
            .id("quit-dialog")
            .debug_selector(|| "quit-dialog".into())
            .role(gpui::Role::Dialog)
            .aria_label("Quit Relatitor")
            .w(px(500.))
            .p(px(20.))
            .gap(px(14.))
            .child(HEADING.text("Quit Relatitor?"));
        let mut actions = div().flex().items_center().justify_end().gap(px(12.));
        if let QuitCheck::Staged(dirty) = &check {
            let rows = dirty
                .iter()
                .filter_map(|&(id, count)| {
                    let db = self.route.workspace().get(id)?.database();
                    Some((id, count, db))
                })
                .enumerate()
                .map(|(index, (id, count, db))| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .py(px(8.))
                        .border_t_1()
                        .border_color(theme.line)
                        .debug_selector(move || format!("quit-row-{index}-{count}"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(db.name.clone()))
                                .child(
                                    SMALL
                                        .apply(div())
                                        .text_color(theme.muted)
                                        .truncate()
                                        .child(db.path().display().to_string()),
                                ),
                        )
                        .child(format!("{count} staged"))
                        .child(
                            Button::new(("quit-review", index), "Review changes")
                                .when(index == 0, |b| b.track_focus(&dialog.first))
                                .on_click(
                                    cx.listener(move |s, _, w, cx| s.review_before_quit(id, w, cx)),
                                ),
                        )
                });
            panel = panel
                .child("Quitting will discard all staged changes in the databases below.")
                .child(
                    div()
                        .id("quit-databases")
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .px(px(4.))
                        .children(rows),
                );
            actions = actions.child(
                div().debug_selector(|| "quit-discard".into()).child(
                    Button::new("quit-discard", "Discard and quit")
                        .kind(ButtonKind::Danger)
                        .on_click(cx.listener(move |s, _, _, cx| s.discard_and_quit(&check, cx))),
                ),
            );
        } else if check == QuitCheck::Waiting {
            panel = panel.child(
                div()
                    .debug_selector(|| "quit-waiting".into())
                    .child("Waiting for edits to finish before checking for staged changes…"),
            );
        } else {
            panel = panel.child("No staged changes remain.");
        }
        let first = dialog.first.clone();
        let cancel = dialog.cancel.clone();
        let panel = panel.child(
            actions.child(
                Button::new("quit-cancel", "Cancel")
                    .kind(ButtonKind::Primary)
                    .track_focus(&cancel)
                    .on_click(cx.listener(|s, _, w, cx| s.cancel_quit(w, cx))),
            ),
        );
        let layer = div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(with_alpha(theme.deep, 0.65))
            .flex()
            .items_center()
            .justify_center()
            .key_context(ui::FOCUS_SCOPE_CONTEXT)
            .on_action(move |_: &ui::FocusNext, window, cx| {
                if has_rows {
                    if cancel.is_focused(window) {
                        window.focus(&first, cx)
                    } else {
                        window.focus_next(cx)
                    }
                }
            })
            .on_action(cx.listener(move |s, _: &ui::FocusPrevious, w, cx| {
                if let Some(q) = &s.quit
                    && has_rows
                {
                    if q.first.is_focused(w) {
                        w.focus(&q.cancel, cx)
                    } else {
                        w.focus_prev(cx)
                    }
                }
            }))
            .on_key_down(cx.listener(|s, event: &gpui::KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    s.cancel_quit(w, cx);
                    cx.stop_propagation();
                }
            }))
            .child(panel);
        Some(deferred(layer).with_priority(4).into_any_element())
    }
}
