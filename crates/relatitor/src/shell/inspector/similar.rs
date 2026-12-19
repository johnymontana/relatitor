//! Find similar in the inspector (issue #52): a node's nearest neighbours
//! through a vector index on one of its labels (ADR-0019, ADR-0027).
//!
//! The Find similar button opens this section under the node's actions and
//! runs the search at once with the first index and [`DEFAULT_NEIGHBOURS`].
//! The section has the index picker when there are several, a stepper for
//! how many neighbours, Run and Stop, a progress line with the elapsed time
//! while it runs (the index is an exact scan), a warning when the node's
//! vector is all zero or sparse, the hits with their caption, stripe and
//! score, the line that says what a score means, Show as graph, Select all,
//! Compare (two hits picked in the list, drawn as overlaid profiles), and the
//! statement that ran with its parameters and Copy.
//!
//! The statement and its parameters come from the core
//! (`relatitor_core::inspect::similar`); this module builds no Cypher.
//!
//! The state is per database and belongs to one node: it is dropped when the
//! inspector shows another element, when the session changes (a switch to
//! live or back), and when the database closes. Dropping it drops its runner,
//! which stops a search still running.

use std::collections::HashMap;
use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Div, ElementId, Entity, SharedString,
    Subscription, div, prelude::*, px,
};
use relatitor_core::inspect::parse_element_id;
use relatitor_core::inspect::similar::{
    self, DEFAULT_NEIGHBOURS, MAX_NEIGHBOURS, SCORE_SCALE_NOTE, SimilarHit, SimilarRequest,
    VectorIndexChoice, VectorWarning,
};
use relatitor_core::result::{self, group_thousands};
use relatitor_core::session::{RunOptions, SessionKind};
use relatitor_core::shell::{
    DatabaseId, OpenDatabase, RightPanel, Scope, Selected, SelectedElements,
};
use relatitor_core::vectors::VectorData;

use super::note;
use super::state::Details;
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::{Shell, StatusMessage};
use crate::theme::Theme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::pill::PillTone;
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::tooltip::Tooltip;
use crate::ui::value_view::vector::{Picture, VectorProfile, VectorStripe};

/// The width of a hit's stripe.
const HIT_STRIPE_WIDTH: f32 = 96.;

/// The session a state was made for: when it loaded the store and how it
/// holds it.
type SessionKey = (SystemTime, SessionKind);

/// Find similar of every open database, by id.
#[derive(Default)]
pub struct SimilarStates {
    by_database: HashMap<DatabaseId, SimilarState>,
}

impl SimilarStates {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&SimilarState> {
        self.by_database.get(&id)
    }

    /// Forgets Find similar of `id`. Dropping its runner stops a search.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }
}

/// Find similar for one node.
pub struct SimilarState {
    /// The element id of the node it was made for.
    pub node: i64,
    session_for: Option<SessionKey>,
    /// The vector indexes on the node's labels, by name.
    pub choices: Vec<VectorIndexChoice>,
    /// Which of `choices` the next search uses.
    pub chosen: usize,
    /// How many neighbours the next search asks for.
    pub count: usize,
    pub runner: Entity<QueryRunner<Vec<SimilarHit>>>,
    /// The search that ran last, or runs.
    pub request: Option<SimilarRequest>,
    /// The hits of the last search that finished. Empty until one has.
    pub hits: Vec<SimilarHit>,
    /// Their captions, in order.
    pub captions: Vec<String>,
    /// The hits picked for Compare, by index, at most two, in the order
    /// picked.
    pub compare: Vec<usize>,
    _subscriptions: Vec<Subscription>,
}

impl SimilarState {
    /// The index the next search uses.
    pub fn choice(&self) -> Option<&VectorIndexChoice> {
        self.choices.get(self.chosen)
    }

    pub fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// Picks hit `at` for Compare, or unpicks it. A third pick replaces the
    /// first.
    pub fn toggle_compare(&mut self, at: usize) {
        if at >= self.hits.len() {
            return;
        }
        if let Some(i) = self.compare.iter().position(|&c| c == at) {
            self.compare.remove(i);
        } else {
            self.compare.push(at);
            if self.compare.len() > 2 {
                self.compare.remove(0);
            }
        }
    }
}

