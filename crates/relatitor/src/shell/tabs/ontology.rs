//! One editable ontology per open database, with reviewed saves (#63, #64). Parsing stays
//! off the UI thread. The last valid draft owns the diagram and its IDs.

pub(in crate::shell) mod draft;
pub(in crate::shell) mod drift;
mod form;
mod history;
pub(in crate::shell) use history::clarification::TypeReview;
#[cfg(test)]
mod tests;
mod view;

use std::collections::HashMap;

use gpui::{Context, Entity, Focusable, Subscription, Window, actions, prelude::*};
use relatitor_core::cypher::ErrorPosition;
use relatitor_core::graph::{NodePosition, Selection};
use relatitor_core::ontology::{
    self, Problem,
    studio::{Draft, Type},
};
use relatitor_core::session::RunOptions;
use relatitor_core::shell::{DatabaseId, DatabaseTab, Scope};

use self::form::Form;
pub use self::view::{inspector, render};
use crate::shell::{
    Shell,
    registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
};
use crate::ui::code_editor::{
    CodeEditor, DiagnosticPresentation, EditorEvent, Language, SyntaxError,
};

const TAB: DatabaseTab = DatabaseTab::Ontology;

actions!(ontology, [Validate, Save, History]);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<Validate>(
        "ontology.validate",
        "Validate the ontology",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<Save>(
        "ontology.save",
        "Review and save the ontology…",
        ActionScope::Database,
        MapsTo::Relate("db.ontology.set"),
    ))?;
    r.register(ActionEntry::new::<History>(
        "ontology.history",
        "Show ontology history",
        ActionScope::Database,
        MapsTo::AppOnly,
    ))?;
    Ok(())
}

struct InvalidStored {
    source: String,
    problems: Vec<Problem>,
}

#[derive(Default)]
pub struct OntologyTabs(HashMap<DatabaseId, Slot>, drift::Reports);

/// Only the most recent palette action should run once the read finishes.
#[derive(Clone, Copy)]
enum AfterRead {
    History,
    Drift,
    Draft(draft::Source),
}

enum Slot {
    Loading(Option<AfterRead>),
    Panel(history::Panel),
    Failed(String),
    InvalidStored(InvalidStored),
    Empty,
    Sharing,
    Drafting(draft::Drafting),
    DraftProblems(Vec<Problem>),
    Ready(Box<Studio>),
}

impl OntologyTabs {
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.0.remove(&id);
        self.1.clear(id);
    }

    fn get(&self, id: DatabaseId) -> Option<&Studio> {
        match self.0.get(&id) {
            Some(Slot::Ready(studio)) => Some(studio),
            _ => None,
        }
    }

    fn get_mut(&mut self, id: DatabaseId) -> Option<&mut Studio> {
        match self.0.get_mut(&id) {
            Some(Slot::Ready(studio)) => Some(studio),
            _ => None,
        }
    }
}

struct Studio {
    original: Option<String>,
    // A generated draft stays identifiable through Validate and undo.
    inferred_source: Option<String>,
    draft: Draft,
    editor: Entity<CodeEditor>,
    selected: Option<Type>,
    problems: Vec<Problem>,
    pending: bool,
    form: Option<Form>,
    _subscriptions: Vec<Subscription>,
}

impl Studio {
    fn unsaved(&self, cx: &gpui::App) -> bool {
        self.original.as_deref() != Some(self.editor.read(cx).text())
    }

    fn valid(&self) -> bool {
        !self.pending && self.problems.is_empty()
    }

