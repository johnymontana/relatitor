//! A local draft in Compare. The only values sent to the destination are
//! the reviewed wording, reference and exact excerpt, via the core's stage.
#[cfg(test)]
mod fleet_clarification_review;
mod view;

use super::*;
use crate::shell::{edit::review::Proposal, tabs::ontology::TypeReview};
use relatitor_core::{
    explore::lines::{CandidatePath, PathStep},
    fleet::{
        clarification::{Draft, Mapping as NoteMapping, Preview, Vocabulary},
        references::MAX_EXCERPT,
    },
    result::{Value, table::cell_text},
    session::Pending,
    shell::Mode,
};

pub(in crate::shell) fn problem(issue: Issue) -> &'static str {
    match issue {
        Issue::Missing => "The destination or task is missing. Search again.",
        Issue::Changed => {
            "The task, linked notes or destination vocabulary changed. Search again before editing."
        }
        Issue::Ambiguous => {
            "Several destination tasks share this key. Resolve the ambiguity before editing."
        }
        Issue::Unverifiable => {
            "Cannot verify the destination file and task key. Search again before editing."
        }
    }
}

pub(super) struct Form {
    id: DatabaseId,
    source: RecordRef,
    task: RecordRef,
    field: String,
    reference: Entity<TextInput>,
    excerpt: Entity<TextInput>,
    wording: Entity<TextInput>,
    vocabulary: Option<Vocabulary>,
    link: Option<PathStep>,
    label: Entity<TextInput>,
    kind: Entity<TextInput>,
    forward: bool,
    properties: [Entity<TextInput>; 3],
    preview: Option<Box<Preview>>,
    acknowledged: bool,
    waiting: bool,
    needs_destination: bool,
}

fn first_excerpt(text: &str) -> String {
    text.chars()
        .skip_while(|c| c.is_whitespace())
        .take(MAX_EXCERPT)
        .collect()
}

impl Investigation {
    pub(super) fn compose(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let (Some((source, record)), Some(task)) = (self.citation_record(), self.task_record())
        else {
            return;
        };
        let field = results::wording_property(record).or_else(|| {
            record
                .node
                .properties
                .keys()
                .map(String::as_str)
                .find(|key| record.text(key).is_some())
        });
        let Some(field) = field else {
            self.notice = Some("Choose evidence with a text property to quote.".into());
            return;
        };
        let context = self
            .rows
            .iter()
            .find(|row| row.path == source.origin().path())
            .map(|row| row.context_name())
            .unwrap_or_default();
        let reference = record
            .reference
            .as_deref()
            .map(|key| format!("{context} · {} {key}", source.owner().name()))
            .unwrap_or_default();
        let mut input = |text: &str| cx.new(|cx| TextInput::new(cx).text_value(text));
        self.page = Page::Clarification(Box::new(Form {
            id,
            source,
            task,
            field: field.into(),
            reference: input(&reference),
            excerpt: input(&first_excerpt(record.text(field).unwrap())),
            wording: input(""),
            vocabulary: None,
            link: None,
            label: input("Clarification"),
            kind: input("CLARIFIES"),
            forward: false,
            properties: ["text", "citation", "excerpt"].map(input),
            preview: None,
            acknowledged: false,
            waiting: false,
            needs_destination: false,
        }));
    }
}

impl Form {
    fn clear_destination(&mut self) {
        self.needs_destination = true;
        self.preview = None;
        self.vocabulary = None;
        self.link = None;
        self.acknowledged = false;
    }

    pub(super) fn reselect(&mut self, id: DatabaseId, task: RecordRef) {
        self.id = id;
        self.task = task;
        self.needs_destination = false;
    }

    pub(super) fn destination_pending(&self) -> Option<gpui::EntityId> {
        self.needs_destination.then(|| self.wording.entity_id())
    }

    fn original(&self) -> &str {
        let Value::Node(node) = self.source.value() else {
            unreachable!()
        };
        let Value::String(value) = &node.properties[&self.field] else {
            unreachable!()
        };
        value
    }

    fn draft(&self, cx: &App) -> Result<Draft, String> {
        let wording = self.wording.read(cx).text();
        let reference = self.reference.read(cx).text();
        let quote = self.excerpt.read(cx).text();
        if wording.trim().is_empty() || reference.trim().is_empty() {
            return Err("Enter both a clarification and a source reference.".into());
        }
        let citation = self
            .original()
            .find(quote)
            .and_then(|start| {
                self.source
                    .citation(reference, &self.field, start..start + quote.len())
            })
            .ok_or_else(|| {
                format!(
                    "Keep one exact excerpt of 1–{MAX_EXCERPT} characters from the source field."
                )
            })?;
        Ok(Draft {
            task: self.task.clone(),
            wording: wording.into(),
            citation,
        })
    }

    fn mapping(&self, cx: &App) -> NoteMapping {
        let [text, citation, excerpt] = self
            .properties
            .each_ref()
            .map(|input| input.read(cx).text().to_owned());
        NoteMapping {
            link: self.link.clone().unwrap_or_else(|| PathStep {
                to: self.label.read(cx).text().into(),
                rel_type: self.kind.read(cx).text().into(),
                forward: self.forward,
            }),
            text,
            citation,
            excerpt,
        }
    }