/// The vector indexes database `db` has on `labels`, from its catalog. None
/// while it has no catalog.
pub fn choices_for(db: &OpenDatabase, labels: &[String]) -> Option<Vec<VectorIndexChoice>> {
    let catalog = db.catalog().catalog()?;
    Some(similar::vector_indexes_for(catalog, labels))
}

/// Why the Find similar button is off, or None when it is on.
pub fn disabled_reason(choices: Option<&[VectorIndexChoice]>) -> Option<&'static str> {
    match choices {
        None => Some("Looking for vector indexes in the catalog…"),
        Some([]) => Some("No vector index covers this node's labels"),
        Some(_) => None,
    }
}

/// How a status line looks: an icon and a status colour, always with words
/// (ADR-0016).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineTone {
    Muted,
    Warn,
    Danger,
}

/// The line under the controls for a search in `state` that found `hits`:
/// what it is doing or how it ended. None while nothing has run, and for a
/// search that found neighbours (the list says it).
pub fn run_line(state: &RunState, hits: usize) -> Option<(Icon, LineTone, String)> {
    match state {
        RunState::Idle | RunState::Running { .. } | RunState::Stopping { .. } => None,
        RunState::Finished { .. } if hits > 0 => None,
        RunState::Finished { .. } => Some((
            Icon::Info,
            LineTone::Muted,
            "No neighbours found.".to_owned(),
        )),
        RunState::Cancelled => Some((
            Icon::Stop,
            LineTone::Muted,
            "Stopped. No neighbours to show.".to_owned(),
        )),
        RunState::TimedOut { limit } => Some((
            Icon::Warning,
            LineTone::Warn,
            format!(
                "The search stopped after {} s, the timeout.",
                limit.as_secs()
            ),
        )),
        RunState::Failed(err) => Some((
            Icon::Error,
            LineTone::Danger,
            format!("The search failed: {err}"),
        )),
    }
}

/// The words of the progress line while a search runs for `seconds`.
pub fn progress_text(stopping: bool, seconds: f64) -> String {
    if stopping {
        format!("Stopping… {seconds:.1} s")
    } else {
        format!("Searching… {seconds:.1} s · an exact scan of every indexed vector")
    }
}

/// The words of a hit's tag in the list when it is picked for Compare.
pub fn compare_tag(compare: &[usize], at: usize) -> Option<&'static str> {
    match compare.iter().position(|&c| c == at) {
        Some(0) => Some("A"),
        Some(_) => Some("B"),
        None => None,
    }
}

fn session_key(shell: &Shell, id: DatabaseId) -> Option<SessionKey> {
    let session = shell.route.workspace().get(id)?.session()?;
    Some((session.snapshot_time(), session.kind()))
}

/// The node database `db` shows in its inspector, when one node alone is
/// selected.
fn single_node(db: &OpenDatabase) -> Option<i64> {
    let elements = db.selected_elements();
    if elements.is_many() {
        return None;
    }
    match elements.first() {
        Some(Selected::Node(key)) => parse_element_id(key),
        _ => None,
    }
}

/// Before the shell is drawn: drops Find similar of a database whose
/// inspector shows another element or whose session changed, and has the
/// catalog read when the inspector shows a node, for the button.
pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    let ids: Vec<DatabaseId> = shell.similar.by_database.keys().copied().collect();
    for id in ids {
        let session = session_key(shell, id);
        let keep = shell.similar.by_database.get(&id).is_some_and(|state| {
            state.session_for == session
                && shell
                    .route
                    .workspace()
                    .get(id)
                    .and_then(single_node)
                    .is_some_and(|node| node == state.node)
        });
        if !keep {
            shell.similar.by_database.remove(&id);
        }
    }
    if shell.route.scope() != Scope::Database
        || shell.route.panels(&shell.layout).right != Some(RightPanel::Inspector)
    {
        return;
    }
    let Some(id) = shell
        .route
        .workspace()
        .active()
        .filter(|db| single_node(db).is_some() && db.session().is_some())
        .map(|db| db.id())
    else {
        return;
    };
    crate::shell::tabs::ensure_catalog(shell, id, cx);
}

