//! Vectors lens (#92). The profile and projection belong to the database.
//! The current filter and colour choice only refresh the small id/group read.
mod canvas;
mod meaning;
#[cfg(test)]
mod tests;
mod view;

use super::job::Job;
use crate::shell::{
    Shell,
    registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError},
};
use gpui::{Context, FocusHandle, Window, actions, prelude::*};
use relatitor_core::{
    catalog::CatalogState,
    explore::{
        ProfileKey,
        filter::Filter,
        projection::{self, Progress, Property},
        scatter::{self, Plot},
    },
    inspect::similar::{self, SimilarHit, SimilarRequest, SimilarSource, VectorIndexChoice},
    query::RunKind,
    session::RunOptions,
    settings::Lens,
    shell::{DatabaseId, DatabaseTab, Selected, SelectedElements},
};
use std::sync::{Arc, Mutex};
pub(in crate::shell) use view::inspector;
pub(super) use view::render;

actions!(
    vectors,
    [
        FitScatter,
        Lasso,
        ShowGraph,
        ShowTable,
        SelectNeighbours,
        SearchByMeaning,
        SubmitMeaning
    ]
);

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    for action in [
        ActionEntry::new::<SearchByMeaning>(
            "vectors.meaning",
            "Search by meaning on the Vectors lens",
            ActionScope::Database,
            MapsTo::Relate("SHOW INDEXES"),
        ),
        ActionEntry::new::<SubmitMeaning>(
            "vectors.submit_meaning",
            "Send the vector search text to OpenAI",
            ActionScope::Database,
            MapsTo::Relate("db.index.vector.queryNodes"),
        ),
        ActionEntry::new::<FitScatter>(
            "vectors.fit",
            "Fit the vector plot",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<Lasso>(
            "vectors.lasso",
            "Lasso points on the vector plot",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<SelectNeighbours>(
            "vectors.select_neighbours",
            "Select vector neighbours",
            ActionScope::Database,
            MapsTo::AppOnly,
        ),
        ActionEntry::new::<ShowGraph>(
            "vectors.graph",
            "Show vector selection as a graph",
            ActionScope::Database,
            MapsTo::Relate("id(n) IN $ids"),
        ),
        ActionEntry::new::<ShowTable>(
            "vectors.table",
            "Show vector selection as a table",
            ActionScope::Database,
            MapsTo::Relate("id(n) IN $ids · UNWIND $selection.hits"),
        ),
    ] {
        r.register(action)?;
    }
    Ok(())
}

pub fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &SearchByMeaning, window, cx| s.toggle_meaning(window, cx)))
        .on_action(cx.listener(|s, _: &SubmitMeaning, _, cx| s.submit_meaning(cx)))
        .on_action(cx.listener(|s, _: &FitScatter, w, cx| s.vector_action(Command::Fit, w, cx)))
        .on_action(cx.listener(|s, _: &Lasso, w, cx| s.vector_action(Command::Lasso, w, cx)))
        .on_action(cx.listener(|s, _: &ShowGraph, w, cx| s.vector_action(Command::Graph, w, cx)))
        .on_action(cx.listener(|s, _: &ShowTable, w, cx| s.vector_action(Command::Table, w, cx)))
        .on_action(
            cx.listener(|s, _: &SelectNeighbours, w, cx| {
                s.vector_action(Command::Neighbours, w, cx)
            }),
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Property,
    Colour,
}

#[derive(Clone, Copy)]
enum Command {
    Fit,
    Lasso,
    Select,
    Graph,
    Table,
    Neighbours,
    NeighboursGraph,
}

#[derive(Clone, PartialEq)]
struct Request {
    key: ProfileKey,
    property: Property,
    colour: Option<String>,
    filter: Filter,
}

#[derive(Default)]
struct Neighbours {
    job: Option<Job>,
    request: Option<SimilarRequest>,
    error: Option<String>,
    hits: Vec<SimilarHit>,
}

#[derive(Default)]
struct Selection {
    ids: Vec<i64>,
    /// Only Select neighbours carries a ranked table through to Query.
    ranked: Option<Ranked>,
}