    fn show_preview(&mut self, preview: Box<Preview>) {
        self.task = preview.draft().task.clone();
        self.preview = Some(preview);
        self.acknowledged = false;
    }
}

impl Shell {
    pub(super) fn start_clarification(&mut self, cx: &mut Context<Self>) {
        if !showing(&self.route) {
            return;
        }
        let Some(tab) = self.fleet.investigation() else {
            return;
        };
        if matches!(tab.page, Page::Compare)
            && tab.citation.is_some()
            && let Some(task) = tab.task
        {
            self.open_record(task, true, cx);
            cx.notify();
        }
    }

    // The review now owns both changes. Discard or Commit must not leave
    // the old proposal ready to submit from Fleet.
    pub(in crate::shell) fn clarification_staged(&mut self, owner: gpui::EntityId) {
        if let Some(tab) = self.fleet.investigation_mut()
            && let Page::Clarification(form) = &tab.page
            && form.wording.entity_id() == owner
        {
            tab.page = Page::Compare;
            tab.notice = None;
        }
    }

    fn form(&mut self) -> Option<&mut Form> {
        let Page::Clarification(form) = &mut self.fleet.investigation_mut()?.page else {
            return None;
        };
        Some(form)
    }

    // Only the initiating form can consume this read. A cancelled search
    // or a new draft for the same database cannot inherit it.
    fn read_clarification<T: Send + 'static>(
        &mut self,
        pending: Pending<Result<T, Issue>>,
        apply: impl FnOnce(&mut Form, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.form() else { return };
        form.waiting = true;
        let owner = form.wording.clone();
        let read = cx.background_spawn(async move {
            pending
                .wait()
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|issue| problem(issue).to_owned()))
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            this.update(cx, |s, cx| {
                if let Some(form) = s.form()
                    && form.wording == owner
                {
                    form.waiting = false;
                    match result {
                        Ok(value) => apply(form, value),
                        Err(e) => s.fleet.investigation_mut().unwrap().notice = Some(e),
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn advance_clarification(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        let Page::Clarification(form) = &mut tab.page else {
            return;
        };
        if form.waiting {
            return;
        }
        if form.needs_destination {
            if let Some(task) = tab.task {
                self.open_record(task, true, cx);
            }
            return;
        }
        tab.notice = None;
        let id = form.id;
        let Some(session) = self
            .route
            .workspace()
            .get(id)
            .filter(|db| db.mode() == Mode::ReadOnlySnapshot)
            .and_then(|db| db.session())
        else {
            tab.notice = Some(
                "Finish any edits and open a read-only snapshot of the destination first.".into(),
            );
            return;
        };
        if let Some(preview) = &form.preview {
            if !form.acknowledged && preview.duplicates().next().is_some() {
                return;
            }
            let proposal = Proposal::Clarification {
                preview: preview.clone(),
                source: Box::new(form.source.clone()),
                owner: form.wording.entity_id(),
            };
            self.activate_database(id, cx);
            self.switch_edit(Some(proposal), cx);
            return;
        }
        let draft = match form.draft(cx) {
            Ok(draft) => draft,
            Err(e) => {
                tab.notice = Some(e);
                return;
            }
        };
        if form.vocabulary.is_none() {
            let read = draft.inspect(session);
            self.read_clarification(
                read,
                |f, vocab| {
                    f.link = vocab
                        .links
                        .iter()
                        .find(|(_, properties)| properties.len() >= 3)
                        .map(|(step, _)| step.clone());
                    f.vocabulary = Some(vocab);
                },
                cx,
            );
        } else if form.link.is_some() {
            let read = draft.preview(session, form.mapping(cx));
            self.read_clarification(read, |f, preview| f.show_preview(Box::new(preview)), cx);
        } else {
            let mapping = form.mapping(cx);
            form.waiting = true;
            let owner = form.wording.clone();
            self.review_clarification_types(
                id,
                &draft,
                &mapping,
                move |shell, id, result, cx| {
                    let closed = shell
                        .workspace()
                        .get(id)
                        .and_then(|db| db.session())
                        .is_none();
                    let Some(tab) = shell.fleet.investigation_mut() else {
                        return;
                    };
                    let Page::Clarification(f) = &mut tab.page else {
                        return;
                    };
                    if f.id != id || f.wording != owner {
                        return;
                    }
                    f.waiting = false;
                    if closed || matches!(result, TypeReview::DestinationClosed) {
                        f.clear_destination();
                    }
                    tab.notice = Some(match result {
                        TypeReview::DestinationClosed => {
                            "Select the destination task again.".into()
                        }
                        TypeReview::Declined => {
                            "Ontology unchanged. Choose another mapping or revise the proposal."
                                .into()
                        }
                        TypeReview::Conflict(e) | TypeReview::Saved(Err(e)) => e,
                        TypeReview::Saved(Ok(preview)) => {
                            f.show_preview(preview);
                            "Ontology saved. Review and commit the clarification separately.".into()
                        }
                    });
                    cx.notify();
                },
                cx,
            );
        }
    }
}
