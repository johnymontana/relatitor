//! Inspection ids are local to this writer. Never turn retained citation
//! text into an address or follow a path without checking the original.
use super::{DatabaseId, Preview, RecordRef, Shell};
use crate::{theme::ActiveTheme, typography::SMALL, ui::button::Button};
use gpui::{AppContext as _, Context, Div, div, prelude::*, px};
use relatitor_core::{
    edit::ChangeResult,
    fleet::references::Citation,
    graph::result_view::truncate_caption,
    result::{Value, table::cell_text},
    shell::{DatabaseRef, Selected},
};

pub(super) struct Evidence {
    citation: Citation,
    source: RecordRef,
    task: i64,
    pub(super) heading: String,
}

impl Evidence {
    pub(super) fn new(preview: &Preview, source: RecordRef) -> Option<Box<Self>> {
        let draft = preview.draft();
        let Value::Node(task) = draft.task.value() else {
            return None;
        };
        let key = draft
            .task
            .key()
            .get("id")
            .map(cell_text)
            .filter(|key| !key.trim().is_empty())
            .map(|key| format!(" {}", truncate_caption(&key, 32)))
            .unwrap_or_default();
        let heading = format!(
            "Fleet clarification · {} citing {} · {}{key} #{}",
            truncate_caption(&preview.mapping().link.to, 32),
            truncate_caption(draft.citation.reference(), 64),
            truncate_caption(draft.task.owner().name(), 32),
            task.id
        )
        .replace(['\n', '\r'], " ");
        Some(Box::new(Self {
            heading,
            citation: draft.citation.clone(),
            source,
            task: task.id,
        }))
    }

    pub(super) fn committed(self: Box<Self>, changes: &[ChangeResult]) -> Option<Box<Receipt>> {
        let [note, link] = changes else { return None };
        Some(Box::new(Receipt {
            evidence: *self,
            note: note.id,
            link: link.id,
            matched: None,
        }))
    }
}

pub(super) struct Receipt {
    evidence: Evidence,
    note: i64,
    link: i64,
    matched: Option<bool>,
}

impl Shell {
    pub(super) fn inspect_committed(
        &mut self,
        id: DatabaseId,
        selected: Selected,
        cx: &mut Context<Self>,
    ) {
        if self.workspace().active_id() != Some(id) {
            return;
        }
        if self.route.ask_open() {
            self.route.toggle_ask();
        }
        // Ontology and some Explore lenses own their own
        // inspectors. Overview always shows the data inspector.
        self.select_tab(super::DatabaseTab::Overview, cx);
        self.layout.inspector.collapsed = false;
        self.route.select(Some(selected));
        cx.notify();
    }

    pub(super) fn check_receipt_source(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(receipt) = self
            .edits
            .0
            .get_mut(&id)
            .and_then(|l| l.review.receipt.as_mut())
        else {
            return;
        };
        receipt.matched = None;
        let source = receipt.evidence.source.clone();
        let settings = self.persist.store.clone();
        let note = receipt.note;
        let read = cx.background_spawn(async move {
            if source.origin().check_path().is_err() {
                return false;
            }
            let db = DatabaseRef::from_path(source.origin().path());
            let (snapshot, _) = Self::read_snapshot(&db, settings.as_ref());
            snapshot.is_ok_and(|s| matches!(source.resolve(&s).wait(), Ok(Ok(()))))
        });
        cx.spawn(async move |this, cx| {
            let matched = read.await;
            this.update(cx, |s, cx| {
                if let Some(receipt) = s
                    .edits
                    .0
                    .get_mut(&id)
                    .and_then(|l| l.review.receipt.as_mut())
                    && receipt.note == note
                {
                    receipt.matched = Some(matched);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Receipt {
    pub(super) fn render(&self, id: DatabaseId, cx: &mut Context<Shell>) -> Div {
        let mut actions = super::view::row().child("Clarification committed · Inspect");
        for (selector, label, selected) in [
            (
                "clarification-inspect-note",
                "Note",
                Selected::Node(self.note.to_string().into()),
            ),
            (
                "clarification-inspect-task",
                "Task",
                Selected::Node(self.evidence.task.to_string().into()),
            ),
            (
                "clarification-inspect-link",
                "Link",
                Selected::Relationship(self.link.to_string().into()),
            ),
        ] {
            actions = actions.child(div().debug_selector(move || selector.into()).child(
                Button::new(selector, label).on_click(cx.listener(move |s, _, _, cx| {
                    s.inspect_committed(id, selected.clone(), cx);
                })),
            ));
        }
        let status = match self.matched {
            None => "Checking original source…",
            Some(true) => "Source matched at last check",
            Some(false) => "Original source unavailable or changed",
        };
        actions = actions
            .child(
                div()
                    .debug_selector(|| "clarification-source-status".into())
                    .child(
                        div()
                            .when(self.matched == Some(false), |d| {
                                d.debug_selector(|| "clarification-source-unavailable".into())
                            })
                            .child(status),
                    ),
            )
            .child(
                div()
                    .debug_selector(|| "clarification-check-source".into())
                    .child(
                        Button::new("clarification-check-source", "Check again")
                            .disabled(self.matched.is_none())
                            .on_click(
                                cx.listener(move |s, _, _, cx| s.check_receipt_source(id, cx)),
                            ),
                    ),
            )
            .child(
                Button::new("clarification-dismiss", "Done").on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(lease) = s.edits.0.get_mut(&id) {
                            lease.review.receipt = None;
                            cx.notify();
                        }
                    },
                )),
            );
        let citation = &self.evidence.citation;
        SMALL
            .apply(div())
            .debug_selector(|| "clarification-receipt".into())
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .py_1()
            .bg(cx.theme().ground)
            .child(actions)
            .child(
                div()
                    .id("clarification-retained")
                    .debug_selector(|| "clarification-retained".into())
                    .max_h(px(72.))
                    .overflow_y_scroll()
                    .child(format!(
                        "{} · “{}”",
                        citation.reference(),
                        citation.excerpt()
                    )),
            )
    }
}