impl Shell {
    /// Find similar for node `node` of database `id`: opens the section and
    /// runs the search with what it has chosen (at first the first index and
    /// [`DEFAULT_NEIGHBOURS`]). Does nothing when no vector index covers the
    /// node's labels, or the node is not the one the inspector shows.
    pub(super) fn find_similar(&mut self, id: DatabaseId, node: i64, cx: &mut Context<Self>) {
        let Some(db) = self.route.workspace().get(id) else {
            return;
        };
        if single_node(db) != Some(node) {
            return;
        }
        let fresh = self
            .similar
            .by_database
            .get(&id)
            .is_none_or(|state| state.node != node);
        if fresh {
            let labels = self
                .inspector
                .get(id)
                .and_then(|state| match state.details() {
                    Details::Node(details) => Some(details.node.labels.clone()),
                    Details::Loading { node: Some(n), .. } => Some(n.labels.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            let Some(choices) = choices_for(db, &labels).filter(|c| !c.is_empty()) else {
                return;
            };
            let runner = cx.new(|_| QueryRunner::<Vec<SimilarHit>>::new());
            let subscriptions = vec![
                cx.observe(&runner, |_, _, cx| cx.notify()),
                cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                    if *event == RunEvent::Done {
                        shell.similar_done(id, cx);
                    }
                }),
            ];
            let session_for = session_key(self, id);
            self.similar.by_database.insert(
                id,
                SimilarState {
                    node,
                    session_for,
                    choices,
                    chosen: 0,
                    count: DEFAULT_NEIGHBOURS,
                    runner,
                    request: None,
                    hits: Vec::new(),
                    captions: Vec::new(),
                    compare: Vec::new(),
                    _subscriptions: subscriptions,
                },
            );
        }
        self.similar_run(id, cx);
    }

    /// Find similar for the node the inspector of the database showing
    /// shows: the `inspector.find_similar` action.
    pub(in crate::shell) fn find_similar_selected(&mut self, cx: &mut Context<Self>) {
        let Some((id, node)) = self
            .route
            .workspace()
            .active()
            .and_then(|db| single_node(db).map(|node| (db.id(), node)))
        else {
            return;
        };
        self.find_similar(id, node, cx);
    }

    /// Runs the search with the chosen index and count, unless one runs.
    pub(super) fn similar_run(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(state) = self.similar.by_database.get_mut(&id) else {
            return;
        };
        let Some(choice) = state.choice() else {
            return;
        };
        let request = similar::similar_request(state.node, choice, state.count);
        // A background read: the default timeout and the session's safe
        // mode, so the store is never opened again (ADR-0048).
        let options = RunOptions::background();
        let to_run = request.clone();
        let started = state.runner.update(cx, |runner, cx| {
            runner.start(cx, || similar::find_similar(session, &to_run, options))
        });
        if started.is_ok() {
            state.request = Some(request);
            state.hits.clear();
            state.captions.clear();
            state.compare.clear();
        }
        cx.notify();
    }

    /// Stops the search that runs.
    pub(super) fn similar_stop(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(state) = self.similar.by_database.get(&id) {
            state.runner.update(cx, |runner, cx| runner.stop(cx));
        }
    }

    /// Closes the section, stopping a search that runs.
    pub(super) fn similar_close(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        self.similar.drop_for(id);
        cx.notify();
    }

    fn similar_done(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(state) = self.similar.by_database.get_mut(&id) else {
            return;
        };
        let hits = state.runner.update(cx, |runner, _| runner.take_result());
        if let Some(hits) = hits {
            state.captions = similar::hit_captions(&hits);
            state.hits = hits;
        }
        cx.notify();
    }

    /// Asks for more neighbours (`up`) or fewer next time.
    pub(super) fn similar_step(&mut self, id: DatabaseId, up: bool, cx: &mut Context<Self>) {
        if let Some(state) = self.similar.by_database.get_mut(&id) {
            state.count = similar::step_count(state.count, up);
            cx.notify();
        }
    }

    /// Chooses index `at` for the next search.
    pub(super) fn similar_choose(&mut self, id: DatabaseId, at: usize, cx: &mut Context<Self>) {
        if let Some(state) = self.similar.by_database.get_mut(&id)
            && at < state.choices.len()
        {
            state.chosen = at;
            cx.notify();
        }
    }

    pub(super) fn similar_toggle_compare(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.similar.by_database.get_mut(&id) {
            state.toggle_compare(at);
            cx.notify();
        }
    }

    /// The node the search ran for, as the inspector has it, and the hits.
    fn similar_nodes(&self, id: DatabaseId) -> Vec<result::Node> {
        let Some(state) = self.similar.by_database.get(&id) else {
            return Vec::new();
        };
        let source = self
            .inspector
            .get(id)
            .and_then(|inspector| match inspector.details() {
                Details::Node(details) => Some(details.node.clone()),
                Details::Loading { node: Some(n), .. } => Some(n.clone()),
                _ => None,
            })
            .filter(|node| node.id == state.node);
        source
            .into_iter()
            .chain(state.hits.iter().map(|hit| hit.node.clone()))
            .collect()
    }

    /// Show as graph: adds the node and its hits to the Query graph.
    pub(super) fn similar_show_graph(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let nodes = self.similar_nodes(id);
        if nodes.is_empty() {
            return;
        }
        self.add_to_query_graph(id, &nodes, &[], cx);
        cx.notify();
    }

    /// Select all: adds the hits to the Query graph and selects them. The
    /// inspector then lists them, and this section, which belongs to the one
    /// node, closes.
    pub(super) fn similar_select_all(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(state) = self.similar.by_database.get(&id) else {
            return;
        };
        if state.hits.is_empty() {
            return;
        }
        let hits: Vec<result::Node> = state.hits.iter().map(|hit| hit.node.clone()).collect();
        self.add_to_query_graph(id, &hits, &[], cx);
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select_many(SelectedElements::from_items(
                hits.iter()
                    .map(|node| Selected::Node(node.id.to_string().into())),
            ));
        }
        crate::shell::tabs::query::views::graph::sync_selection(self, id, cx);
        cx.notify();
    }

