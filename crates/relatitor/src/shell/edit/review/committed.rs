//! The most recent ordinary commit for an open database (#713). The
//! original result and the lease may both disappear before verification.
use super::{DatabaseId, Impact, Lease, OpenDatabase, Origin, Shell, receipt, view::row};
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
    edit::{ChangeResult, CommittedTarget, recovery::RecoveryCopy},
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
    let this =
        this.on_action(cx.listener(move |s, _: &DismissReceipt, w, cx| {
            s.receipt_action(id, Op::Dismiss, w, cx)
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
        s.receipt_action(id, Op::Inspect(first), w, cx)
    }))
    .on_action(cx.listener(move |s, _: &OpenVerification, w, cx| {
        s.receipt_action(id, Op::Verify(first), w, cx)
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
    Inspect(usize),
    Verify(usize),
    Replace(usize),
    Cancel(usize),
    Previous,
    Next,
    Dismiss,
}

enum Verification {
    AskBeforeReplacing,
    ReplaceConfirmed,
}

pub(super) enum Prepared {
    Clarification(Box<receipt::Receipt>),
    Ordinary(Vec<CommittedTarget>),
}

impl Lease {
    pub(super) fn prepare_receipt(&mut self, changes: &[ChangeResult]) -> Prepared {
        if let Some(Origin::Clarification(group, evidence)) = self.review.origin.take()
            && self.stage.group(0) == Some(group)
            && let Some(receipt) = evidence.committed(changes)
        {
            return Prepared::Clarification(receipt);
        }
        let impact = self
            .review
            .summary
            .as_ref()
            .and_then(|summary| summary.impact.as_ref())
            .and_then(Impact::known);
        Prepared::Ordinary(self.stage.committed_targets(changes, impact))
    }
}

impl Shell {
    pub(super) fn show_receipt(
        &mut self,
        id: DatabaseId,
        prepared: Prepared,
        count: usize,
        backup: Option<Arc<RecoveryCopy>>,
        cx: &mut Context<Self>,
    ) -> String {
        let noun = if count == 1 { "change" } else { "changes" };
        let summary = format!("Committed {count} {noun}");
        match prepared {
            Prepared::Clarification(receipt) => {
                self.receipts.remove(&id);
                if let Some(lease) = self.edits.0.get_mut(&id) {
                    lease.review.receipt = Some(receipt);
                }
            }
            Prepared::Ordinary(targets) => {
                self.show_commit_receipt(id, summary.clone(), targets, backup, cx)
            }
        }
        summary
    }

    fn show_commit_receipt(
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
                    .filter(|(at, _)| at.as_str() == &**key)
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
            if let Some(receipt) = self.receipts.get_mut(&id) {
                receipt.backup = None;
            }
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.workspace().active_id() != Some(id) || self.commit_receipt(id).is_none() {
            return;
        }
        let Some(receipt) = self.receipts.get_mut(&id) else {
            return;
        };
        let confirming = receipt.confirming.take();
        cx.notify();
        match op {
            Op::OpenBackup => self.open_backup(id, cx),
            Op::Dismiss => {
                self.receipts.remove(&id);
                window.focus(&self.focus_handle, cx);
            }
            Op::Cancel(_) => window.focus(&self.focus_handle, cx),
            Op::Previous => receipt.start = receipt.start.saturating_sub(PAGE),
            Op::Next if receipt.start + PAGE < receipt.matches.len() => receipt.start += PAGE,
            Op::Inspect(index) => {
                if let Some(selected) = receipt.selection(index) {
                    self.inspect_committed(id, selected, cx);
                }
            }
            Op::Verify(index) => {
                self.verify_target(id, index, Verification::AskBeforeReplacing, window, cx)
            }
            Op::Replace(index) if confirming == Some(index) => {
                self.verify_target(id, index, Verification::ReplaceConfirmed, window, cx);
            }
            _ => {}
        }
    }

    fn verify_target(
        &mut self,
        id: DatabaseId,
        index: usize,
        verification: Verification,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(receipt) = self.receipts.get_mut(&id) else {
            return;
        };
        let Some(selected) = receipt.selection(index) else {
            return;
        };
        if let Some(tab) = self.query.get(id) {
            if tab.is_busy(cx) {
                self.edit_warning(
                    id,
                    "Wait for Query to finish before opening verification.",
                    cx,
                );
                return;
            }
            if matches!(verification, Verification::AskBeforeReplacing)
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
}

impl Receipt {
    fn selection(&self, index: usize) -> Option<Selected> {
        let target = self.page().find(|&i| i == index)?;
        self.targets[target].inspect.clone()
    }

    fn page(&self) -> impl Iterator<Item = usize> + '_ {
        self.matches.iter().copied().skip(self.start).take(PAGE)
    }

    pub(super) fn render(&self, db: &OpenDatabase, cx: &mut Context<Shell>) -> Div {
        let id = db.id();
        let total = self.matches.len();
        let button = |op: Op| {
            let (name, label, index, disabled) = match op {
                Op::OpenBackup => ("receipt-backup", "Open backup", None, false),
                Op::Inspect(i) => ("receipt-inspect", "Inspect", Some(i), false),
                Op::Verify(i) => ("receipt-verify", "Open verification query", Some(i), false),
                Op::Cancel(i) => ("receipt-cancel", "Cancel", Some(i), false),
                Op::Replace(i) => ("receipt-replace", "Replace query", Some(i), false),
                Op::Dismiss => ("receipt-dismiss", "Dismiss", None, false),
                Op::Previous => ("receipt-prev", "Previous", None, self.start == 0),
                Op::Next => ("receipt-next", "Next", None, self.start + PAGE >= total),
            };
            let mut button =
                Button::new((name, index.unwrap_or_default()), label).disabled(disabled);
            if matches!(op, Op::Cancel(_)) {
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
                    s.receipt_action(id, op, w, cx);
                })))
        };
        let mut head = row()
            .child(format!(
                "{} · {}",
                self.summary,
                truncate_caption(&db.database().name, 32)
            ))
            .child(button(Op::Dismiss));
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
                .child(button(Op::Previous))
                .child(button(Op::Next));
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
            body = body.child(row().child(button(Op::OpenBackup)).child(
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
                    .child(button(Op::Cancel(i)))
                    .child(button(Op::Replace(i)));
            } else if target.inspect.is_some() {
                line = line
                    .child(button(Op::Inspect(i)))
                    .child(button(Op::Verify(i)));
            }
            body = body.child(line);
        }
        body
    }
}
