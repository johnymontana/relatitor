//! Lines between places on the Map lens (issue #51, ADR-0024;
//! `docs/design/screens.md`, "I. Map lens"; `docs/design/basemap.md`, "Data
//! on the map").
//!
//! - The Lines pill in the lens bar lists the paths the schema has from the
//!   map's label to a label with points ([`candidate_paths`]): direct
//!   relationships, and paths through up to two intermediate labels. The
//!   schema's patterns are read once per snapshot, on the lens's own runner.
//! - Picking a path runs the core's bounded statement ([`lines_statement`]),
//!   from the places the lens drew that pass the shared filter, with the
//!   session's safe mode and the default timeout (ADR-0048). The UI builds no
//!   Cypher.
//! - Each pair is one curved line, bending to the right of its direction, so
//!   direction reads without arrowheads; its width follows how many paths
//!   join the two places. Lines are in the first label colour, under the
//!   dots; the start and end of each line are marked in the first and second
//!   label colours (ADR-0024; provisional against the design review's
//!   item 38, issue #324).
//! - Hover on a line shows both places and the count; a click reads the paths
//!   behind it, listed in the side panel.
//! - The cap on pairs ([`LINE_PAIR_LIMIT`]) is stated in words when it
//!   applies, never as protection.
//!
//! Re-run rule (shared by the lenses): the lines run again when the places,
//! the path or the snapshot change.

use std::time::SystemTime;

use gpui::{AnyElement, AppContext as _, Context, Entity, Subscription, div, prelude::*, px};
use relatitor_core::catalog::{SchemaPattern, load_schema_patterns};
use relatitor_core::explore::filter::CompiledFilter;
use relatitor_core::explore::lines::{
    ARC_SEGMENTS, CandidatePath, LINE_PAIR_LIMIT, LinePairs, MAX_STEPS, PATHS_SHOWN, Pair,
    arc_points, candidate_paths, line_width, lines_statement, load_pairs, load_paths, pairs_words,
    paths_statement, paths_words, point_labels,
};
use relatitor_core::explore::map::point_properties;
use relatitor_core::inspect::parse_element_id;
use relatitor_core::session::SessionError;
use relatitor_core::shell::DatabaseId;

use super::super::state::profile_run_options;
use super::{MapLens, MapPopover, profile, target};
use crate::icons::Icon;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::SMALL;
use crate::ui::list_row::ListRow;
use crate::ui::map::DotRef;
use crate::ui::map::overlay::{ArcLine, OverlayColour, OverlayLayer, OverlayShape};
use crate::ui::pill::Pill;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::section_caption::SectionCaption;

/// The id of the lines' overlay layer, under the dots.
pub const LINES_LAYER: &str = "lines";
/// The ids of the layers that mark where lines start and end, over the dots.
pub const LINE_STARTS_LAYER: &str = "line-starts";
pub const LINE_ENDS_LAYER: &str = "line-ends";

/// What a lines load ended in.
#[derive(Debug, Clone, PartialEq)]
pub enum LinesLoaded {
    Pairs(LinePairs),
    Failed(String),
}

/// The lines of one database's Map lens.
pub struct LinesLens {
    patterns_runner: Entity<QueryRunner<Vec<SchemaPattern>>>,
    /// The schema's patterns, or why they were not read, and the snapshot
    /// they were read for.
    patterns: Option<(SystemTime, Result<Vec<SchemaPattern>, String>)>,
    /// The snapshot the patterns were last asked for.
    patterns_sent: Option<SystemTime>,
    runner: Entity<QueryRunner<LinePairs>>,
    /// The path picked; `None` draws no lines.
    pub(super) chosen: Option<CandidatePath>,
    /// The statement last sent and the snapshot it was sent for.
    last_run: Option<(CompiledFilter, SystemTime)>,
    pub(super) loaded: Option<LinesLoaded>,
    /// Bumped on every change to what the lines draw.
    pub(super) generation: u64,
    /// The index of the pair under the pointer.
    pub(super) hovered: Option<usize>,
    paths_runner: Entity<QueryRunner<Vec<String>>>,
    /// The pair clicked, and the paths behind it once read.
    pub(super) clicked: Option<usize>,
    pub(super) paths: Option<Result<Vec<String>, String>>,
    _subscriptions: Vec<Subscription>,
}