    /// Copies the statement that ran.
    pub(super) fn similar_copy_statement(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(request) = self
            .similar
            .by_database
            .get(&id)
            .and_then(|state| state.request.as_ref())
        else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(request.statement.to_owned()));
        let message = StatusMessage {
            text: "Copied the Find similar statement".into(),
            icon: Icon::Copy,
            tone: PillTone::Neutral,
        };
        self.update_status_bar(cx, |bar| bar.set_global_message(Some(message)));
    }
}

fn tone_colour(tone: LineTone, theme: &Theme) -> gpui::Rgba {
    match tone {
        LineTone::Muted => theme.muted,
        LineTone::Warn => theme.warn,
        LineTone::Danger => theme.danger,
    }
}

/// A line with an icon and words in a status colour.
fn status_line(
    selector: &'static str,
    glyph: Icon,
    tone: LineTone,
    text: String,
    theme: &Theme,
) -> Div {
    div()
        .debug_selector(move || selector.into())
        .flex()
        .items_start()
        .gap(px(6.))
        .px(px(12.))
        .text_color(tone_colour(tone, theme))
        .child(
            div()
                .flex_none()
                .pt(px(1.))
                .child(icon(glyph).size(px(13.))),
        )
        .child(SMALL.apply(div()).flex_1().min_w_0().child(text))
}

/// A button wrapped so tests and captures can find it.
fn labelled(selector: &'static str, button: Button) -> Div {
    div().debug_selector(move || selector.into()).child(button)
}

