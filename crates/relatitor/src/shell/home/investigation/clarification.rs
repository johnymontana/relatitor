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
        clarification::{Draft, Mapping as NoteMapping, Preview, Role, Vocabulary},
        references::{MAX_EXCERPT, exact_excerpt},
    },
    result::{Value, table::cell_text},
    session::Pending,
    shell::Mode,
};
use std::{ops::Range, rc::Rc};

actions!(fleet, [UseSelection, RestoreSource]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<UseSelection>(
        "fleet.use_selection",
        "Use selection as the clarification excerpt",
        ActionScope::Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<RestoreSource>(
        "fleet.restore_source",
        "Restore the clarification excerpt from the source",
        ActionScope::Fleet,
        MapsTo::AppOnly,
    ))
}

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
    route: String,
    task: RecordRef,
    field: String,
    source_text: Entity<TextInput>,
    chosen: Range<usize>,
    reference: Entity<TextInput>,
    excerpt: Entity<TextInput>,
    wording: Entity<TextInput>,
    step: Step,
    label: Entity<TextInput>,
    kind: Entity<TextInput>,
    forward: bool,
    properties: [Entity<TextInput>; 3],
}

enum Step {
    Destination,
    Draft,
    Mapping {
        vocabulary: Box<Vocabulary>,
        destination: Destination,
    },
    Pending(Rc<Request>),
    Preview(Box<Preview>),
}

enum Destination {
    Unavailable,
    Existing {
        mapping: NoteMapping,
        picker: Option<Picker>,
    },
    Proposal,
}

struct Picker {
    role: Role,
    filter: Entity<TextInput>,
    _input: Subscription,
}

impl Destination {
    fn existing(vocab: &Vocabulary, step: &PathStep) -> Self {
        Self::Existing {
            mapping: vocab.suggested(step),
            picker: None,
        }
    }
}

enum Work {
    Inspect,
    Preview,
    Types,
}

struct Request {
    owner: gpui::EntityId,
    destination: DatabaseId,
    work: Work,
}

enum NextAction<'a> {
    Reselect,
    Inspect,
    Preview(&'a NoteMapping),
    ReviewTypes,
    Stage(&'a Preview),
}

impl Step {
    fn next_action(&self) -> Option<NextAction<'_>> {
        match self {
            Self::Destination => Some(NextAction::Reselect),
            Self::Draft => Some(NextAction::Inspect),
            Self::Pending(_) => None,
            Self::Mapping {
                vocabulary,
                destination,
            } => match destination {
                Destination::Unavailable => None,
                Destination::Existing { mapping, .. } => vocabulary
                    .validate(mapping)
                    .ok()
                    .map(|()| NextAction::Preview(mapping)),
                Destination::Proposal => Some(NextAction::ReviewTypes),
            },
            Self::Preview(preview) => {
                (!preview.needs_duplicate_review()).then_some(NextAction::Stage(preview))
            }
        }
    }
}