impl LinesLens {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let patterns_runner = cx.new(|_| QueryRunner::<Vec<SchemaPattern>>::new());
        let runner = cx.new(|_| QueryRunner::<LinePairs>::new());
        let paths_runner = cx.new(|_| QueryRunner::<Vec<String>>::new());
        let subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.observe(&paths_runner, |_, _, cx| cx.notify()),
            cx.subscribe(&patterns_runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    patterns_done(shell, id, cx);
                }
            }),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    lines_done(shell, id, cx);
                }
            }),
            cx.subscribe(&paths_runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    paths_done(shell, id, cx);
                }
            }),
        ];
        Self {
            patterns_runner,
            patterns: None,
            patterns_sent: None,
            runner,
            chosen: None,
            last_run: None,
            loaded: None,
            generation: 0,
            hovered: None,
            paths_runner,
            clicked: None,
            paths: None,
            _subscriptions: subscriptions,
        }
    }

    /// The pairs drawn.
    pub(super) fn pairs(&self) -> &[Pair] {
        match (&self.chosen, &self.loaded) {
            (Some(_), Some(LinesLoaded::Pairs(read))) => &read.pairs,
            _ => &[],
        }
    }

    fn busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }

    /// The brush and Lines use the same schema read.
    pub(super) fn patterns(&self) -> Option<&[SchemaPattern]> {
        let (_, result) = self.patterns.as_ref()?;
        Some(result.as_deref().unwrap_or_default())
    }

    /// Forgets the lines drawn, so they are read again.
    fn reset(&mut self) {
        self.last_run = None;
        self.loaded = None;
        self.hovered = None;
        self.clicked = None;
        self.paths = None;
        self.generation += 1;
    }
}

/// What the Lines pill draws.
pub struct LinesPill {
    /// The paths the picker offers; `None` while the schema is read.
    pub candidates: Option<Vec<CandidatePath>>,
    pub chosen: Option<CandidatePath>,
}

impl LinesPill {
    pub(super) fn of(shell: &Shell, id: DatabaseId) -> Self {
        Self {
            candidates: candidates(shell, id),
            chosen: chosen(shell, id),
        }
    }
}

/// The paths the Lines picker offers for `id` now: from the label shown to a
/// label with points, as the schema has them. `None` until the schema's
/// patterns are read; empty when they could not be.
pub(super) fn candidates(shell: &Shell, id: DatabaseId) -> Option<Vec<CandidatePath>> {
    let (filter, _) = target(shell, id)?;
    let profile = profile(shell, id)?;
    let labels = point_labels(&point_properties(&profile));
    let patterns = shell.explore.get(id)?.map.lines.patterns()?;
    Some(candidate_paths(patterns, &labels, &filter.label, MAX_STEPS))
}

/// The path chosen, while it starts at the label shown.
fn chosen(shell: &Shell, id: DatabaseId) -> Option<CandidatePath> {
    let (filter, _) = target(shell, id)?;
    let path = shell.explore.get(id)?.map.lines.chosen.clone()?;
    (path.from == filter.label).then_some(path)
}

/// Before the next frame while the Map lens shows: reads the schema's
/// patterns once per snapshot, and runs the lines again when the places, the
/// path or the snapshot changed.
pub(super) fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    load_patterns(shell, id, cx);
    start_lines(shell, id, cx);
}

fn load_patterns(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let snapshot = session.snapshot_time();
    let Some(lens) = shell.explore.get(id).map(|tab| &tab.map.lines) else {
        return;
    };
    if lens.patterns_sent == Some(snapshot) || lens.patterns_runner.read(cx).is_busy() {
        return;
    }
    let options = profile_run_options(&defaults);
    let runner = lens.patterns_runner.clone();
    let started = runner.update(cx, |r, cx| {
        r.start(cx, || load_schema_patterns(session, options))
    });
    if started.is_ok()
        && let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map.lines)
    {
        lens.patterns_sent = Some(snapshot);
    }
}