/// The Find similar section for `node`, when it is open for that node.
pub fn render(
    shell: &Shell,
    id: DatabaseId,
    node: &result::Node,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let state = shell.similar.get(id).filter(|s| s.node == node.id)?;
    let run = state.runner.read(cx).state().clone();
    let busy = run.is_busy();
    let choice = state.choice()?.clone();
    let warning = similar::vector_warning(node.properties.get(&choice.property));

    let picker: AnyElement = if state.choices.len() > 1 {
        let control = state.choices.iter().fold(
            SegmentedControl::new("similar-index").selected(state.chosen),
            |control, c| control.option(Segment::new(c.index.clone())),
        );
        div()
            .debug_selector(|| "similar-index".into())
            .px(px(12.))
            .child(control.on_select({
                let shell = cx.entity().downgrade();
                move |at, _, cx| {
                    let at = *at;
                    shell
                        .update(cx, |shell, cx| shell.similar_choose(id, at, cx))
                        .ok();
                }
            }))
            .into_any_element()
    } else {
        div().into_any_element()
    };

    let controls = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Neighbours"),
        )
        .child(labelled(
            "similar-fewer",
            Button::new("similar-fewer", "−")
                .disabled(busy || state.count <= similar::NEIGHBOUR_STEPS[0])
                .on_click(cx.listener(move |shell, _, _, cx| shell.similar_step(id, false, cx))),
        ))
        .child(
            MONO.apply(div())
                .debug_selector(|| "similar-count".into())
                .min_w(px(28.))
                .flex()
                .justify_center()
                .text_color(theme.text)
                .child(state.count.to_string()),
        )
        .child(labelled(
            "similar-more",
            Button::new("similar-more", "+")
                .disabled(busy || state.count >= MAX_NEIGHBOURS)
                .on_click(cx.listener(move |shell, _, _, cx| shell.similar_step(id, true, cx))),
        ))
        .child(if busy {
            labelled(
                "similar-stop",
                Button::new("similar-stop", "Stop")
                    .icon(Icon::Stop)
                    .disabled(matches!(run, RunState::Stopping { .. }))
                    .on_click(cx.listener(move |shell, _, _, cx| shell.similar_stop(id, cx))),
            )
        } else {
            labelled(
                "similar-run",
                Button::new("similar-run", "Run")
                    .icon(Icon::Play)
                    .kind(ButtonKind::Primary)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.similar_run(id, cx))),
            )
        });

    let progress = match &run {
        RunState::Running { started } | RunState::Stopping { started } => Some(
            div()
                .debug_selector(|| "similar-progress".into())
                .px(px(12.))
                .child(InlineProgress::new(
                    "similar-progress",
                    progress_text(
                        matches!(run, RunState::Stopping { .. }),
                        started.elapsed().as_secs_f64(),
                    ),
                )),
        ),
        _ => None,
    };

    let ended = run_line(&run, state.hits.len())
        .map(|(glyph, tone, text)| status_line("similar-outcome", glyph, tone, text, theme));

    let warning_row = warning.map(|w| {
        let tone = match w {
            VectorWarning::Sparse => LineTone::Muted,
            VectorWarning::AllZero | VectorWarning::Missing => LineTone::Warn,
        };
        status_line(
            "similar-warning",
            Icon::Warning,
            tone,
            w.text().to_owned(),
            theme,
        )
    });

    let hits = (!state.hits.is_empty()).then(|| hit_list(state, &choice, id, theme, cx));
    let compare = (!state.hits.is_empty()).then(|| compare_view(state, &choice, theme));
    let statement = state
        .request
        .as_ref()
        .map(|request| statement_view(request, id, theme, cx));

    Some(
        div()
            .debug_selector(|| "similar".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .pb(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div().flex_1().child(
                            SectionCaption::new("Find similar").count(state.hits.len() as u64),
                        ),
                    )
                    .child(
                        div()
                            .pr(px(8.))
                            .debug_selector(|| "similar-close".into())
                            .child(
                                Button::icon_only(
                                    "similar-close",
                                    Icon::Close,
                                    "Close Find similar",
                                )
                                .on_click(
                                    cx.listener(move |shell, _, _, cx| shell.similar_close(id, cx)),
                                ),
                            ),
                    ),
            )
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "similar-choice".into())
                    .px(px(12.))
                    .font_family(MONO.face.family())
                    .text_color(theme.muted)
                    .child(choice.title()),
            )
            .child(picker)
            .child(controls)
            .children(warning_row)
            .children(progress)
            .children(ended)
            .children(hits)
            .children(compare)
            .children(statement)
            .into_any_element(),
    )
}