impl Investigation {
    pub(super) fn compose(&mut self, id: DatabaseId, cx: &mut Context<Shell>) {
        let (Some((source, record)), Some(route), Some(task)) = (
            self.citation_record(),
            self.citation_route(),
            self.task_record(),
        ) else {
            return;
        };
        let field = record.wording_property(&[]).or_else(|| {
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
        let source_text = cx.new(|cx| {
            TextInput::new(cx)
                .multiline()
                .read_only()
                .placeholder("Source text")
        });
        let excerpt = cx.new(|cx| {
            TextInput::new(cx)
                .multiline()
                .placeholder("Excerpt to copy")
        });
        for field in [&source_text, &excerpt] {
            cx.observe(field, |_, _, cx| cx.notify()).detach();
        }
        let mut input = |text: &str| cx.new(|cx| TextInput::new(cx).text_value(text));
        let mut form = Form {
            id,
            source,
            route,
            task,
            field: field.into(),
            reference: input(&reference),
            source_text,
            chosen: 0..0,
            excerpt,
            wording: input(""),
            step: Step::Draft,
            label: input("Clarification"),
            kind: input("CLARIFIES"),
            forward: false,
            properties: ["text", "citation", "excerpt"].map(input),
        };
        form.restore_source(cx);
        self.page = Page::Clarification(Box::new(form));
    }
}

fn selection_position(text: &str, bytes: Range<usize>) -> Option<(usize, usize)> {
    let selected = text.get(bytes.clone())?;
    let prefix = text.get(..bytes.start)?;
    Some((prefix.chars().count(), selected.chars().count()))
}

impl Form {
    fn clear_destination(&mut self) {
        self.step = Step::Destination;
    }

    fn begin(&mut self, work: Work) -> (Rc<Request>, Step) {
        let request = Rc::new(Request {
            owner: self.wording.entity_id(),
            destination: self.id,
            work,
        });
        let previous = std::mem::replace(&mut self.step, Step::Pending(request.clone()));
        (request, previous)
    }

    fn owns(&self, request: &Rc<Request>) -> bool {
        self.wording.entity_id() == request.owner
            && self.id == request.destination
            && matches!(&self.step, Step::Pending(active) if Rc::ptr_eq(active, request))
    }

    pub(super) fn reselect(&mut self, id: DatabaseId, task: RecordRef) {
        self.id = id;
        self.task = task;
        self.step = Step::Draft;
    }

    pub(super) fn destination_pending(&self) -> Option<gpui::EntityId> {
        matches!(self.step, Step::Destination).then(|| self.wording.entity_id())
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

    fn restore_source(&mut self, cx: &mut Context<Shell>) {
        let text = self.original();
        let first = text.trim_start();
        let start = text.len() - first.len();
        let end = first
            .char_indices()
            .nth(MAX_EXCERPT)
            .map_or(text.len(), |(i, _)| start + i);
        self.source_text
            .update(cx, |input, cx| input.set_verbatim(text, start..end, cx));
        self.use_selection(cx);
    }

    fn selection(&self, cx: &App) -> Result<Range<usize>, &'static str> {
        let input = self.source_text.read(cx);
        let bytes = input.selection();
        let selected = input
            .text()
            .get(bytes.clone())
            .ok_or("Select a passage again.")?;
        exact_excerpt(self.original(), bytes, selected)
    }

    fn selection_status(&self, cx: &App) -> (String, bool, bool) {
        let input = self.source_text.read(cx);
        let bytes = input.selection();
        let checked = self.selection(cx);
        let valid = checked.is_ok();
        let (label, warn) = match selection_position(input.text(), bytes) {
            Some((_, 0)) => (format!("0/{MAX_EXCERPT} selected"), false),
            Some((start, count)) => (
                format!(
                    "Characters {}–{} · {count}/{MAX_EXCERPT} selected",
                    start + 1,
                    start + count
                ),
                !valid,
            ),
            None => (format!("0/{MAX_EXCERPT} selected"), true),
        };
        let label = match checked {
            Err(problem) if warn => format!("{label} · {problem}"),
            _ => label,
        };
        (label, valid, warn)
    }

    fn excerpt_status(&self, cx: &App) -> (String, bool) {
        let count = self.excerpt.read(cx).text().chars().count();
        let checked = self.excerpt_bytes(cx);
        let hint = match &checked {
            Ok(bytes) => {
                let (start, _) = selection_position(self.original(), bytes.clone())
                    .expect("exact excerpt has valid source boundaries");
                format!(
                    "Source characters {}–{} · Commit copies only these three fields.",
                    start + 1,
                    start + count
                )
            }
            Err(problem) => problem.to_string(),
        };
        (
            format!("{count}/{MAX_EXCERPT} characters · {hint}"),
            checked.is_ok(),
        )
    }

    fn use_selection(&mut self, cx: &mut Context<Shell>) {
        if let Ok(bytes) = self.selection(cx) {
            let text = &self.original()[bytes.clone()];
            self.excerpt.update(cx, |input, cx| {
                input.set_verbatim(text, text.len()..text.len(), cx)
            });
            self.chosen = bytes;
        }
    }

    fn excerpt_bytes(&self, cx: &App) -> Result<Range<usize>, &'static str> {
        exact_excerpt(
            self.original(),
            self.chosen.clone(),
            self.excerpt.read(cx).text(),
        )
    }

    fn draft(&self, cx: &App) -> Result<Draft, String> {
        let wording = self.wording.read(cx).text();
        let reference = self.reference.read(cx).text();
        let bytes = self.excerpt_bytes(cx)?;
        if wording.trim().is_empty() || reference.trim().is_empty() {
            return Err("Enter both a clarification and a source reference.".into());
        }
        let citation = self
            .source
            .citation(reference, &self.field, bytes)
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

    fn proposal(&self, cx: &App) -> NoteMapping {
        let [text, citation, excerpt] = self
            .properties
            .each_ref()
            .map(|input| input.read(cx).text().to_owned());
        NoteMapping::new(
            PathStep {
                to: self.label.read(cx).text().into(),
                rel_type: self.kind.read(cx).text().into(),
                forward: self.forward,
            },
            text,
            citation,
            excerpt,
        )
    }

    fn show_mapping(&mut self, vocabulary: Vocabulary) {
        let destination = vocabulary
            .preferred_link()
            .map_or(Destination::Unavailable, |step| {
                Destination::existing(&vocabulary, step)
            });
        self.step = Step::Mapping {
            vocabulary: Box::new(vocabulary),
            destination,
        };
    }

    fn show_preview(&mut self, preview: Box<Preview>) {
        self.task = preview.draft().task.clone();
        self.step = Step::Preview(preview);
    }
}

impl Shell {
    pub(super) fn use_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form()
            && matches!(form.step, Step::Draft | Step::Destination)
        {
            form.use_selection(cx);
        }
    }

    pub(super) fn restore_source(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = self.form()
            && matches!(form.step, Step::Draft | Step::Destination)
        {
            form.restore_source(cx);
        }
    }

    fn set_clarification_picker(&mut self, role: Option<Role>, cx: &mut Context<Self>) {
        if let Some(form) = self.form()
            && let Step::Mapping {
                destination: Destination::Existing { picker, .. },
                ..
            } = &mut form.step
        {
            *picker = role.map(|role| {
                let filter =
                    cx.new(|cx| TextInput::new(cx).placeholder("Search string properties"));
                let input = cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify());
                Picker {
                    role,
                    filter,
                    _input: input,
                }
            });
            cx.notify();
        }
    }

