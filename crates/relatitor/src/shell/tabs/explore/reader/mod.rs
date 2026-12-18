//! Reader state is local to an open database. Cross-database reads borrow
//! each store’s established session. Corrections only reach its Edit stage.
#[cfg(test)]
mod tests;
mod view;

use super::{job::Job, state};
use crate::{
    shell::{
        Shell,
        registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
    },
    ui::text_input::TextInput,
};
use gpui::{Context, Entity as Field, Window, actions, prelude::*};
use relatitor_core::{
    explore::{
        ProfileKey,
        filter::{CompiledFilter, Filter},
        reader::{self, Chunk, Document, Extraction, Library, MatchBy},
    },
    session::RunOptions,
    settings::{DocumentMapping, Lens},
    shell::{DatabaseId, DatabaseTab, PreferencesState},
};

pub(in crate::shell) use view::inspector;
pub(super) use view::{mapping_button, mapping_form, render};

actions!(
    reader,
    [
        MapReader,
        PreviousChunk,
        NextChunk,
        CompareChunks,
        EditEntity,
        RemoveLink,
        MergeEntities
    ]
);
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    for a in [
        ActionEntry::new::<MapReader>(
            "reader.mapping",
            "Configure the Reader mapping",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<PreviousChunk>(
            "reader.previous",
            "Read the previous chunk",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<NextChunk>(
            "reader.next",
            "Read the next chunk",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<CompareChunks>(
            "reader.compare",
            "Compare this chunk in other open databases",
            ActionScope::Database,
            MapsTo::Relate("MATCH"),
        ),
        ActionEntry::new::<EditEntity>(
            "reader.rename",
            "Stage the Reader entity name",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<RemoveLink>(
            "reader.unlink",
            "Stage removal of the selected entity link",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<MergeEntities>(
            "reader.merge",
            "Choose a Reader entity to merge into",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
    ] {
        r.register(a)?;
    }
    Ok(())
}

pub fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &MapReader, w, cx| s.reader_mapping(w, cx)))
        .on_action(cx.listener(|s, _: &PreviousChunk, _, cx| s.reader_step(-1, cx)))
        .on_action(cx.listener(|s, _: &NextChunk, _, cx| s.reader_step(1, cx)))
        .on_action(
            cx.listener(|s, _: &CompareChunks, _, cx| s.compare_reader(MatchBy::Position, cx)),
        )
        .on_action(cx.listener(|s, _: &EditEntity, _, cx| s.correct_reader(Correction::Rename, cx)))
        .on_action(cx.listener(|s, _: &RemoveLink, _, cx| s.correct_reader(Correction::Unlink, cx)))
        .on_action(
            cx.listener(|s, _: &MergeEntities, _, cx| s.correct_reader(Correction::PickMerge, cx)),
        )
}

#[derive(Clone, PartialEq)]
struct Request {
    key: ProfileKey,
    mapping: DocumentMapping,
    filter: Option<Filter>,
}

struct Editor {
    fields: [Field<TextInput>; 5],
    error: Option<String>,
}
struct Matched {
    title: String,
    extraction: Extraction,
}
struct Comparison {
    database: String,
    state: ComparisonState,
}
enum ComparisonState {
    Reading { _job: Job },
    Matched(Matched),
    Unmatched(String),
}
struct ActiveComparison {
    by: MatchBy,
    results: Vec<Comparison>,
    show_unmatched: bool,
}
struct CorrectionForm {
    revision: u64,
    targets: Option<std::collections::BTreeSet<(String, i64)>>,
    entity: reader::Entity,
    name: Field<TextInput>,
    picking: bool,
}

#[derive(Clone, Copy)]
enum Correction {
    Rename,
    Unlink,
    PickMerge,
    Merge(i64),
}

#[derive(Default)]
pub(super) struct Reader {
    request: Option<Request>,
    editor: Option<Editor>,
    loading: Option<Job>,
    error: Option<String>,
    library: Option<Library>,
    source: usize,
    at: usize,
    comparison: Option<ActiveComparison>,
    edit: Option<CorrectionForm>,
    merging: Option<Job>,
    notice: Option<(u64, String)>,
}

impl Reader {
    pub(super) fn settled(&self) -> bool {
        self.request.is_some()
            && self.loading.is_none()
            && self.merging.is_none()
            && self.comparison.as_ref().is_none_or(|c| {
                c.results
                    .iter()
                    .all(|r| !matches!(r.state, ComparisonState::Reading { .. }))
            })
    }
    pub(super) fn shown(&self) -> Option<CompiledFilter> {
        Some(self.library.as_ref()?.shown.clone())
    }
    fn page(&self) -> Option<(&Document, &Chunk)> {
        let doc = self.library.as_ref()?.documents.get(self.source)?;
        Some((doc, doc.chunks.get(self.at)?))
    }
    fn stop_comparison(&mut self) {
        self.comparison = None;
    }

    fn clear_correction(&mut self) {
        self.edit = None;
        self.merging = None;
        self.notice = None;
    }
}

fn mapping(shell: &Shell, id: DatabaseId) -> Option<DocumentMapping> {
    let db = shell.workspace().get(id)?;
    if let PreferencesState::Loaded(prefs) = db.preferences()
        && let Some(m) = &prefs.document_mapping
    {
        return Some(m.clone());
    }
    state::profile(shell, id)?
        .document
        .as_ref()
        .map(reader::mapping)
}

pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(db) = shell.workspace().get(id) else {
        return;
    };
    if db.explore().frame.lens != Lens::Reader {
        return;
    }
    let Some(key) = shell.explore.get(id).and_then(|t| t.key) else {
        return;
    };
    let Some(mapping) = mapping(shell, id) else {
        return;
    };
    let filter = db
        .explore()
        .frame
        .filter()
        .filter(|f| f.has_conditions())
        .cloned();
    let request = Request {
        key,
        mapping,
        filter,
    };
    let Some(view) = shell.reader(id) else {
        return;
    };
    if view.request.as_ref() == Some(&request) {
        return;
    }
    let Some(session) = db.session() else {
        return;
    };
    let pending = reader::load(
        session,
        request.mapping.clone(),
        request.filter.clone(),
        RunOptions::for_profile(&shell.default_guardrails()),
    );
    // Entering Edit opens another session. Retain the selected chunk
    // by id, then compare the writer's fresh extraction.
    let previous = view
        .page()
        .map(|(_, chunk)| (chunk.id, view.comparison.as_ref().map(|c| c.by)));
    let job = Job::start(pending, cx, move |s, outcome, cx| {
        let Some(v) = s.reader_mut(id) else {
            return;
        };
        v.loading = None;
        match outcome {
            Ok(lib) => {
                let position = previous.and_then(|(chunk, by)| {
                    lib.documents.iter().enumerate().find_map(|(i, doc)| {
                        doc.chunks
                            .iter()
                            .position(|c| c.id == chunk)
                            .map(|j| (i, j, by))
                    })
                });
                v.library = Some(lib);
                if let Some((source, at, by)) = position {
                    v.source = source;
                    v.at = at;
                    if let Some(by) = by
                        && s.active_reader() == Some(id)
                    {
                        s.compare_reader(by, cx);
                    }
                }
            }
            Err(error) => v.error = Some(error.to_string()),
        }
    });
    if let Some(v) = shell.reader_mut(id) {
        *v = Reader {
            editor: v.editor.take(),
            request: Some(request),
            loading: Some(job),
            ..Default::default()
        };
    }
    cx.notify();
}

impl Shell {
    fn reader(&self, id: DatabaseId) -> Option<&Reader> {
        Some(&self.explore.get(id)?.reader)
    }
    fn reader_mut(&mut self, id: DatabaseId) -> Option<&mut Reader> {
        Some(&mut self.explore.get_mut(id)?.reader)
    }

    /// A merge in flight must not stage its links after the user
    /// discards the batch or leaves the writer that requested it.
    pub(in crate::shell) fn clear_reader_correction(&mut self, id: DatabaseId) {
        if let Some(reader) = self.reader_mut(id) {
            reader.clear_correction();
        }
    }

    fn active_reader(&self) -> Option<DatabaseId> {
        let db = self.workspace().active()?;
        (db.tab() == DatabaseTab::Explore && db.explore().frame.lens == Lens::Reader)
            .then_some(db.id())
    }

    fn reader_mapping(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = self
            .workspace()
            .active()
            .filter(|db| db.tab() == DatabaseTab::Explore)
        else {
            return;
        };
        let id = db.id();
        let Some(tab) = self.explore.get(id) else {
            return;
        };
        if tab.reader.editor.is_some() {
            window.focus(&tab.focus, cx);
            if let Some(v) = self.reader_mut(id) {
                v.editor = None;
            }
        } else {
            let values = mapping(self, id)
                .map(|m| {
                    [
                        m.document_label,
                        m.chunk_label,
                        m.chunk_to_document,
                        m.next_chunk,
                        m.chunk_to_entity,
                    ]
                })
                .unwrap_or_default();
            let fields = values.map(|value| cx.new(|cx| TextInput::new(cx).text_value(&value)));
            window.focus(&gpui::Focusable::focus_handle(&fields[0], cx), cx);
            if let Some(v) = self.reader_mut(id) {
                v.editor = Some(Editor {
                    fields,
                    error: None,
                });
            }
        }
        cx.notify();
    }

    fn save_reader_mapping(
        &mut self,
        id: DatabaseId,
        reset: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.explore.get(id) else {
            return;
        };
        let Some(editor) = &tab.reader.editor else {
            return;
        };
        let [
            document_label,
            chunk_label,
            chunk_to_document,
            next_chunk,
            chunk_to_entity,
        ] = editor
            .fields
            .each_ref()
            .map(|f| f.read(cx).text().trim().to_owned());
        let m = DocumentMapping {
            document_label,
            chunk_label,
            chunk_to_document,
            next_chunk,
            chunk_to_entity,
        };
        if !reset && let Err(error) = reader::validate(&m) {
            if let Some(e) = self.reader_mut(id).and_then(|v| v.editor.as_mut()) {
                e.error = Some(error);
            }
            cx.notify();
            return;
        }
        if !self
            .workspace()
            .get(id)
            .is_some_and(|db| matches!(db.preferences(), PreferencesState::Loaded(_)))
        {
            return;
        }
        window.focus(&tab.focus, cx);
        self.change_preferences(
            id,
            |prefs| prefs.document_mapping = (!reset).then_some(m),
            cx,
        );
        if let Some(v) = self.reader_mut(id) {
            v.editor = None;
            v.request = None;
        }
        if !reset {
            self.select_lens(id, Lens::Reader, cx);
        }
        cx.notify();
    }

    fn reader_step(&mut self, direction: isize, cx: &mut Context<Self>) {
        let Some(id) = self.active_reader() else {
            return;
        };
        if let Some(v) = self.reader(id)
            && let Some(at) = v.at.checked_add_signed(direction)
            && v.page().is_some_and(|(doc, _)| at < doc.chunks.len())
        {
            self.turn_reader(id, v.source, at, cx);
        }
    }

    /// Direct clicks, the document list and keyboard navigation all
    /// retire old reads before submitting the next chunk's comparison.
    fn turn_reader(&mut self, id: DatabaseId, source: usize, at: usize, cx: &mut Context<Self>) {
        let Some(v) = self.reader_mut(id) else {
            return;
        };
        if (v.source, v.at) == (source, at) {
            return;
        }
        v.source = source;
        v.at = at;
        v.clear_correction();
        // Dropping a comparison also cancels its session job.
        if let Some(active) = &mut v.comparison {
            active.results.clear();
            let by = active.by;
            self.compare_reader(by, cx);
        }
        cx.notify();
    }

    fn compare_reader(&mut self, by: MatchBy, cx: &mut Context<Self>) {
        let Some(id) = self.active_reader() else {
            return;
        };
        let Some((doc, chunk)) = self.reader(id).and_then(Reader::page) else {
            return;
        };
        let anchor = doc.anchor(chunk);
        let chunk_id = chunk.id;
        let mut results = vec![];
        for db in self.workspace().iter().filter(|db| db.id() != id) {
            let index = results.len();
            let state = match (db.session(), mapping(self, db.id())) {
                (None, _) => ComparisonState::Unmatched("Database unavailable".into()),
                (_, None) => {
                    ComparisonState::Unmatched("No Reader mapping. Configure it in Explore.".into())
                }
                (Some(session), Some(m)) => {
                    let pending = reader::load(
                        session,
                        m,
                        None,
                        RunOptions::for_profile(&self.default_guardrails()),
                    );
                    let anchor = anchor.clone();
                    let job = Job::start(pending, cx, move |s, outcome, _| {
                        let Some(v) = s.reader_mut(id) else {
                            return;
                        };
                        let Some((_, current)) = v.page().filter(|(_, c)| c.id == chunk_id) else {
                            return;
                        };
                        let result = outcome.map_err(|e| e.to_string()).and_then(|lib| {
                            let (matched, found) =
                                anchor.locate(&lib, by).map_err(str::to_owned)?;
                            Ok(Matched {
                                title: matched.title.clone(),
                                extraction: found.extraction(Some(current)),
                            })
                        });
                        if let Some(row) = v
                            .comparison
                            .as_mut()
                            .filter(|c| c.by == by)
                            .and_then(|c| c.results.get_mut(index))
                            && matches!(row.state, ComparisonState::Reading { .. })
                        {
                            row.state = match result {
                                Ok(m) => ComparisonState::Matched(m),
                                Err(reason) => ComparisonState::Unmatched(reason),
                            };
                        }
                    });
                    ComparisonState::Reading { _job: job }
                }
            };
            results.push(Comparison {
                database: db.database().name.clone(),
                state,
            });
        }
        if let Some(v) = self.reader_mut(id) {
            v.comparison = Some(ActiveComparison {
                by,
                results,
                show_unmatched: v.comparison.as_ref().is_some_and(|c| c.show_unmatched),
            });
        }
        cx.notify();
    }

    fn edit_reader_entity(
        &mut self,
        id: DatabaseId,
        entity_id: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stage) = self.edits.stage(id) else {
            return;
        };
        let Some((doc, chunk)) = self.reader(id).and_then(Reader::page) else {
            return;
        };
        let Some(entity) = chunk.entities.iter().find(|e| e.id == entity_id) else {
            return;
        };
        let changes = reader::Corrections::new(stage);
        let pending = changes.pending(entity);
        if pending.blocked.is_some() {
            return;
        }
        let mut entity = entity.clone();
        if let Some(name) = pending.name {
            entity.name = name.to_owned();
        }
        let form = CorrectionForm {
            revision: stage.revision(),
            targets: changes.merge_targets(doc, entity.id),
            name: cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder("Entity name")
                    .text_value(&entity.name)
            }),
            entity,
            picking: false,
        };
        if let Some(v) = self.reader_mut(id).filter(|v| v.merging.is_none()) {
            window.focus(&gpui::Focusable::focus_handle(&form.name, cx), cx);
            v.edit = Some(form);
            v.notice = None;
            cx.notify();
        }
    }

    fn correct_reader(&mut self, action: Correction, cx: &mut Context<Self>) {
        let Some(id) = self.active_reader() else {
            return;
        };
        let Some(revision) = self.edits.stage(id).map(|stage| stage.revision()) else {
            return;
        };
        let Some(v) = self.reader_mut(id) else {
            return;
        };
        if v.merging.is_some() {
            return;
        }
        let Some(form) = v.edit.as_mut().filter(|f| f.revision == revision) else {
            return;
        };
        let result = match action {
            Correction::Rename => {
                let name = form.name.read(cx).text().to_owned();
                let entity = form.entity.clone();
                let Some(stage) = self.edits.stage_mut(id) else {
                    return;
                };
                reader::rename(stage, &entity, &name)
            }
            Correction::Unlink => {
                let entity = form.entity.clone();
                let Some(stage) = self.edits.stage_mut(id) else {
                    return;
                };
                reader::unlink(stage, &entity)
            }
            Correction::PickMerge => {
                if form.targets.is_none() {
                    return;
                }
                form.picking = !form.picking;
                cx.notify();
                return;
            }
            Correction::Merge(to) => {
                if !form.picking
                    || !form
                        .targets
                        .as_ref()
                        .is_some_and(|targets| targets.iter().any(|(_, id)| *id == to))
                {
                    return;
                }
                let source = form.entity.id;
                let Some(session) = self.workspace().get(id).and_then(|db| db.session()) else {
                    return;
                };
                let pending = reader::merge(session, source, to, RunOptions::background());
                let job = Job::start(pending, cx, move |s, outcome, _| {
                    let Some(stage) = s
                        .edits
                        .stage_mut(id)
                        .filter(|stage| stage.revision() == revision)
                    else {
                        s.reader_notice(
                            id,
                            Err("The edit session changed. No merge was staged.".into()),
                        );
                        return;
                    };
                    let result = outcome
                        .map_err(|e| e.to_string())
                        .and_then(|merge| merge.stage(stage));
                    s.reader_notice(id, result);
                });
                if let Some(v) = self.reader_mut(id) {
                    v.merging = Some(job);
                }
                cx.notify();
                return;
            }
        };
        self.reader_notice(id, result);
        cx.notify();
    }

    fn reader_notice(&mut self, id: DatabaseId, result: Result<(), String>) {
        let revision = self.edits.stage(id).map(|stage| stage.revision());
        if let Some(v) = self.reader_mut(id) {
            v.merging = None;
            if result.is_ok() {
                v.edit = None;
            }
            v.notice = revision.map(|r| {
                (
                    r,
                    result.err().unwrap_or_else(|| {
                        "Correction staged. Review changes before committing.".into()
                    }),
                )
            });
        }
    }
}