fn patterns_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map.lines) else {
        return;
    };
    let (state, result) = lens
        .patterns_runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some(sent) = lens.patterns_sent else {
        return;
    };
    let read = match (state, result) {
        (RunState::Finished { .. }, Some(patterns)) => Ok(patterns),
        (RunState::Failed(err), _) => Err(err.to_string()),
        (RunState::TimedOut { limit }, _) => Err(SessionError::TimedOut { limit }.to_string()),
        _ => {
            lens.patterns_sent = None;
            return;
        }
    };
    lens.patterns = Some((sent, read));
    cx.notify();
}

/// The statement the lines need now, or `None` while there is nothing to
/// draw: no path chosen, or the places not read yet.
fn wanted_statement(shell: &Shell, id: DatabaseId) -> Option<CompiledFilter> {
    let path = chosen(shell, id)?;
    let (filter, property) = target(shell, id)?;
    let lens = &shell.explore.get(id)?.map;
    let points = lens.points()?;
    let to_property = if path.to() == filter.label {
        property.clone()
    } else {
        let profile = profile(shell, id)?;
        point_properties(&profile)
            .into_iter()
            .find(|(label, _)| label == path.to())
            .map(|(_, p)| p)?
    };
    let ids: Vec<i64> = points
        .places
        .iter()
        .filter(|p| p.in_filter)
        .filter_map(|p| parse_element_id(&p.id))
        .collect();
    lines_statement(&path, &property, &to_property, &ids, LINE_PAIR_LIMIT).ok()
}

fn start_lines(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let map_busy = shell.explore.get(id).is_some_and(|tab| tab.map.busy(cx));
    let wanted = wanted_statement(shell, id);
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let snapshot = session.snapshot_time();
    let Some(lens) = shell.explore.get(id).map(|tab| &tab.map.lines) else {
        return;
    };
    let Some(statement) = wanted else {
        if chosen(shell, id).is_none() && lens.loaded.is_some() {
            if let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map.lines) {
                lens.reset();
            }
            super::draw(shell, id, cx);
            cx.notify();
        }
        return;
    };
    // Wait for the places the lines start from.
    if map_busy {
        return;
    }
    let wanted = (statement, snapshot);
    if lens.last_run.as_ref() == Some(&wanted) {
        return;
    }
    let runner = lens.runner.clone();
    if runner.read(cx).is_busy() {
        runner.update(cx, |r, cx| r.stop(cx));
        return;
    }
    let options = profile_run_options(&defaults);
    let job = wanted.0.clone();
    let started = runner.update(cx, |r, cx| {
        r.start(cx, || load_pairs(session, job, LINE_PAIR_LIMIT, options))
    });
    if started.is_err() {
        return;
    }
    if let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map.lines) {
        lens.last_run = Some(wanted);
        lens.hovered = None;
        lens.clicked = None;
        lens.paths = None;
    }
    cx.notify();
}

fn lines_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map.lines) else {
        return;
    };
    let (state, result) = lens
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let loaded = match (state, result) {
        (RunState::Finished { .. }, Some(read)) => LinesLoaded::Pairs(read),
        (RunState::Failed(err), _) => LinesLoaded::Failed(failure_words(&err)),
        (RunState::TimedOut { limit }, _) => {
            LinesLoaded::Failed(failure_words(&SessionError::TimedOut { limit }))
        }
        (RunState::Cancelled, _) => {
            lens.last_run = None;
            cx.notify();
            return;
        }
        _ => return,
    };
    lens.loaded = Some(loaded);
    lens.generation += 1;
    lens.hovered = None;
    super::draw(shell, id, cx);
    cx.notify();
}

fn failure_words(err: &SessionError) -> String {
    format!("The lines were not read: {err}")
}

fn paths_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map.lines) else {
        return;
    };
    let (state, result) = lens
        .paths_runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    lens.paths = match (state, result) {
        (RunState::Finished { .. }, Some(words)) => Some(Ok(words)),
        (RunState::Failed(err), _) => Some(Err(format!("The paths were not read: {err}"))),
        (RunState::TimedOut { limit }, _) => Some(Err(format!(
            "The paths were not read: {}",
            SessionError::TimedOut { limit }
        ))),
        _ => return,
    };
    cx.notify();
}