    fn new(
        id: DatabaseId,
        original: Option<String>,
        draft: Draft,
        cx: &mut Context<Shell>,
    ) -> Self {
        let editor = cx.new(|cx| {
            CodeEditor::new(cx)
                .language(Language::OntologyYaml)
                .aria_label("Ontology YAML")
                .fill_height()
                .with_text(draft.document().source())
        });
        editor.update(cx, |editor, cx| editor.reveal(0..0, cx));
        let changed = cx.subscribe(&editor, move |shell, _, event: &EditorEvent, cx| {
            shell.validate_ontology(id, matches!(event, EditorEvent::Run), cx);
        });
        let cursor = cx.observe(&editor, move |shell, editor, cx| {
            let Some(studio) = shell.ontology.get(id) else {
                return;
            };
            let editor = editor.read(cx);
            if studio.valid() && studio.draft.document().source() == editor.text() {
                let entry = studio.draft.at(editor.selection().start);
                if entry != studio.selected {
                    shell.select_ontology_type(id, entry, false, cx);
                }
            }
        });
        Self {
            inferred_source: original
                .is_none()
                .then(|| draft.document().source().to_owned()),
            original,
            draft,
            editor,
            selected: None,
            problems: Vec::new(),
            pending: false,
            form: None,
            _subscriptions: vec![changed, cursor],
        }
    }
}

/// Load on the first visit. Visiting another tab or another database keeps
/// this editor, including invalid text, undo history and the selection.
pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    shell.check_ontology_sharing(cx);
    if shell.route.scope() != Scope::Database || shell.route.tab() != TAB {
        return;
    }
    let Some(db) = shell.route.workspace().active() else {
        return;
    };
    let id = db.id();
    let Some(session) = db.session() else {
        return;
    };
    if shell.ontology.0.contains_key(&id) {
        return;
    }
    let read = ontology::get(session, RunOptions::background());
    shell.ontology.0.insert(id, Slot::Loading(None));
    let pending = cx.background_spawn(async move {
        read.wait().map_err(|err| err.to_string()).map(|current| {
            current.map(|source| {
                Draft::parse(source.clone()).map_err(|problems| InvalidStored { source, problems })
            })
        })
    });
    cx.spawn(async move |this, cx| {
        let result = pending.await;
        let _ = this.update(cx, |shell, cx| {
            let Some(Slot::Loading(next)) = shell.ontology.0.get(&id) else {
                return;
            };
            let next = *next;
            let slot = match result {
                Err(error) => Slot::Failed(error),
                Ok(None) => Slot::Empty,
                Ok(Some(Err(invalid))) => Slot::InvalidStored(invalid),
                Ok(Some(Ok(draft))) => {
                    let original = Some(draft.document().source().to_owned());
                    Slot::Ready(Box::new(Studio::new(id, original, draft, cx)))
                }
            };
            shell.ontology.0.insert(id, slot);
            shell.refresh_ontology_graph(id, cx);
            match next {
                Some(AfterRead::Drift) => shell.check_drift(id, cx),
                Some(AfterRead::History) => shell.show_ontology_history(id, cx),
                Some(AfterRead::Draft(source)) => shell.begin_ontology_draft(id, source, cx),
                None => {}
            }
            cx.notify();
        });
    })
    .detach();
}

impl Shell {
    pub(in crate::shell) fn on_validate_ontology(
        &mut self,
        _: &Validate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tab(TAB, cx);
        if let Some(id) = self.workspace().active().map(|db| db.id()) {
            if let Some(studio) = self.ontology.get(id) {
                window.focus(&studio.editor.focus_handle(cx), cx);
            }
            self.validate_ontology(id, true, cx);
        }
    }

