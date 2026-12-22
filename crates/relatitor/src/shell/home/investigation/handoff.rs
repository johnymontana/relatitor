//! A cited draft belongs to one search. Copy is explicit, all-or-nothing,
//! and valid only while this review and its source selection are still open.
use super::view::{button, control};
use super::*;
use crate::ui::{FocusNext, FocusPrevious, text_clipboard};
use gpui::{FocusHandle, ScrollHandle, Window};
use relatitor_core::fleet::handoff::{Draft, Field};
use std::cell::OnceCell;

// Focus follows a record when the user moves it, even if another occurrence
// has the same citation. The card itself isn't a tab stop.
pub(super) struct Source {
    pub(super) input: Entity<TextInput>,
    card: FocusHandle,
    up: FocusHandle,
    down: FocusHandle,
    remove: FocusHandle,
}

#[derive(Default)]
pub(super) struct Handoff {
    pub(super) draft: Draft,
    pub(super) sources: Vec<Source>,
    pub(super) pending: Option<Arc<CancelToken>>,
    scroll: ScrollHandle,
    cancel: OnceCell<FocusHandle>,
    from_results: bool,
}

impl Drop for Handoff {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Handoff {
    pub(super) fn stop(&mut self) {
        if let Some(token) = self.pending.take() {
            token.cancel();
        }
    }

    pub(super) fn review_button(&self, shell: &Entity<Shell>) -> Div {
        let count = self.draft.items().len();
        control(
            shell,
            "fleet-handoff-review",
            format!("Review handoff · {count}"),
            count == 0,
            Shell::review_handoff,
        )
    }