/// The layers of the lines: the arcs, drawn under the dots, and the markers
/// of their starts and ends, drawn over them. Empty when no lines are drawn.
pub(super) fn layers(lines: &LinesLens) -> (Vec<OverlayLayer>, Vec<OverlayLayer>) {
    let pairs = lines.pairs();
    if pairs.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let most = pairs.iter().map(|p| p.paths).max().unwrap_or(0);
    let arcs = pairs
        .iter()
        .map(|p| ArcLine {
            from: p.from,
            to: p.to,
            width: line_width(p.paths, most),
        })
        .collect();
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for pair in pairs {
        if !starts.contains(&pair.from) {
            starts.push(pair.from);
        }
        if !ends.contains(&pair.to) {
            ends.push(pair.to);
        }
    }
    (
        vec![OverlayLayer::new(
            LINES_LAYER,
            OverlayShape::Arcs(arcs),
            OverlayColour::LabelSlot(0),
        )],
        vec![
            OverlayLayer::new(
                LINE_STARTS_LAYER,
                OverlayShape::Points(starts),
                OverlayColour::LabelSlot(0),
            ),
            OverlayLayer::new(
                LINE_ENDS_LAYER,
                OverlayShape::Points(ends),
                OverlayColour::LabelSlot(1),
            ),
        ],
    )
}

/// The pointer moved onto a line, or off it. Returns whether that changed.
pub(super) fn hover(lens: &mut MapLens, over: Option<&DotRef>) -> bool {
    let line = over
        .filter(|(layer, _)| layer.as_ref() == LINES_LAYER)
        .map(|(_, at)| *at);
    let changed = lens.lines.hovered != line;
    lens.lines.hovered = line;
    changed
}

/// The caption of the place `id` among the places drawn, or its id.
fn caption(lens: &MapLens, id: &str) -> String {
    lens.places()
        .iter()
        .find(|p| p.id == id)
        .map_or_else(|| format!("#{id}"), |p| p.caption.clone())
}

/// "Porto → Coimbra".
fn pair_words(lens: &MapLens, pair: &Pair) -> String {
    format!(
        "{} → {}",
        caption(lens, &pair.from_id),
        caption(lens, &pair.to_id)
    )
}

/// The tooltip of the line under the pointer: both places and the count, at
/// the middle of its curve.
pub(super) fn tooltip(lens: &MapLens, theme: &Theme, cx: &gpui::App) -> Option<AnyElement> {
    let pair = lens.lines.pairs().get(lens.lines.hovered?)?;
    let map = lens.view.read(cx);
    map.bounds()?;
    let ends = map.viewport().path_to_screen(&[pair.from, pair.to]);
    let (from, to) = (ends.first()?, ends.get(1)?);
    let curve = arc_points((from.x, from.y), (to.x, to.y), ARC_SEGMENTS);
    let (x, y) = curve[curve.len() / 2];
    Some(
        div()
            .debug_selector(|| "explore-map-line-tooltip".into())
            .absolute()
            .left(px((x + 10.) as f32))
            .top(px((y - 12.) as f32))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(5.))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.line)
            .flex()
            .flex_col()
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.text)
                    .child(pair_words(lens, pair)),
            )
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child(paths_words(pair.paths)),
            )
            .into_any_element(),
    )
}

