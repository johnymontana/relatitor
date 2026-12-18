//! The most recent ordinary commit for an open database (#713). The
//! original result and the lease may both disappear before verification.
use super::{DatabaseId, Shell, view::row};
use crate::{
    shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, inspector},
    theme::ActiveTheme,
    typography::SMALL,
    ui::{
        button::Button,
        search_field::SearchField,
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{
    Context, Div, Entity, FocusHandle, Focusable, Subscription, Window, actions, div, prelude::*,
    px,
};
use relatitor_core::{
    edit::{CommittedTarget, recovery::RecoveryCopy},
    graph::result_view::truncate_caption,
    inspect::query_to_open,
    session::Namespace,
    shell::{OpenState, Selected},
};
use std::sync::Arc;

actions!(edit, [InspectCommitted, OpenVerification, DismissReceipt]);

pub fn register_actions(registry: &mut ActionRegistry) -> Result<(), RegistryError> {
    registry.register(ActionEntry::new::<InspectCommitted>(
        "edit.inspect_committed",
        "Inspect the first surviving target on the receipt page",
        ActionScope::Database,
        MapsTo::Relate("MATCH … WHERE id(n) = $id · bounded neighbours"),
    ))?;
    registry.register(ActionEntry::new::<OpenVerification>(
        "edit.open_verification",
        "Open verification query for the first surviving receipt target",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    registry.register(ActionEntry::new::<DismissReceipt>(
        "edit.dismiss_receipt",
        "Dismiss the commit receipt",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))
}

pub(in crate::shell) fn on_actions<E: InteractiveElement>(
    this: E,
    shell: &Shell,
    cx: &mut Context<Shell>,
) -> E {
    let Some(id) = shell.workspace().active_id() else {
        return this;
    };
    let Some(receipt) = shell.commit_receipt(id) else {
        return this;
    };
    let this = this.on_action(cx.listener(move |s, _: &DismissReceipt, w, cx| {
        s.receipt_action(id, Op::Dismiss, None, w, cx)
    }));
    // The palette checks for handlers at the current focus. Never offer
    // Inspect or verification for a page of deletions or no matches.
    let Some(first) = receipt
        .page()
        .find(|&i| receipt.targets[i].inspect.is_some())
    else {
        return this;
    };
    this.on_action(cx.listener(move |s, _: &InspectCommitted, w, cx| {
        s.receipt_action(id, Op::Inspect, Some(first), w, cx)
    }))
    .on_action(cx.listener(move |s, _: &OpenVerification, w, cx| {
        s.receipt_action(id, Op::Verify, Some(first), w, cx)
    }))
}

const PAGE: usize = 3;

pub(in crate::shell) struct Receipt {
    summary: String,
    targets: Vec<CommittedTarget>,
    pub(super) backup: Option<Arc<RecoveryCopy>>,
    search: Entity<TextInput>,
    _subscription: Subscription,
    matches: Vec<usize>,
    start: usize,
    confirming: Option<usize>,
    cancel: FocusHandle,
}

#[derive(Clone, Copy)]
enum Op {
    OpenBackup,
    Inspect,
    Verify,
    Replace,
    Cancel,
    Previous,
    Next,
    Dismiss,
}

impl Shell {
    pub(super) fn show_commit_receipt(
        &mut self,
        id: DatabaseId,
        summary: String,
        mut targets: Vec<CommittedTarget>,
        backup: Option<Arc<RecoveryCopy>>,
        cx: &mut Context<Self>,
    ) {
        // Captions help identify targets, but only the transaction ids
        // address them. Never hold on to a graph or projected properties.
        let inspected =
            inspector::selected_vector_node(self, id).map(|node| (node.id.to_string(), node));
        for target in &mut targets {
            if let Some(Selected::Node(key)) = &target.inspect {
                let caption = inspected
                    .as_ref()
                    .filter(|(at, _)| at == key)
                    .map(|(_, node)| inspector::caption(node))
                    .or_else(|| {
                        self.query
                            .get(id)?
                            .views
                            .graph
                            .node_caption(key)
                            .map(str::to_owned)
                    });
                if let Some(caption) = caption {
                    target.description.push_str(" · ");
                    target.description.push_str(&truncate_caption(&caption, 48));
                }
            }
        }
        let search = SearchField::build("Search targets", None, cx);
        let subscription = cx.subscribe(&search, move |s, input, event: &InputEvent, cx| {
            if *event == InputEvent::Changed
                && let Some(receipt) = s.receipts.get_mut(&id)
            {
                let needle = input.read(cx).text().trim().to_lowercase();
                receipt.matches = receipt
                    .targets
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.description.to_lowercase().contains(&needle))
                    .map(|(index, _)| index)
                    .collect();
                receipt.start = 0;
                receipt.confirming = None;
                cx.notify();
            }
        });
        self.receipts.insert(
            id,
            Receipt {
                summary,
                matches: (0..targets.len()).collect(),
                targets,
                backup,
                search,
                _subscription: subscription,
                start: 0,
                confirming: None,
                cancel: cx.focus_handle(),
            },
        );
    }

    pub(super) fn commit_receipt(&self, id: DatabaseId) -> Option<&Receipt> {
        if self.workspace().get(id)?.state() != &OpenState::Open
            || self
                .edits
                .0
                .get(&id)
                .is_some_and(|l| l.review.open || !l.stage.is_empty() || l.stage.can_redo())
        {
            return None;
        }
        self.receipts.get(&id)
    }

    pub(super) fn open_backup(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if self.workspace().active_id() != Some(id) {
            return;
        }
        let Some(copy) = self.commit_receipt(id).and_then(|r| r.backup.clone()) else {
            return;
        };
        if let Err(reason) = copy.check_backup() {
            self.receipts.get_mut(&id).unwrap().backup = None;
            self.edit_warning(id, reason, cx);
            return;
        }
        if self
            .workspace()
            .find(copy.path())
            .and_then(|at| self.workspace().get(at))
            .is_some_and(|db| !db.mode().is_read_only() || db.state() != &OpenState::Open)
        {
            self.edit_warning(
                id,
                "Close the active backup before reopening it read-only.",
                cx,
            );
            return;
        }
        self.open_recent(copy.path(), cx);
    }

    fn receipt_action(
        &mut self,
        id: DatabaseId,
        op: Op,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace().active_id() != Some(id) || self.commit_receipt(id).is_none() {
            return;
        }
        let receipt = self.receipts.get_mut(&id).unwrap();
        let confirming = receipt.confirming.take();
        cx.notify();
        match op {
            Op::OpenBackup => self.open_backup(id, cx),
            Op::Dismiss => {
                self.receipts.remove(&id);
                window.focus(&self.focus_handle, cx);
            }
            Op::Cancel => window.focus(&self.focus_handle, cx),
            Op::Previous => receipt.start = receipt.start.saturating_sub(PAGE),
            Op::Next if receipt.start + PAGE < receipt.matches.len() => receipt.start += PAGE,
            Op::Inspect | Op::Verify | Op::Replace => {
                let Some(index) = index else { return };
                let Some(selected) = receipt.targets.get(index).and_then(|t| t.inspect.clone())
                else {
                    return;
                };
                if matches!(op, Op::Inspect) {
                    self.inspect_committed(id, selected, cx);
                    return;
                }
                if let Some(tab) = self.query.get(id) {
                    if tab.is_busy(cx) {
                        self.edit_warning(
                            id,
                            "Wait for Query to finish before opening verification.",
                            cx,
                        );
                        return;
                    }
                    if !(matches!(op, Op::Replace) && confirming == Some(index))
                        && (!tab.editor.read(cx).text().is_empty() || !tab.params.rows().is_empty())
                    {
                        receipt.confirming = Some(index);
                        window.focus(&receipt.cancel, cx);
                        return;
                    }
                }
                if let Some((statement, params)) = query_to_open(&selected) {
                    self.open_in_query(id, statement.to_owned(), params, cx);
                    self.set_query_namespace(id, Namespace::Data, cx);
                    if let Some(tab) = self.query.get(id) {
                        window.focus(&tab.editor.focus_handle(cx), cx);
                    }
                }
            }
            _ => {}
        }
    }
}

impl Receipt {
    fn page(&self) -> impl Iterator<Item = usize> + '_ {
        self.matches.iter().copied().skip(self.start).take(PAGE)
    }

    pub(super) fn render(&self, id: DatabaseId, shell: &Shell, cx: &mut Context<Shell>) -> Div {
        let total = self.matches.len();
        let button = |op: Op, index: Option<usize>| {
            let (name, label, disabled) = match op {
                Op::OpenBackup => ("receipt-backup", "Open backup", false),
                Op::Inspect => ("receipt-inspect", "Inspect", false),
                Op::Verify => ("receipt-verify", "Open verification query", false),
                Op::Cancel => ("receipt-cancel", "Cancel", false),
                Op::Replace => ("receipt-replace", "Replace query", false),
                Op::Dismiss => ("receipt-dismiss", "Dismiss", false),
                Op::Previous => ("receipt-prev", "Previous", self.start == 0),
                Op::Next => ("receipt-next", "Next", self.start + PAGE >= total),
            };
            let mut button =
                Button::new((name, index.unwrap_or_default()), label).disabled(disabled);
            if matches!(op, Op::Cancel) {
                button = button.track_focus(&self.cancel);
            }
            if let Some(i) = index {
                button = button.aria_label(format!("{label} · {}", self.targets[i].description));
            }
            div()
                .debug_selector(move || match index {
                    Some(i) => format!("{name}-{i}"),
                    None => name.to_owned(),
                })
                .child(button.on_click(cx.listener(move |s: &mut Shell, _, w, cx| {
                    s.receipt_action(id, op, index, w, cx);
                })))
        };
        let db = shell.workspace().get(id).unwrap();
        let mut head = row()
            .child(format!(
                "{} · {}",
                self.summary,
                truncate_caption(&db.database().name, 32)
            ))
            .child(button(Op::Dismiss, None));
        if self.targets.len() > PAGE {
            head = head
                .child(
                    div()
                        .debug_selector(|| "receipt-search".into())
                        .w(px(160.))
                        .child(self.search.clone()),
                )
                .child(if total == 0 {
                    "No matches".into()
                } else {
                    format!(
                        "{}–{} of {total}",
                        self.start + 1,
                        (self.start + PAGE).min(total)
                    )
                })
                .child(button(Op::Previous, None))
                .child(button(Op::Next, None));
        }
        let theme = cx.theme();
        let mut body = SMALL
            .apply(div())
            .debug_selector(|| "commit-receipt".into())
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .px_3()
            .py_1()
            .bg(theme.ground)
            .border_b_1()
            .border_color(theme.line)
            .child(head);
        if let Some(copy) = &self.backup {
            body = body.child(row().child(button(Op::OpenBackup, None)).child(
                div().flex_1().min_w_0().whitespace_normal().child(format!(
                    "Before commit · {} · {}",
                    copy.counts(),
                    copy.path().display()
                )),
            ));
        }
        for i in self.page() {
            let target = &self.targets[i];
            let mut line = row()
                .debug_selector(move || format!("receipt-row-{i}"))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(140.))
                        .truncate()
                        .child(target.description.clone()),
                );
            if self.confirming == Some(i) {
                line = line
                    .child("Replace Query text and parameters?")
                    .child(button(Op::Cancel, Some(i)))
                    .child(button(Op::Replace, Some(i)));
            } else if target.inspect.is_some() {
                line = line
                    .child(button(Op::Inspect, Some(i)))
                    .child(button(Op::Verify, Some(i)));
            }
            body = body.child(line);
        }
        body
    }
}