/// The hits: a tag when picked for Compare, the caption, the stripe of the
/// indexed vector, the score. A click picks a hit for Compare. The scale
/// line under them, then Show as graph and Select all.
fn hit_list(
    state: &SimilarState,
    choice: &VectorIndexChoice,
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    let rows: Vec<Div> = state
        .hits
        .iter()
        .enumerate()
        .map(|(at, hit)| {
            let caption = state
                .captions
                .get(at)
                .cloned()
                .unwrap_or_else(|| format!("#{}", hit.node.id));
            let tag = compare_tag(&state.compare, at);
            let stripe = hit
                .node
                .properties
                .get(&choice.property)
                .and_then(VectorData::from_value)
                .map(|data| {
                    VectorStripe::new(
                        ElementId::named_usize("similar-stripe", at),
                        Picture::new(data),
                    )
                });
            let row = div()
                .id(("similar-hit", at))
                .debug_selector(move || format!("similar-hit-{at}"))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .h(px(24.))
                .cursor_pointer()
                .hover(|s| s.bg(theme.raised_2))
                .when(tag.is_some(), |this| this.bg(theme.raised_2))
                .tooltip(Tooltip::text("Pick to compare", None))
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.similar_toggle_compare(id, at, cx)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .w(px(12.))
                        .flex_none()
                        .text_color(theme.accent)
                        .child(tag.unwrap_or("")),
                )
                .child(
                    BODY.apply(div())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(theme.text)
                        .child(caption),
                )
                .child(div().w(px(HIT_STRIPE_WIDTH)).flex_none().children(stripe))
                .child(
                    MONO.apply(div())
                        .debug_selector(move || format!("similar-score-{at}"))
                        .flex_none()
                        .text_color(theme.text)
                        .child(similar::score_text(hit.score)),
                );
            div().child(row)
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .debug_selector(|| "similar-hits".into())
        .children(rows)
        .child(
            SMALL
                .apply(div())
                .debug_selector(|| "similar-scale".into())
                .px(px(12.))
                .pt(px(4.))
                .text_color(theme.muted)
                .child(SCORE_SCALE_NOTE),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .px(px(12.))
                .pt(px(6.))
                .child(labelled(
                    "similar-show-graph",
                    Button::new("similar-show-graph", "Show as graph")
                        .icon(Icon::Graph)
                        .on_click(
                            cx.listener(move |shell, _, _, cx| shell.similar_show_graph(id, cx)),
                        ),
                ))
                .child(labelled(
                    "similar-select-all",
                    Button::new(
                        "similar-select-all",
                        format!("Select all {}", group_thousands(state.hits.len())),
                    )
                    .icon(Icon::Select)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.similar_select_all(id, cx))),
                )),
        )
}

/// Compare: the two hits picked, A drawn as the profile and B overlaid in
/// outline, with their shared non-zero count and similarity; until two are
/// picked, a line that says how.
fn compare_view(state: &SimilarState, choice: &VectorIndexChoice, theme: &Theme) -> Div {
    let heading = SectionCaption::new("Compare");
    let picture = |at: usize| {
        state
            .hits
            .get(at)
            .and_then(|hit| hit.node.properties.get(&choice.property))
            .and_then(VectorData::from_value)
            .map(Picture::new)
    };
    let (Some(&a), Some(&b)) = (state.compare.first(), state.compare.get(1)) else {
        return div().flex().flex_col().child(heading).child(note(
            "Pick two hits in the list to compare their vectors.",
            theme,
        ));
    };
    let (Some(first), Some(second)) = (picture(a), picture(b)) else {
        return div()
            .flex()
            .flex_col()
            .child(heading)
            .child(note("A picked hit has no vector to compare.", theme));
    };
    let name = |at: usize| state.captions.get(at).cloned().unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .debug_selector(|| "similar-compare".into())
        .child(heading)
        .child(
            SMALL
                .apply(div())
                .px(px(12.))
                .text_color(theme.muted)
                .child(SharedString::from(format!(
                    "A, filled: {} · B, outline: {}",
                    name(a),
                    name(b)
                ))),
        )
        .child(
            div()
                .px(px(12.))
                .child(VectorProfile::new("similar-profile", first).overlay(second)),
        )
}

/// The statement that ran, in the mono face, its parameters under it, and
/// Copy.
fn statement_view(
    request: &SimilarRequest,
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .debug_selector(|| "similar-statement".into())
        .child(
            div()
                .flex()
                .items_center()
                .child(div().flex_1().child(SectionCaption::new("Statement")))
                .child(
                    div()
                        .pr(px(8.))
                        .debug_selector(|| "similar-copy-statement".into())
                        .child(
                            Button::icon_only(
                                "similar-copy-statement",
                                Icon::Copy,
                                "Copy the statement",
                            )
                            .on_click(cx.listener(
                                move |shell, _, _, cx| shell.similar_copy_statement(id, cx),
                            )),
                        ),
                ),
        )
        .child(
            SMALL
                .apply(div())
                .px(px(12.))
                .font_family(MONO.face.family())
                .text_color(theme.text)
                .child(request.statement),
        )
        .child(
            SMALL
                .apply(div())
                .px(px(12.))
                .font_family(MONO.face.family())
                .text_color(theme.muted)
                .child(similar::params_text(&request.params)),
        )
}

#[cfg(test)]
mod tests;