/// The Lines pill and its list: "No lines", then every candidate path.
pub(super) fn lines_pill(
    id: DatabaseId,
    model: &LinesPill,
    open: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let text = match &model.chosen {
        Some(path) => format!("Lines: {}", path.words()),
        None => "No lines".to_owned(),
    };
    let mut rows: Vec<AnyElement> = vec![
        ListRow::new("explore-map-lines-none", "No lines")
            .selected(model.chosen.is_none())
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.set_map_lines(id, None, cx);
            }))
            .into_any_element(),
    ];
    match &model.candidates {
        None => rows.push(
            ListRow::new("explore-map-lines-reading", "Reading the schema…")
                .disabled(true)
                .into_any_element(),
        ),
        Some(paths) if paths.is_empty() => rows.push(
            ListRow::new("explore-map-lines-empty", "No path joins these places")
                .disabled(true)
                .into_any_element(),
        ),
        Some(paths) => {
            rows.extend(paths.iter().enumerate().map(|(at, path)| {
                let picked = path.clone();
                ListRow::new(("explore-map-lines", at), path.words())
                    .icon(Icon::Route)
                    .selected(model.chosen.as_ref() == Some(path))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.set_map_lines(id, Some(picked.clone()), cx);
                    }))
                    .into_any_element()
            }));
        }
    }
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "explore-map-lines-pill".into())
        .child(
            Popover::new("explore-map-lines", open)
                .trigger(
                    Pill::new("explore-map-lines-pill", text)
                        .icon(Icon::Route)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.toggle_map_popover(id, MapPopover::Lines, cx)
                        })),
                )
                .content(
                    popover_panel(theme)
                        .id("explore-map-lines-list")
                        .debug_selector(|| "explore-map-lines-list".into())
                        .w(px(360.))
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .child(SectionCaption::new("Lines between places"))
                        .children(rows),
                )
                .on_dismiss(move |_, cx| {
                    entity
                        .update(cx, |shell, cx| shell.close_map_popover(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// The side panel's lines section: the path, how many pairs (or the cap
/// words), and, after a click on a line, the paths behind it.
pub(super) fn panel(lens: &MapLens, theme: &Theme, cx: &gpui::App) -> Option<AnyElement> {
    let lines = &lens.lines;
    let path = lines.chosen.as_ref()?;
    let status = if lines.busy(cx) {
        "Reading the lines…".to_owned()
    } else {
        match &lines.loaded {
            Some(LinesLoaded::Pairs(read)) => pairs_words(read.found, LINE_PAIR_LIMIT),
            Some(LinesLoaded::Failed(words)) => words.clone(),
            None => "Waiting for the places…".to_owned(),
        }
    };
    let failed = matches!(lines.loaded, Some(LinesLoaded::Failed(_))) && !lines.busy(cx);
    let clicked = lines
        .clicked
        .and_then(|at| lines.pairs().get(at))
        .map(|pair| {
            let heading = format!("Paths {}", pair_words(lens, pair));
            let body: Vec<AnyElement> = match &lines.paths {
                None => vec![
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Reading the paths…")
                        .into_any_element(),
                ],
                Some(Err(words)) => vec![
                    SMALL
                        .apply(div())
                        .text_color(theme.danger)
                        .child(words.clone())
                        .into_any_element(),
                ],
                Some(Ok(words)) => {
                    let mut rows: Vec<AnyElement> = words
                        .iter()
                        .map(|w| {
                            SMALL
                                .apply(div())
                                .text_color(theme.text)
                                .child(w.clone())
                                .into_any_element()
                        })
                        .collect();
                    if pair.paths > words.len() as u64 {
                        rows.push(
                            SMALL
                                .apply(div())
                                .text_color(theme.muted)
                                .child(format!(
                                    "The first {} of {}",
                                    words.len(),
                                    paths_words(pair.paths)
                                ))
                                .into_any_element(),
                        );
                    }
                    rows
                }
            };
            div()
                .debug_selector(|| "explore-map-line-paths".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(SectionCaption::new(heading))
                .children(body)
        });
    Some(
        div()
            .debug_selector(|| "explore-map-lines".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(SectionCaption::new("Lines"))
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.text)
                    .child(path.words()),
            )
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-map-lines-count".into())
                    .text_color(if failed { theme.danger } else { theme.muted })
                    .child(status),
            )
            .children(clicked)
            .into_any_element(),
    )
}

/// What the Map lens's lines do, for the pill, the start words and the tests.
impl Shell {
    /// The paths the Lines picker of `id` offers; `None` until the schema is
    /// read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_line_paths(&self, id: DatabaseId) -> Option<Vec<CandidatePath>> {
        candidates(self, id)
    }

    /// Draws lines for `path`, or none.
    pub(crate) fn set_map_lines(
        &mut self,
        id: DatabaseId,
        path: Option<CandidatePath>,
        cx: &mut Context<Self>,
    ) {
        if let Some(lens) = self.explore.get_mut(id).map(|tab| &mut tab.map) {
            if lens.lines.chosen != path {
                lens.lines.chosen = path;
                lens.lines.reset();
            }
            lens.popover = None;
        }
        super::draw(self, id, cx);
        cx.notify();
    }

    /// Draws lines for the `at`-th path the picker offers. Returns it.
    pub(crate) fn choose_map_lines(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Result<CandidatePath, &'static str> {
        let paths = candidates(self, id).ok_or("the schema has not been read yet")?;
        let path = paths
            .get(at)
            .cloned()
            .ok_or("the Lines picker offers fewer paths")?;
        self.set_map_lines(id, Some(path.clone()), cx);
        Ok(path)
    }

    /// Whether the Map lens of `id` has read the schema's patterns.
    pub(crate) fn map_line_paths_read(&self, id: DatabaseId) -> bool {
        candidates(self, id).is_some()
    }

    /// Whether the lines of `id` are read, or failed, and not read again.
    pub(crate) fn map_lines_settled(&self, id: DatabaseId, cx: &gpui::App) -> bool {
        self.explore.get(id).is_some_and(|tab| {
            let lines = &tab.map.lines;
            lines.chosen.is_none()
                || (lines.loaded.is_some() && !lines.busy(cx) && !tab.map.busy(cx))
        })
    }

    /// The pairs the lines of `id` drew.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_line_pairs(&self, id: DatabaseId) -> Vec<Pair> {
        self.explore
            .get(id)
            .map(|tab| tab.map.lines.pairs().to_vec())
            .unwrap_or_default()
    }

    /// The line under the pointer.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_line_hovered(&self, id: DatabaseId) -> Option<usize> {
        self.explore.get(id).and_then(|tab| tab.map.lines.hovered)
    }

    /// The paths behind the line clicked, once read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_line_path_list(&self, id: DatabaseId) -> Option<Result<Vec<String>, String>> {
        self.explore
            .get(id)
            .and_then(|tab| tab.map.lines.paths.clone())
    }

    /// What the lines of `id` say, for the start words: the path and the
    /// pairs, or the cap words.
    pub(crate) fn map_lines_summary(&self, id: DatabaseId) -> Option<String> {
        let lines = &self.explore.get(id)?.map.lines;
        let path = lines.chosen.as_ref()?;
        Some(match lines.loaded.as_ref()? {
            LinesLoaded::Pairs(read) => format!(
                "{}: {}",
                path.words(),
                pairs_words(read.found, LINE_PAIR_LIMIT)
            ),
            LinesLoaded::Failed(why) => format!("{}: {why}", path.words()),
        })
    }

    /// Reads the paths behind the `at`-th line, as a click on it does, for
    /// the side panel.
    pub(crate) fn click_map_line(&mut self, id: DatabaseId, at: usize, cx: &mut Context<Self>) {
        let defaults = self.default_guardrails();
        let Some(tab) = self.explore.get(id) else {
            return;
        };
        let lines = &tab.map.lines;
        let (Some(path), Some(pair)) = (lines.chosen.clone(), lines.pairs().get(at).cloned())
        else {
            return;
        };
        let (Some(from), Some(to)) = (
            parse_element_id(&pair.from_id),
            parse_element_id(&pair.to_id),
        ) else {
            return;
        };
        let Ok(statement) = paths_statement(&path, from, to, PATHS_SHOWN) else {
            return;
        };
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let options = profile_run_options(&defaults);
        let runner = lines.paths_runner.clone();
        if runner.read(cx).is_busy() {
            runner.update(cx, |r, cx| r.stop(cx));
        }
        let started = runner.update(cx, |r, cx| {
            r.start(cx, || load_paths(session, statement, options))
        });
        if started.is_ok()
            && let Some(lines) = self.explore.get_mut(id).map(|tab| &mut tab.map.lines)
        {
            lines.clicked = Some(at);
            lines.paths = None;
        }
        cx.notify();
    }
}