    fn edit(
        &mut self,
        index: usize,
        change: Change,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        if index >= self.sources.len() || self.pending.is_some() {
            return Ok(());
        }
        match change {
            Change::Move(to) => {
                if self.draft.move_to(index, to) {
                    let source = self.sources.remove(index);
                    // At either end only the reverse direction stays enabled.
                    let down = to == 0 || (to > index && to < self.sources.len());
                    window.focus(if down { &source.down } else { &source.up }, cx);
                    self.sources.insert(to, source);
                    self.scroll.scroll_to_item(to);
                }
            }
            Change::Remove => {
                self.draft.remove(index);
                self.sources.remove(index);
                let next = index.min(self.sources.len().saturating_sub(1));
                if let Some(source) = self.sources.get(next) {
                    window.focus(&source.remove, cx);
                    self.scroll.scroll_to_item(next);
                } else if let Some(cancel) = self.cancel.get() {
                    window.focus(cancel, cx);
                }
            }
            Change::Toggle(field) => {
                self.draft.toggle(index, field);
            }
            Change::Clear => self.draft.set_excerpt(index, "")?,
            Change::Quote => {
                let input = self.sources[index].input.read(cx);
                let text = input
                    .text()
                    .get(input.selection())
                    .filter(|s| !s.is_empty())
                    .ok_or("Select a passage in the source text first.")?;
                self.draft.set_excerpt(index, text)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Change {
    Move(usize),
    Remove,
    Toggle(Field),
    Clear,
    Quote,
}

impl Shell {
    pub(super) fn add_to_handoff(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if !matches!(tab.page, Page::Compare)
            || tab.busy()
            || tab.stale
            || !tab.selected.contains(&pick)
        {
            return;
        }
        let Some(db) = tab
            .run
            .as_ref()
            .and_then(|run| run.databases().get(pick.db))
        else {
            return;
        };
        let Ok(reference) = pick.reference(tab) else {
            tab.notice = Some("Choose a record with a stored ID.".into());
            return;
        };
        if tab.unavailable.contains_key(&pick.db) {
            tab.notice = Some("This source is unavailable. Search again.".into());
            return;
        }
        let wording = pick.record(tab).wording_property(&[]).map(str::to_owned);
        match tab
            .handoff
            .draft
            .add(&db.row, reference, wording.as_deref())
        {
            Err(message) => tab.notice = Some(message.into()),
            Ok(index) => {
                let text = tab.handoff.draft.items()[index]
                    .original()
                    .unwrap_or_default();
                let source = cx.new(|cx| {
                    TextInput::new(cx)
                        .multiline()
                        .read_only()
                        .placeholder("Source text")
                });
                source.update(cx, |input, cx| input.set_verbatim(text, 0..0, cx));
                tab.handoff.sources.push(Source {
                    input: source,
                    card: cx.focus_handle(),
                    up: cx.focus_handle(),
                    down: cx.focus_handle(),
                    remove: cx.focus_handle(),
                });
                tab.notice = None;
            }
        }
        cx.notify();
    }

    pub(super) fn review_handoff(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if tab.busy()
            || tab.handoff.draft.items().is_empty()
            || !matches!(tab.page, Page::Compare | Page::Results)
        {
            return;
        }
        tab.handoff.from_results = matches!(tab.page, Page::Results);
        tab.page = Page::Handoff;
        tab.notice = None;
        cx.notify();
    }

    pub(super) fn close_handoff(&mut self, discard: bool) {
        if let Some(tab) = self.fleet.investigation_mut()
            && matches!(tab.page, Page::Handoff)
        {
            tab.handoff.stop();
            tab.page = if tab.handoff.from_results {
                Page::Results
            } else {
                Page::Compare
            };
            if discard {
                tab.handoff = Handoff::default();
            }
            tab.notice = None;
        }
    }

    pub(super) fn copy_handoff(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if !matches!(tab.page, Page::Handoff)
            || tab.handoff.pending.is_some()
            || tab.handoff.draft.items().is_empty()
        {
            return;
        }
        let token = Arc::new(CancelToken::new());
        tab.handoff.pending = Some(token.clone());
        tab.notice = None;
        let draft = tab.handoff.draft.clone();
        let path = self.persist.store.as_ref().map(|s| s.store_path());
        let cancel = token.clone();
        let verified =
            cx.background_spawn(async move { draft.verified_text(path.as_deref(), &cancel) });
        cx.spawn(async move |this, cx| {
            let result = verified.await;
            this.update(cx, |s, cx| {
                if !showing(&s.route) || token.is_cancelled() {
                    return;
                }
                let selected = s.fleet.table.targets();
                let Some(tab) = s.fleet.investigation_mut() else {
                    return;
                };
                if !matches!(tab.page, Page::Handoff)
                    || !tab
                        .handoff
                        .pending
                        .as_ref()
                        .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return;
                }
                tab.handoff.pending = None;
                let available = !tab.stale
                    && tab.handoff.draft.items().iter().all(|item| {
                        selected.iter().any(|row| item.same_source(row))
                            && tab.rows.iter().enumerate().any(|(i, row)| {
                                row.path == item.source_path() && !tab.unavailable.contains_key(&i)
                            })
                    });
                tab.notice = Some(match result {
                    Ok(text) if available && text == tab.handoff.draft.preview() => {
                        text_clipboard::write(text, cx);
                        "Handoff copied.".into()
                    }
                    Ok(_) => "The source or selection changed. Search again and review the record."
                        .into(),
                    Err(message) => message,
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl Handoff {
    pub(super) fn render(&self, shell: &Entity<Shell>, cx: &App) -> Div {
        let pending = self.pending.is_some();
        let items = self.draft.items();
        let bar = row()
            .flex_none()
            .child(control(
                shell,
                "fleet-handoff-back",
                if self.from_results {
                    "Back to results"
                } else {
                    "Back to comparison"
                },
                false,
                |s, _| s.close_handoff(false),
            ))
            .child(HEADING.text("Cited handoff"))
            .child(div().flex_1())
            .child(button(
                shell,
                "fleet-handoff-cancel",
                |id| {
                    Button::new(id, "Cancel handoff")
                        .track_focus(self.cancel.get_or_init(|| cx.focus_handle()))
                },
                |s, _, _| s.close_handoff(true),
            ))
            .child(button(
                shell,
                "fleet-handoff-copy",
                |id| {
                    Button::new(
                        id,
                        if pending {
                            "Checking sources…"
                        } else {
                            "Copy handoff"
                        },
                    )
                    .kind(ButtonKind::Primary)
                    .disabled(pending || items.is_empty())
                },
                |s, _, cx| s.copy_handoff(cx),
            ));
        let mut editor = column()
            .id("handoff-evidence")
            .debug_selector(|| "fleet-handoff-editor".into())
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0();
        for (i, item) in items.iter().enumerate() {
            let source = &self.sources[i];
            let action = |name: &'static str, label: String, change: Change, disabled: bool| {
                button(
                    shell,
                    format!("fleet-handoff-{name}-{i}"),
                    |_| {
                        let button = Button::new((name, source.input.entity_id()), label.clone())
                            .aria_label(format!("{label} · {}", item.heading()))
                            .disabled(disabled || pending);
                        match change {
                            _ if disabled || pending => button,
                            Change::Move(to) if to > i => button.track_focus(&source.down),
                            Change::Move(_) => button.track_focus(&source.up),
                            Change::Remove => button.track_focus(&source.remove),
                            _ => button,
                        }
                    },
                    move |s, window, cx| {
                        if let Some(tab) = s.fleet.investigation_mut()
                            && matches!(tab.page, Page::Handoff)
                        {
                            tab.notice = tab
                                .handoff
                                .edit(i, change, window, cx)
                                .err()
                                .map(String::from);
                        }
                    },
                )
            };
            let mut card = column()
                .id(("handoff-card", source.input.entity_id()))
                .track_focus(&source.card)
                .flex_none()
                .p_2()
                .border_1()
                .border_color(cx.theme().line)
                .child(
                    HEADING
                        .apply(div())
                        .truncate()
                        .child(item.heading().to_owned()),
                )
                .child(
                    row()
                        .child(action(
                            "up",
                            "Move up".into(),
                            Change::Move(i.saturating_sub(1)),
                            i == 0,
                        ))
                        .child(action(
                            "down",
                            "Move down".into(),
                            Change::Move(i + 1),
                            i + 1 == items.len(),
                        ))
                        .child(action("remove", "Remove".into(), Change::Remove, false)),
                );
            if item.original().is_some() {
                card = card
                    .child(
                        div()
                            .debug_selector(move || format!("fleet-handoff-source-{i}"))
                            .h(px(88.))
                            .child(source.input.clone()),
                    )
                    .child(
                        row()
                            .child(action(
                                "excerpt",
                                "Use selection".into(),
                                Change::Quote,
                                false,
                            ))
                            .child(action(
                                "clear",
                                "Clear passage".into(),
                                Change::Clear,
                                item.excerpt().is_none(),
                            )),
                    );
            }
            for field in Field::ALL {
                if let Some(value) = item.value(field) {
                    let verb = if item.includes(field) {
                        "Omit"
                    } else {
                        "Include"
                    };
                    card = card.child(
                        row()
                            .child(action(
                                field.label(),
                                format!("{verb} {}", field.label()),
                                Change::Toggle(field),
                                false,
                            ))
                            // Keep all controls on a card reachable by keyboard.
                            // The adjacent clipboard preview keeps the full field.
                            .child(div().min_w_0().flex_1().truncate().child(value.to_owned())),
                    );
                }
            }
            editor = editor.child(card);
        }
        let text = self.draft.preview();
        let preview = column()
            .id("handoff-preview")
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .child(HEADING.text("Clipboard preview"))
            .child(
                div()
                    .id("handoff-plain-text")
                    .role(gpui::Role::Status)
                    .debug_selector(|| "fleet-handoff-preview".into())
                    .aria_label(text.clone())
                    .child(text),
            );
        // GPUI Tab traversal changes focus but doesn't scroll an ordinary div.
        let scroll = self.scroll.clone();
        let cards = self
            .sources
            .iter()
            .map(|s| s.card.clone())
            .collect::<Vec<_>>();
        let reveal = move |window: &Window, cx: &App| {
            if let Some(i) = cards
                .iter()
                .position(|card| card.contains_focused(window, cx))
            {
                scroll.scroll_to_item(i);
            }
        };
        let previous = reveal.clone();
        column()
            .on_action(move |_: &FocusNext, window, cx| {
                window.focus_next(cx);
                reveal(window, cx);
            })
            .on_action(move |_: &FocusPrevious, window, cx| {
                window.focus_prev(cx);
                previous(window, cx);
            })
            .flex_1()
            .min_h_0()
            .child(bar)
            .child(SMALL.text(
                "Only the preview will be copied. Select a passage or include individual fields.",
            ))
            .child(
                div()
                    .flex()
                    .gap_3()
                    .min_h_0()
                    .flex_1()
                    .child(editor)
                    .child(preview),
            )
    }
}