struct Ranked {
    selection: scatter::RankedSelection,
    graph_focus: FocusHandle,
}

impl Neighbours {
    fn is_meaning_search(&self) -> bool {
        self.request
            .as_ref()
            .is_some_and(|request| request.search.source == SimilarSource::Meaning)
    }

    fn selection(
        &self,
        shell: &Shell,
        id: DatabaseId,
        graph_focus: FocusHandle,
    ) -> Option<Selection> {
        use crate::shell::inspector;
        let search = &self.request.as_ref()?.search;
        if self.hits.is_empty() {
            return None;
        }
        let source = match search.source {
            SimilarSource::Node(node) => inspector::selected_vector_node(shell, id)
                .filter(|n| n.id == node)
                .map(inspector::caption)
                .map_or_else(
                    || format!("Node #{node}"),
                    |name| format!("{name} (#{node})"),
                ),
            SimilarSource::Meaning => "Search by meaning".to_owned(),
        };
        let caption = format!("{source} · {} · rebounded cosine", search.index);
        Some(Selection {
            ids: self.hits.iter().map(|h| h.node.id).collect(),
            ranked: Some(Ranked {
                selection: scatter::ranked_neighbours(&self.hits, search.clone(), caption),
                graph_focus,
            }),
        })
    }
}

#[derive(Default)]
pub(super) struct Vectors {
    picker: Option<Picker>,
    property: Option<Property>,
    colour: Option<String>,
    request: Option<Request>,
    progress: Option<Arc<Mutex<Progress>>>,
    work: Option<Job>,
    plot: Option<Arc<Plot>>,
    error: Option<String>,
    surface: canvas::Surface,
    selection: Selection,
    mirrored: SelectedElements,
    neighbours: Neighbours,
    meaning: Option<meaning::Panel>,
}

impl Vectors {
    pub(super) fn settled(&self) -> bool {
        self.request.is_some()
            && self.work.is_none()
            && self.neighbours.job.is_none()
            && self.meaning.as_ref().is_none_or(|p| p.job.is_none())
    }

    pub(super) fn choice(&self) -> Option<relatitor_core::explore::frame::LensChoice> {
        Some(relatitor_core::explore::frame::LensChoice::Vectors {
            projection: self.plot.as_ref()?.projection.clone(),
            colour: self.colour.clone(),
        })
    }

    fn index(&self, shell: &Shell, id: DatabaseId) -> Option<VectorIndexChoice> {
        Self::index_for(self.property.as_ref()?, shell, id)
    }

    fn index_for(property: &Property, shell: &Shell, id: DatabaseId) -> Option<VectorIndexChoice> {
        let CatalogState::Loaded(catalog) = shell.workspace().get(id)?.catalog() else {
            return None;
        };
        similar::vector_indexes_for(catalog, std::slice::from_ref(&property.label))
            .into_iter()
            .find(|choice| choice.property == property.name)
    }
}

fn request(shell: &Shell, id: DatabaseId) -> Option<Request> {
    let tab = shell.explore.get(id)?;
    let key = tab.key?;
    let db = shell.workspace().get(id)?;
    let frame = &db.explore().frame;
    if frame.lens != Lens::Vectors {
        return None;
    }
    let profile = db.explore().profile(&key)?;
    let properties = scatter::properties(profile);
    let label = frame.filter().map(|f| f.label.as_str());
    let property = tab
        .vectors
        .property
        .as_ref()
        .filter(|p| properties.contains(p) && Some(p.label.as_str()) == label)
        .or_else(|| properties.iter().find(|p| Some(p.label.as_str()) == label))
        .or_else(|| properties.first())?
        .clone();
    // Reuse an explicit choice, including Label, while the projected
    // label is unchanged. A new label gets its own sampled default.
    let colour = if tab
        .vectors
        .request
        .as_ref()
        .is_some_and(|r| r.property.label == property.label)
    {
        tab.vectors.colour.clone()
    } else {
        scatter::default_colour(profile, &property.label)
    };
    let filter = frame
        .filter()
        .filter(|f| f.label == property.label)
        .cloned()
        .unwrap_or_else(|| Filter::label(&property.label));
    Some(Request {
        key,
        property,
        colour,
        filter,
    })
}

pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(request) = request(shell, id) else {
        return;
    };
    if shell
        .explore_frame(id)
        .and_then(|f| f.filter())
        .is_none_or(|f| f.label != request.property.label)
    {
        shell.set_explore_label(id, &request.property.label, cx);
    }
    let Some(view) = shell.vector_view(id) else {
        return;
    };
    if view.request.as_ref() == Some(&request) {
        // Another lens or tab can change the shared selection while this
        // plot is hidden. Mirror its visible nodes without starting a search.
        if let Some(plot) = &view.plot
            && let Some(db) = shell.workspace().get(id)
            && db.selected_elements() != &view.mirrored
        {
            let selected = db.selected_elements().clone();
            let visible: std::collections::HashSet<_> =
                plot.dots.iter().map(|d| d.point.id).collect();
            let ids = selected
                .items()
                .iter()
                .filter_map(|item| match item {
                    Selected::Node(id) => id.parse::<i64>().ok().filter(|id| visible.contains(id)),
                    _ => None,
                })
                .collect();
            if let Some(view) = shell.vector_view_mut(id) {
                if let Some(panel) = &mut view.meaning {
                    panel.stop_embedding();
                }
                view.selection = Selection { ids, ranked: None };
                view.mirrored = selected;
                view.neighbours = Neighbours::default();
                cx.notify();
            }
        }
        return;
    }
    let Some(view) = shell.vector_view_mut(id) else {
        return;
    };
    // A colour change keeps the projection, camera and selection.
    if !view.request.as_ref().is_some_and(|old| {
        old.property == request.property && old.filter == request.filter && old.key == request.key
    }) {
        *view = Vectors::default();
    }
    view.error = None;
    view.property = Some(request.property.clone());
    view.colour = request.colour.clone();
    view.request = Some(request.clone());
    load(shell, id, request, cx);
}

fn load(shell: &mut Shell, id: DatabaseId, request: Request, cx: &mut Context<Shell>) {
    let Some(db) = shell.workspace().get(id) else {
        return;
    };
    let Some(session) = db.session() else {
        return;
    };
    let options = RunOptions::for_profile(&shell.default_guardrails());
    let mut status = None;
    let job = if let Some(projection) = db.explore().projection(&request.key, &request.property) {
        let pending = scatter::read(
            session,
            projection.clone(),
            request.filter.clone(),
            request.colour.clone(),
            options,
        );
        Job::start(pending, cx, move |s, outcome, _| {
            let Some(view) = s
                .vector_view_mut(id)
                .filter(|v| v.request.as_ref() == Some(&request))
            else {
                return;
            };
            view.work = None;
            match outcome {
                Ok(plot) => view.plot = Some(Arc::new(plot)),
                Err(error) => view.error = Some(error.to_string()),
            }
        })
    } else {
        let progress = Arc::new(Mutex::new(Progress::Reading { examined: 0 }));
        status = Some(progress.clone());
        let pending = projection::project(session, request.property.clone(), options, move |p| {
            if let Ok(mut current) = progress.lock() {
                *current = p;
            }
        });
        Job::start(pending, cx, move |s, outcome, cx| {
            let Some(view) = s
                .vector_view_mut(id)
                .filter(|v| v.request.as_ref() == Some(&request))
            else {
                return;
            };
            view.work = None;
            view.progress = None;
            match outcome {
                Ok(projection) => {
                    if let Some(db) = s.route.workspace_mut().get_mut(id)
                        && db
                            .explore_mut()
                            .keep_projection(request.key, Arc::new(projection))
                    {
                        load(s, id, request, cx);
                    }
                }
                Err(error) => view.error = Some(error.to_string()),
            }
        })
    };
    if let Some(view) = shell.vector_view_mut(id) {
        view.work = Some(job);
        view.progress = status;
    }
    cx.notify();
}

impl Shell {
    fn vector_view(&self, id: DatabaseId) -> Option<&Vectors> {
        self.explore.get(id).map(|tab| &tab.vectors)
    }
    fn vector_view_mut(&mut self, id: DatabaseId) -> Option<&mut Vectors> {
        self.explore.get_mut(id).map(|tab| &mut tab.vectors)
    }