    fn validate_ontology(&mut self, id: DatabaseId, force: bool, cx: &mut Context<Self>) {
        let Some(studio) = self.ontology.get_mut(id) else {
            return;
        };
        let editor = studio.editor.read(cx);
        if !force && studio.valid() && studio.draft.document().source() == editor.text() {
            return;
        }
        studio.pending = true;
        studio.form = None;
        studio.problems.clear();
        let text = editor.text().to_owned();
        cx.notify();
        let pending = cx.background_spawn(async move {
            Draft::parse(text.clone()).map_err(|errors| (text, errors))
        });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |shell, cx| {
                let Some(studio) = shell.ontology.get_mut(id) else {
                    return;
                };
                let editor = studio.editor.read(cx);
                // A result from before a subsequent keystroke, undo, or graph
                // edit cannot change the currently displayed text or errors.
                let source = match &result {
                    Ok(draft) => draft.document().source(),
                    Err((text, _)) => text,
                };
                if editor.text() != source {
                    return;
                }
                studio.pending = false;
                match result {
                    Ok(draft) => {
                        studio.selected = draft.at(editor.selection().start);
                        studio.draft = draft;
                        studio.problems.clear();
                        shell.refresh_ontology_graph(id, cx);
                    }
                    Err((text, problems)) => {
                        let errors = problems
                            .iter()
                            .filter_map(|problem| {
                                let offset = problem.position?.offset(&text);
                                Some(SyntaxError {
                                    position: ErrorPosition::at_offset(&text, offset),
                                    message: problem.message.clone(),
                                })
                            })
                            .collect();
                        studio.problems = problems;
                        studio.editor.update(cx, |editor, cx| {
                            editor.set_syntax_errors(
                                errors,
                                DiagnosticPresentation::UnderlinesOnly,
                                cx,
                            )
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_ontology_graph(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let (Some(studio), Some(db)) = (self.ontology.get(id), self.workspace().get(id)) else {
            return;
        };
        let mut graph = studio.draft.graph(db.label_colours());
        if let Some(previous) = db.graph(TAB) {
            let pins = previous
                .nodes()
                .iter()
                .filter_map(|node| {
                    let point = node.pinned?;
                    Some(NodePosition {
                        id: node.id.clone(),
                        x: point.x,
                        y: point.y,
                    })
                })
                .collect::<Vec<_>>();
            graph.record_moves(&pins);
        }
        let selection = studio
            .selected
            .as_ref()
            .map(Type::selection)
            .unwrap_or_default();
        if let Some(previous) = db.graph(TAB)
            && previous.nodes() == graph.nodes()
            && previous.relationships() == graph.relationships()
        {
            // A property or comment edit needs no fresh layout.
            self.mark_ontology_graph(id, selection, cx);
        } else {
            graph.record_selection(selection);
            self.set_graph(id, TAB, graph, cx);
        }
    }

    fn mark_ontology_graph(
        &mut self,
        id: DatabaseId,
        selection: Selection,
        cx: &mut Context<Self>,
    ) {
        let Some(model) = self
            .route
            .workspace_mut()
            .get_mut(id)
            .and_then(|db| db.graph_mut(TAB))
        else {
            return;
        };
        if model.selection() == &selection {
            return;
        }
        model.select(selection.clone());
        if self.surfaces.tab_of(id) == Some(TAB)
            && let Some(surface) = self.surfaces.get(id)
        {
            surface.update(cx, |surface, _| surface.select(selection));
        }
    }

    /// These IDs are ontology definitions, never database element IDs.
    pub(in crate::shell) fn ontology_page_selection(
        &mut self,
        id: DatabaseId,
        selection: Selection,
        cx: &mut Context<Self>,
    ) {
        self.select_ontology_type(id, Type::from_selection(&selection), true, cx);
    }

    fn select_ontology_type(
        &mut self,
        id: DatabaseId,
        entry: Option<Type>,
        reveal: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(studio) = self.ontology.get_mut(id) else {
            return;
        };
        let entry = entry.filter(|e| e.name(studio.draft.document().model()).is_some());
        if reveal
            && studio.valid()
            && let Some(range) = entry.as_ref().and_then(|t| studio.draft.key(t))
        {
            studio
                .editor
                .update(cx, |editor, cx| editor.reveal_definition(range, cx));
        }
        if studio.selected != entry {
            if let Some(form) = &mut studio.form
                && !form.pick_endpoint(entry.as_ref(), cx)
            {
                studio.form = None;
            }
            studio.selected = entry.clone();
        }
        self.mark_ontology_graph(
            id,
            entry.as_ref().map(Type::selection).unwrap_or_default(),
            cx,
        );
        cx.notify();
    }
}