    fn choose_clarification_property(&mut self, role: Role, name: &str) {
        if let Some(form) = self.form()
            && let Step::Mapping {
                vocabulary,
                destination: Destination::Existing { mapping, picker },
            } = &mut form.step
            && picker.as_ref().is_some_and(|p| p.role == role)
            && vocabulary.assign(mapping, role, name)
        {
            *picker = None;
        }
    }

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

    // Studio resolves a pending type review itself, including a confirmed
    // save that finishes after close. Other reads lose ownership immediately.
    pub(in crate::shell) fn close_clarification_destination(&mut self, id: DatabaseId) {
        if let Some(form) = self.form()
            && form.id == id
            && !matches!(&form.step, Step::Pending(request) if matches!(request.work, Work::Types))
        {
            form.clear_destination();
        }
    }

    // Only the initiating form can consume this read. A cancelled search
    // or a new draft for the same database cannot inherit it.
    fn read_clarification<T: Send + 'static>(
        &mut self,
        work: Work,
        pending: Pending<Result<T, Issue>>,
        apply: impl FnOnce(&mut Form, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = self.form() else { return };
        let (request, previous) = form.begin(work);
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
                    && form.owns(&request)
                {
                    form.step = previous;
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
        let Some(action) = form.step.next_action() else {
            return;
        };
        let id = form.id;
        let snapshot = |notice: &mut Option<String>| {
            let session = self
                .route
                .workspace()
                .get(id)
                .filter(|db| db.mode() == Mode::ReadOnlySnapshot)
                .and_then(|db| db.session());
            *notice = session.is_none().then(|| {
                "Finish any edits and open a read-only snapshot of the destination first.".into()
            });
            session
        };
        let mut prepare = || {
            let session = snapshot(&mut tab.notice)?;
            match form.draft(cx) {
                Ok(draft) => Some((session, draft)),
                Err(e) => {
                    tab.notice = Some(e);
                    None
                }
            }
        };
        match action {
            NextAction::Reselect => {
                if let Some(task) = tab.task {
                    self.open_record(task, true, cx);
                }
            }
            NextAction::Inspect => {
                let Some((session, draft)) = prepare() else {
                    return;
                };
                let read = draft.inspect(session);
                self.read_clarification(Work::Inspect, read, Form::show_mapping, cx);
            }
            NextAction::Preview(mapping) => {
                let Some((session, draft)) = prepare() else {
                    return;
                };
                let read = draft.preview(session, mapping.clone());
                self.read_clarification(
                    Work::Preview,
                    read,
                    |f, preview| f.show_preview(Box::new(preview)),
                    cx,
                );
            }
            NextAction::ReviewTypes => {
                let Some((reader, draft)) = prepare() else {
                    return;
                };
                let mapping = form.proposal(cx);
                let read = draft.inspect(reader);
                let (request, previous) = form.begin(Work::Types);
                self.review_clarification_types(
                    (id, read),
                    &draft,
                    &mapping,
                    move |shell, id, result, cx| {
                        shell.finish_type_review(id, request, previous, result, cx);
                    },
                    cx,
                );
            }
            NextAction::Stage(preview) => {
                if snapshot(&mut tab.notice).is_none() {
                    return;
                }
                let proposal = Proposal::Clarification {
                    preview: Box::new(preview.clone()),
                    source: Box::new(form.source.clone()),
                    owner: form.wording.entity_id(),
                };
                self.activate_database(id, cx);
                self.switch_edit(Some(proposal), cx);
            }
        }
    }

    fn finish_type_review(
        &mut self,
        id: DatabaseId,
        request: Rc<Request>,
        previous: Step,
        result: TypeReview,
        cx: &mut Context<Self>,
    ) {
        let closed = self
            .workspace()
            .get(id)
            .and_then(|db| db.session())
            .is_none();
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        let Page::Clarification(f) = &mut tab.page else {
            return;
        };
        if f.id != id || !f.owns(&request) {
            return;
        }
        f.step = previous;
        if closed || matches!(result, TypeReview::DestinationClosed) {
            f.clear_destination();
        }
        tab.notice = Some(match result {
            TypeReview::DestinationClosed => "Select the destination task again.".into(),
            TypeReview::Declined => {
                "Ontology unchanged. Choose another mapping or revise the proposal.".into()
            }
            TypeReview::Conflict(e) => e,
            TypeReview::Saved(Err(e)) => {
                f.clear_destination();
                e
            }
            TypeReview::Saved(Ok(preview)) => {
                if !closed {
                    f.show_preview(preview);
                }
                "Ontology saved. Review and commit the clarification separately.".into()
            }
        });
        cx.notify();
    }
}