    fn select_vectors(
        &mut self,
        id: DatabaseId,
        ids: Vec<i64>,
        find: bool,
        cx: &mut Context<Self>,
    ) {
        let request = if find
            && let [node] = ids.as_slice()
            && let Some(choice) = self.vector_view(id).and_then(|v| v.index(self, id))
        {
            Some(similar::similar_request(
                *node,
                &choice,
                similar::DEFAULT_NEIGHBOURS,
            ))
        } else {
            None
        };
        self.set_vector_selection(id, Selection { ids, ranked: None });
        if let Some(request) = request {
            self.search_vectors(id, request, cx);
        }
        cx.notify();
    }

    fn set_vector_selection(&mut self, id: DatabaseId, selection: Selection) {
        let Some(db) = self.route.workspace_mut().get_mut(id) else {
            return;
        };
        db.select_many(SelectedElements::from_items(
            selection
                .ids
                .iter()
                .map(|id| Selected::Node(id.to_string().into())),
        ));
        let mirrored = db.selected_elements().clone();
        if let Some(v) = self.vector_view_mut(id) {
            if let Some(panel) = &mut v.meaning {
                panel.stop_embedding();
            }
            v.mirrored = mirrored;
            v.selection = selection;
            v.neighbours = Neighbours::default();
        }
    }

    fn search_vectors(&mut self, id: DatabaseId, request: SimilarRequest, cx: &mut Context<Self>) {
        let Some(session) = self.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let pending = similar::find_similar(session, &request, RunOptions::background());
        let job = Job::start(pending, cx, move |s, outcome, _| {
            let Some(v) = s.vector_view_mut(id) else {
                return;
            };
            v.neighbours.job = None;
            match outcome {
                Ok(hits) => v.neighbours.hits = hits,
                Err(error) => v.neighbours.error = Some(error.to_string()),
            }
        });
        if let Some(v) = self.vector_view_mut(id) {
            v.neighbours = Neighbours {
                request: Some(request),
                job: Some(job),
                ..Default::default()
            };
        }
    }

    fn active_vectors(&self) -> Option<DatabaseId> {
        self.workspace()
            .active()
            .filter(|db| {
                db.tab() == DatabaseTab::Explore && db.explore().frame.lens == Lens::Vectors
            })
            .map(|db| db.id())
    }

    fn vector_action(&mut self, cmd: Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.active_vectors() else {
            return;
        };
        let Some(v) = self.vector_view_mut(id) else {
            return;
        };
        match cmd {
            Command::Fit => v.surface.fit(),
            Command::Lasso => v.surface.lasso = true,
            Command::Select => v.surface.lasso = false,
            Command::Neighbours => {
                // The inspector button disappears. Move focus to the first
                // selection action so Tab reaches Show as table.
                let focus = cx.focus_handle();
                if let Some(selection) = self
                    .vector_view(id)
                    .and_then(|v| v.neighbours.selection(self, id, focus.clone()))
                {
                    self.set_vector_selection(id, selection);
                    window.focus(&focus, cx);
                }
            }
            Command::Graph | Command::Table | Command::NeighboursGraph => {
                let mut ids = v.selection.ids.clone();
                if matches!(cmd, Command::NeighboursGraph) {
                    ids.extend(v.neighbours.hits.iter().map(|h| h.node.id));
                }
                let ranked = match (cmd, &v.selection.ranked) {
                    (Command::Table, Some(ranked)) => Some(ranked.selection.clone()),
                    _ => None,
                };
                if ids.is_empty() || self.query.get(id).is_some_and(|tab| tab.is_busy(cx)) {
                    return;
                }
                if let Some(ranked) = ranked {
                    self.run_ranked_query(id, ranked, cx);
                } else {
                    let statement = if matches!(cmd, Command::Table) {
                        scatter::SHOW_TABLE
                    } else {
                        scatter::SHOW_NODES
                    };
                    self.open_in_query(id, statement.into(), scatter::selected_nodes(&ids), cx);
                    self.run_query(id, RunKind::Run, cx);
                }
            }
        }
        cx.notify();
    }
}
