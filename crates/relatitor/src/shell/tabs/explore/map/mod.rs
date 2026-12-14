//! The Map lens (issue #49, ADR-0020, ADR-0024; `docs/design/screens.md`,
//! "I. Map lens"): the filter's label's places on the basemap, as dots.
//!
//! - The lens bar ([`bar`]) picks the point property (from the type profile)
//!   and what sizes the dots (the degree, or a numeric property from the
//!   catalog), says how many places are shown and of how many when the cap
//!   applies, how many points are not on the map, the size legend, and the
//!   basemap's zoom.
//! - The places come from the core ([`relatitor_core::explore::map`]): one
//!   bounded job, run with the session's own safe mode and the default
//!   guardrails' timeout, as the profile is (ADR-0048). Only WGS-84 points are
//!   drawn; a Cartesian point is counted and named in the bar.
//! - Dots are in the label's colour slot (slot 0, the first label colour, when
//!   it has none yet; ADR-0017), sized on a square-root scale. With a filter
//!   that has conditions, dots inside it are at full strength and the others
//!   fade.
//! - Hover shows the caption and the weight; a click selects the node, the
//!   database's one selection, so the inspector fills and the other lenses
//!   follow. The selected node's dot has the selection ring (ADR-0018).
//! - The side panel ([`side_panel`]) shows the compiled statement, the count
//!   in view and the top places.
//! - Search areas (issue #50, ADR-0023): the bar's tools are Select, Box and
//!   Circle, and Clear area. A box or circle drawn on the map, or moved or
//!   resized by its handles, becomes the shared filter's area
//!   ([`relatitor_core::explore::area::area_filter`]) when the button comes
//!   up; the filter compiler writes `point.withinBBox` or `point.distance`,
//!   so every lens honours it. Dots inside are at full strength and the rest
//!   fade, and the side panel shows the count in the area, the time the read
//!   took and which engine predicate ran. The lens draws the shared filter's
//!   area wherever it was set. Clear area and the chip's × remove it.
//!
//! Re-run rule (shared by the lenses): the lens keeps the statements it last
//! ran and the session's snapshot time, and runs again when either differs.
//!
//! The brush (#415) uses the Time lens's month counts and shared date range.

mod bar;
mod brush;
mod lines;
mod side_panel;

use std::time::{Duration, SystemTime};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::basemap::projection::GeoBox;
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::TypeProfile;
use relatitor_core::explore::area::{Shape, area_filter, shape_of};
use relatitor_core::explore::filter::{AreaFilter, CompiledFilter, Filter, PlaceWeight};
use relatitor_core::explore::frame::ChipKind;
use relatitor_core::explore::map::{
    MAP_POINT_LIMIT, MapChoice, MapLensState, MapPoints, MapStatements, Place, dot_radius, fit_box,
    load_points, max_weight, not_mappable_words, point_properties, resolve_property, weight_words,
};
use relatitor_core::graph::LABEL_SLOTS;
use relatitor_core::graph::style::label_slot;
use relatitor_core::session::SessionError;
use relatitor_core::shell::{DatabaseId, Selected};

use super::state::profile_run_options;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::empty_state::EmptyState;
use crate::ui::map::overlay::{Dot, OverlayColour, OverlayLayer, OverlayShape};
use crate::ui::map::{MapEvent, MapTool, MapView};
use crate::ui::progress::InlineProgress;

/// The id of the dots' overlay layer.
pub const PLACES_LAYER: &str = "places";

gpui::actions!(
    explore,
    [
        /// Draw a search box on the Map lens.
        MapDrawBox,
        /// Draw a search circle on the Map lens.
        MapDrawCircle,
        /// Remove the search area of the Explore filter.
        MapClearArea,
    ]
);

/// Registers the Map lens's search actions (issue #50). Listed in
/// `shell::registry::PROVIDERS`. Drawing a box or a circle maps to the engine
/// predicate it compiles to; clearing the area changes only the app's view.
/// None has a shortcut.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    let db = ActionScope::Database;
    r.register(ActionEntry::new::<MapDrawBox>(
        "explore.map_draw_box",
        "Draw a search box on the map",
        db,
        MapsTo::Relate("point.withinBBox"),
    ))?;
    r.register(ActionEntry::new::<MapDrawCircle>(
        "explore.map_draw_circle",
        "Draw a search circle on the map",
        db,
        MapsTo::Relate("point.distance"),
    ))?;
    r.register(ActionEntry::new::<MapClearArea>(
        "explore.map_clear_area",
        "Clear the map's search area",
        db,
        MapsTo::AppOnly,
    ))?;
    Ok(())
}

/// The handlers of the Map lens's actions, added at the shell's root so the
/// palette reaches them from anywhere while a database shows: drawing shows
/// the Map lens with that tool.
pub fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|shell, _: &MapDrawBox, _, cx| {
        shell.draw_on_map(MapTool::Box, cx);
    }))
    .on_action(cx.listener(|shell, _: &MapDrawCircle, _, cx| {
        shell.draw_on_map(MapTool::Circle, cx);
    }))
    .on_action(cx.listener(|shell, _: &MapClearArea, _, cx| {
        if let Some(id) = shell.route.workspace().active_id() {
            shell.clear_map_area(id, cx);
        }
    }))
}

/// What a load ended in, for the lens to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Loaded {
    Points(MapPoints),
    Failed(String),
}

/// Which popover of the lens bar is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapPopover {
    Property,
    Weight,
    Lines,
    Dates,
}

/// The Map lens of one database.
pub struct MapLens {
    pub(super) view: Entity<MapView>,
    pub(super) state: MapLensState,
    runner: Entity<QueryRunner<MapPoints>>,
    /// The statements last sent and the snapshot they were sent for.
    last_run: Option<(MapStatements, SystemTime)>,
    /// What the last load gave.
    pub(super) loaded: Option<Loaded>,
    /// Bumped on every new load, so the overlays are built again.
    generation: u64,
    /// What the overlays were last built from: the load, the selection and
    /// the lines.
    drawn: Option<(u64, Option<String>, u64)>,
    /// The index of the place under the pointer.
    pub(super) hovered: Option<usize>,
    pub(super) popover: Option<MapPopover>,
    brush_drag: Option<brush::Drag>,
    /// How long the last load took.
    pub(super) took: Option<Duration>,
    /// The label's places statement the view was last fitted for: a new area
    /// reads again but keeps the view.
    fitted: Option<CompiledFilter>,
    /// Lines between places (issue #51).
    pub(super) lines: lines::LinesLens,
    _subscriptions: Vec<Subscription>,
}

impl MapLens {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let view = cx.new(MapView::new);
        let runner = cx.new(|_| QueryRunner::<MapPoints>::new());
        let subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    load_done(shell, id, cx);
                }
            }),
            cx.subscribe(&view, move |shell, _, event: &MapEvent, cx| {
                map_event(shell, id, event, cx);
            }),
        ];
        Self {
            view,
            state: MapLensState::default(),
            runner,
            last_run: None,
            loaded: None,
            generation: 0,
            drawn: None,
            hovered: None,
            popover: None,
            brush_drag: None,
            took: None,
            fitted: None,
            lines: lines::LinesLens::new(id, cx),
            _subscriptions: subscriptions,
        }
    }

    /// The places of the last load.
    pub(super) fn places(&self) -> &[Place] {
        match &self.loaded {
            Some(Loaded::Points(points)) => &points.places,
            _ => &[],
        }
    }

    pub(super) fn points(&self) -> Option<&MapPoints> {
        match &self.loaded {
            Some(Loaded::Points(points)) => Some(points),
            _ => None,
        }
    }

    fn busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }
}

/// The type profile of `id`, once it is read for the store as it is now.
fn profile(shell: &Shell, id: DatabaseId) -> Option<std::sync::Arc<TypeProfile>> {
    let key = shell.explore.get(id)?.key?;
    shell
        .route
        .workspace()
        .get(id)?
        .explore()
        .profile(&key)
        .cloned()
}

/// What the lens shows for `id` now: the filter to read (its label is the
/// label shown) and the point property, or `None` while there is nothing to
/// read.
pub(super) fn target(shell: &Shell, id: DatabaseId) -> Option<(Filter, String)> {
    let profile = profile(shell, id)?;
    let points = point_properties(&profile);
    let db = shell.route.workspace().get(id)?;
    let filter = db.explore().frame.filter.as_ref();
    let state = &shell.explore.get(id)?.map.state;
    let (label, property) = resolve_property(&points, filter.map(|f| f.label.as_str()), state)?;
    let filter = match filter {
        Some(filter) if filter.label == label => filter.clone(),
        _ => Filter::label(label),
    };
    Some((filter, property))
}

/// Before the next frame while the Map lens shows: gives the shared filter
/// the label of the first point property when it has none, runs the places
/// again when the statements or the snapshot changed, and builds the dots
/// when the load or the selection changed.
fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some((filter, property)) = target(shell, id) else {
        return;
    };
    // With no label chosen the lens shows the first label with points; the
    // shared filter takes it, so Show Cypher and the other lenses agree.
    let has_label = shell
        .explore_frame(id)
        .is_some_and(|frame| frame.filter.is_some());
    if !has_label {
        shell.set_explore_label(id, &filter.label, cx);
    }
    start_load(shell, id, &filter, &property, cx);
    draw(shell, id, cx);
    // The shared filter's area, wherever it was set.
    let shape = filter.area.as_ref().and_then(shape_of);
    if let Some(lens) = shell.explore.get(id).map(|tab| &tab.map) {
        lens.view.update(cx, |map, cx| map.set_area(shape, cx));
    }
    lines::prepare(shell, id, cx);
    brush::prepare(shell, id, &filter, &property, cx);
}

/// Starts reading the places unless the same statements were last sent for
/// the same snapshot. A load still running for older ones is stopped first;
/// the next frame starts the new one.
fn start_load(
    shell: &mut Shell,
    id: DatabaseId,
    filter: &Filter,
    property: &str,
    cx: &mut Context<Shell>,
) {
    let defaults = shell.default_guardrails();
    let Some(lens) = shell.explore.get(id).map(|tab| &tab.map) else {
        return;
    };
    let statements = match MapStatements::new(filter, property, &lens.state.weight, MAP_POINT_LIMIT)
    {
        Ok(statements) => statements,
        Err(err) => {
            let words = relatitor_core::explore::frame::filter_error_words(&err);
            if let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map)
                && lens.loaded != Some(Loaded::Failed(words.clone()))
            {
                lens.loaded = Some(Loaded::Failed(words));
                lens.last_run = None;
                cx.notify();
            }
            return;
        }
    };
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let snapshot = session.snapshot_time();
    let wanted = (statements, snapshot);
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
        r.start(cx, || load_points(session, job, options))
    });
    if started.is_err() {
        return;
    }
    if let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) {
        lens.last_run = Some(wanted);
    }
    cx.notify();
}

/// A load ended: keep the places, or why they were not read, and fit the
/// view to them.
fn load_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) else {
        return;
    };
    let (state, result) = lens
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let mut took = None;
    let loaded = match (state, result) {
        (RunState::Finished { took: t }, Some(points)) => {
            took = Some(t);
            Loaded::Points(points)
        }
        (RunState::Failed(err), _) => Loaded::Failed(failure_words(&err)),
        (RunState::TimedOut { limit }, _) => {
            Loaded::Failed(failure_words(&SessionError::TimedOut { limit }))
        }
        // Stopped for newer statements: the next frame starts them.
        (RunState::Cancelled, _) => {
            lens.last_run = None;
            cx.notify();
            return;
        }
        _ => return,
    };
    // Fit when the label's places changed, not when only the filter did, so
    // drawing an area keeps the view.
    let base = lens.last_run.as_ref().map(|(s, _)| s.places.clone());
    let refit = base.is_some() && base != lens.fitted;
    let fit = match &loaded {
        Loaded::Points(points) => fit_box(&points.places),
        Loaded::Failed(_) => None,
    };
    if refit && matches!(loaded, Loaded::Points(_)) {
        lens.fitted = base;
    }
    lens.took = took;
    lens.loaded = Some(loaded);
    lens.generation += 1;
    lens.hovered = None;
    let view = lens.view.clone();
    view.update(cx, |map, cx| {
        map.set_fit_box(fit);
        if let Some(fit) = fit.filter(|_| refit) {
            map.fit(fit, cx);
        }
    });
    draw(shell, id, cx);
    cx.notify();
}

fn failure_words(err: &SessionError) -> String {
    format!("The places were not read: {err}")
}

/// The colour slot of the dots: the label's saved slot, or the first label
/// colour while it has none (ADR-0017).
fn dot_slot(shell: &Shell, id: DatabaseId, label: &str) -> u32 {
    let colours = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.label_colours());
    let slot = label_slot(colours, &[label.to_owned()]);
    if slot >= LABEL_SLOTS && colours.is_none_or(|c| c.slot(label).is_none()) {
        0
    } else {
        slot
    }
}

/// The node the database has selected, when it is one.
fn selected_node(shell: &Shell, id: DatabaseId) -> Option<String> {
    match shell.route.workspace().get(id)?.selection()? {
        Selected::Node(node) => Some(node.clone()),
        _ => None,
    }
}

/// The dots of `places`: sized by weight, faded outside the filter, the
/// selected node's with the selection ring.
pub fn dots(places: &[Place], selected: Option<&str>) -> Vec<Dot> {
    let max = max_weight(places);
    places
        .iter()
        .map(|place| Dot {
            at: place.at,
            radius: dot_radius(place.weight, max),
            faded: !place.in_filter,
            selected: selected == Some(place.id.as_str()),
        })
        .collect()
}

/// Builds the dots again when the load or the selection changed.
fn draw(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let selected = selected_node(shell, id);
    let label = target(shell, id).map(|(filter, _)| filter.label);
    let slot = label.as_deref().map_or(0, |l| dot_slot(shell, id, l));
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) else {
        return;
    };
    let now = (lens.generation, selected.clone(), lens.lines.generation);
    if lens.drawn.as_ref() == Some(&now) {
        return;
    }
    lens.drawn = Some(now);
    let (under, over) = lines::layers(&lens.lines);
    let mut layers = under;
    if let Some(Loaded::Points(points)) = &lens.loaded
        && !points.places.is_empty()
    {
        layers.push(OverlayLayer::new(
            PLACES_LAYER,
            OverlayShape::Dots(dots(&points.places, selected.as_deref())),
            OverlayColour::LabelSlot(slot),
        ));
    }
    layers.extend(over);
    lens.view.update(cx, |map, cx| map.set_overlays(layers, cx));
}

/// The map's pointer events: hover shows a tooltip, a click selects.
fn map_event(shell: &mut Shell, id: DatabaseId, event: &MapEvent, cx: &mut Context<Shell>) {
    match event {
        MapEvent::Hover(over) => {
            let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) else {
                return;
            };
            let index_in = |id: &str| {
                over.as_ref()
                    .filter(|(layer, _)| layer.as_ref() == id)
                    .map(|(_, at)| *at)
            };
            lens.hovered = index_in(PLACES_LAYER);
            lens.lines.hovered = index_in(lines::LINES_LAYER);
            // A move to another copy can change the anchor but keep the index.
            cx.notify();
        }
        MapEvent::Click(Some((layer, at))) if layer.as_ref() == PLACES_LAYER => {
            shell.select_map_place(id, *at, cx);
        }
        MapEvent::Click(Some((layer, at))) if layer.as_ref() == lines::LINES_LAYER => {
            shell.click_map_line(id, *at, cx);
        }
        MapEvent::Click(_) => {}
        MapEvent::AreaChanged(shape) => {
            let _ = shell.map_area_changed(id, *shape, cx);
        }
        MapEvent::AreaCancelled => cx.notify(),
    }
}

pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    cx.defer_in(window, move |shell, _, cx| prepare(shell, id, cx));
    let theme = cx.theme().clone();
    let Some(tab) = shell.explore.get(id) else {
        return super::super::placeholder_element(
            InlineProgress::new("explore-map-progress", "Checking the data…").into_any_element(),
        );
    };
    let lens = &tab.map;
    let Some(profile) = profile(shell, id) else {
        return super::super::placeholder_element(
            InlineProgress::new("explore-map-progress", "Checking the data…").into_any_element(),
        );
    };
    let points = point_properties(&profile);
    let frame_label = shell
        .explore_frame(id)
        .and_then(|f| f.filter.as_ref())
        .map(|f| f.label.clone());
    let shown = target(shell, id);
    let catalog = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| match db.catalog() {
            CatalogState::Loaded(catalog) => Some(catalog.clone()),
            _ => None,
        });
    let slot = shown
        .as_ref()
        .map_or(0, |(filter, _)| dot_slot(shell, id, &filter.label));
    let bar = bar::lens_bar(
        id,
        &bar::BarModel {
            points: &points,
            shown: shown.as_ref().map(|(f, p)| (f.label.as_str(), p.as_str())),
            catalog: catalog.as_deref(),
            weight: &lens.state.weight,
            loaded: lens.points(),
            zoom: lens.view.read(cx).viewport().zoom(),
            popover: lens.popover,
            slot,
            tool: lens.view.read(cx).tool(),
            has_area: shown.as_ref().is_some_and(|(f, _)| f.area.is_some()),
            lines: lines::LinesPill::of(shell, id),
        },
        &theme,
        cx,
    );
    let Some((filter, property)) = shown else {
        let label = frame_label.unwrap_or_default();
        return column(
            bar,
            super::super::placeholder_element(
                div()
                    .debug_selector(|| "explore-map-no-points".into())
                    .child(
                        EmptyState::new(
                            crate::icons::Icon::Map,
                            format!("{label} has no point property"),
                        )
                        .message(
                            "Pick a point property above, or choose a label whose nodes \
                             have points.",
                        ),
                    )
                    .into_any_element(),
            ),
        );
    };
    let busy = lens.busy(cx);
    let map = map_area(lens, busy, &filter, &property, &theme, cx);
    let selected = selected_node(shell, id);
    let side = side_panel::side_panel(
        id,
        lens,
        selected.as_deref(),
        filter.area.as_ref(),
        &theme,
        cx,
    );
    column(
        bar,
        div()
            .size_full()
            .flex()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(div().flex_1().min_h_0().child(map))
                    .children(brush::render(shell, id, &filter, &property, &theme, cx)),
            )
            .child(side)
            .into_any_element(),
    )
}

fn column(bar: AnyElement, body: AnyElement) -> AnyElement {
    div()
        .debug_selector(|| "explore-lens-body".into())
        .size_full()
        .flex()
        .flex_col()
        .child(bar)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

/// The map, the hover tooltip and, while the places load or when they could
/// not be read, a line over the map.
fn map_area(
    lens: &MapLens,
    busy: bool,
    filter: &Filter,
    property: &str,
    theme: &crate::theme::Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let tooltip = lens.hovered.and_then(|at| {
        let place = lens.places().get(at)?;
        let map = lens.view.read(cx);
        // Only once the map has been laid out.
        map.bounds()?;
        let s = map.viewport().lonlat_to_screen(place.at);
        let max = max_weight(lens.places());
        let r = f64::from(dot_radius(place.weight, max));
        let weight = match &lens.state.weight {
            PlaceWeight::Degree => format!("{} relationships", weight_words(place.weight)),
            PlaceWeight::Property(name) => format!("{name}: {}", weight_words(place.weight)),
        };
        Some(
            div()
                .debug_selector(|| "explore-map-tooltip".into())
                .absolute()
                .left(px((s.x + r + 6.) as f32))
                .top(px((s.y - 12.) as f32))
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
                        .child(place.caption.clone()),
                )
                .child(SMALL.apply(div()).text_color(theme.muted).child(weight)),
        )
    });
    let status: Option<AnyElement> = if busy {
        Some(InlineProgress::new("explore-map-loading", "Reading the places…").into_any_element())
    } else {
        match &lens.loaded {
            Some(Loaded::Failed(words)) => Some(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-map-failed".into())
                    .text_color(theme.danger)
                    .child(words.clone())
                    .into_any_element(),
            ),
            Some(Loaded::Points(points)) if points.places.is_empty() => Some(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-map-empty".into())
                    .text_color(theme.muted)
                    .child(format!(
                        "No node of {} has a WGS-84 point in {property}.",
                        filter.label
                    ))
                    .into_any_element(),
            ),
            _ => None,
        }
    };
    div()
        .id("explore-map")
        .debug_selector(|| "explore-map".into())
        .relative()
        .size_full()
        .child(lens.view.clone())
        .children(tooltip)
        .children(lines::tooltip(lens, theme, cx))
        .children(status.map(|status| {
            div()
                .absolute()
                .top(px(8.))
                .left(px(8.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(5.))
                .bg(theme.raised)
                .border_1()
                .border_color(theme.line)
                .child(status)
        }))
        .into_any_element()
}

/// What the Map lens does, for its controls, the start words and the tests.
impl Shell {
    fn map_lens_mut(&mut self, id: DatabaseId) -> Option<&mut MapLens> {
        self.explore.get_mut(id).map(|tab| &mut tab.map)
    }

    /// The places the Map lens of `id` drew last.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_places(&self, id: DatabaseId) -> Vec<Place> {
        self.explore
            .get(id)
            .map(|tab| tab.map.places().to_vec())
            .unwrap_or_default()
    }

    /// What the Map lens of `id` read last, or why it failed.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_loaded(&self, id: DatabaseId) -> Option<Loaded> {
        self.explore.get(id).and_then(|tab| tab.map.loaded.clone())
    }

    /// Whether the Map lens of `id` has read its places, or failed to, and is
    /// not reading again.
    pub(crate) fn map_settled(&self, id: DatabaseId, cx: &gpui::App) -> bool {
        self.explore
            .get(id)
            .is_some_and(|tab| tab.map.loaded.is_some() && !tab.map.busy(cx))
    }

    /// What the Map lens of `id` says about its places, for the start words:
    /// the property, the count, and the points not on the map.
    pub(crate) fn map_summary(&self, id: DatabaseId) -> Option<String> {
        let (filter, property) = target(self, id)?;
        let words = match self.explore.get(id)?.map.loaded.as_ref()? {
            Loaded::Points(points) => {
                let count = bar::count_words(points, filter.area.is_some());
                let mut words = format!("{}.{property}: {count}", filter.label);
                if let Some(off) = not_mappable_words(points.not_mappable) {
                    words.push_str("; ");
                    words.push_str(&off);
                }
                words
            }
            Loaded::Failed(why) => why.clone(),
        };
        Some(words)
    }

    /// The map view of the Map lens of `id`.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_view(&self, id: DatabaseId) -> Option<Entity<MapView>> {
        self.explore.get(id).map(|tab| tab.map.view.clone())
    }

    /// Selects the node of the `at`-th place, heaviest first, as a click on
    /// its dot does. Returns its id.
    pub(crate) fn select_map_place(
        &mut self,
        id: DatabaseId,
        at: usize,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let node = self.explore.get(id)?.map.places().get(at)?.id.clone();
        let db = self.route.workspace_mut().get_mut(id)?;
        db.select(Some(Selected::Node(node.clone())));
        cx.notify();
        Some(node)
    }

    /// Shows `label`'s point `property` on the map. The shared filter takes
    /// the label, as the label pill does. Refused when the label has no such
    /// point property.
    pub(crate) fn set_map_property(
        &mut self,
        id: DatabaseId,
        label: &str,
        property: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let profile = profile(self, id).ok_or("the data has not been checked yet")?;
        let known = point_properties(&profile)
            .iter()
            .any(|(l, p)| l == label && p == property);
        if !known {
            return Err("that label has no such point property");
        }
        self.set_explore_label(id, label, cx);
        if let Some(lens) = self.map_lens_mut(id) {
            if lens.state.label.as_deref() != Some(label) {
                lens.state.weight = PlaceWeight::Degree;
            }
            lens.state.label = Some(label.to_owned());
            lens.state.property = Some(property.to_owned());
            lens.popover = None;
        }
        cx.notify();
        Ok(())
    }

    /// The same resolved point property and weight as the places read.
    pub(super) fn map_choice(&self, id: DatabaseId) -> Option<MapChoice> {
        let (_, property) = target(self, id)?;
        let weight = self.explore.get(id)?.map.state.weight.clone();
        Some(MapChoice { property, weight })
    }

    /// Sizes the Map lens's dots by `weight`.
    pub(crate) fn set_map_weight(
        &mut self,
        id: DatabaseId,
        weight: PlaceWeight,
        cx: &mut Context<Self>,
    ) {
        if let Some(lens) = self.map_lens_mut(id) {
            lens.state.weight = weight;
            lens.popover = None;
        }
        cx.notify();
    }

    /// Opens `which` popover of the Map lens bar, or closes it when open.
    pub(crate) fn toggle_map_popover(
        &mut self,
        id: DatabaseId,
        which: MapPopover,
        cx: &mut Context<Self>,
    ) {
        if let Some(lens) = self.map_lens_mut(id) {
            lens.popover = if lens.popover == Some(which) {
                None
            } else {
                Some(which)
            };
        }
        cx.notify();
    }

    pub(crate) fn close_map_popover(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(lens) = self.map_lens_mut(id) {
            lens.popover = None;
        }
        cx.notify();
    }
}

/// The search areas of the Map lens (issue #50), for its tools, the start
/// words and the tests.
impl Shell {
    /// What a press-drag on the Map lens of `id` does.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn map_tool(&self, id: DatabaseId, cx: &gpui::App) -> Option<MapTool> {
        self.explore.get(id).map(|tab| tab.map.view.read(cx).tool())
    }

    /// Sets what a press-drag on the Map lens of `id` does.
    pub(crate) fn set_map_tool(&mut self, id: DatabaseId, tool: MapTool, cx: &mut Context<Self>) {
        if let Some(lens) = self.map_lens_mut(id) {
            let view = lens.view.clone();
            view.update(cx, |map, cx| map.set_tool(tool, cx));
        }
        cx.notify();
    }

    /// The Draw box and Draw circle actions: shows the Map lens of the
    /// database showing, when the data supports it, with `tool`.
    pub(crate) fn draw_on_map(&mut self, tool: MapTool, cx: &mut Context<Self>) {
        let Some(id) = self.route.workspace().active_id() else {
            return;
        };
        if self.route.tab() != relatitor_core::shell::DatabaseTab::Explore {
            self.select_tab(relatitor_core::shell::DatabaseTab::Explore, cx);
        }
        if self.explore.get(id).is_none() {
            super::state::ensure(self, id, cx);
        }
        self.select_lens(id, relatitor_core::settings::Lens::Map, cx);
        self.set_map_tool(id, tool, cx);
    }

    /// A box or circle finished on the map of `id`: it becomes the shared
    /// filter's area on the point property shown, as a drag that ends does.
    pub(crate) fn map_area_changed(
        &mut self,
        id: DatabaseId,
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let (_, property) = target(self, id).ok_or("the Map lens shows no point property")?;
        self.set_map_area(id, Some(area_filter(&shape, &property)), cx)
    }

    /// Sets the shared filter's area of `id`, or removes it with `None`.
    /// Refused when no label is chosen.
    pub(crate) fn set_map_area(
        &mut self,
        id: DatabaseId,
        area: Option<AreaFilter>,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let Some(area) = area else {
            self.clear_map_area(id, cx);
            return Ok(());
        };
        let filter = self
            .explore_frame_mut(id)
            .and_then(|frame| frame.filter.as_mut())
            .ok_or("no label is chosen in the Explore filter")?;
        filter.area = Some(area);
        cx.notify();
        Ok(())
    }

    /// Clear area, and the area chip's ×: removes the shared filter's area.
    pub(crate) fn clear_map_area(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        self.remove_explore_chip(id, ChipKind::Area, cx);
    }

    /// Whether the Map lens of `id` has read the places for the filter as it
    /// is now, its area included, and is not reading again.
    pub(crate) fn map_area_settled(&self, id: DatabaseId, cx: &gpui::App) -> bool {
        let Some((filter, property)) = target(self, id) else {
            return false;
        };
        let Some(tab) = self.explore.get(id) else {
            return false;
        };
        let lens = &tab.map;
        if lens.busy(cx) {
            return false;
        }
        match &lens.loaded {
            Some(Loaded::Points(points)) => {
                MapStatements::new(&filter, &property, &lens.state.weight, MAP_POINT_LIMIT)
                    .is_ok_and(|s| *s.shown() == points.statement)
            }
            Some(Loaded::Failed(_)) => true,
            None => false,
        }
    }

    /// What the Map lens of `id` says about its area, for the start words:
    /// "3 places, 12 ms", or why the places were not read.
    pub(crate) fn map_area_summary(&self, id: DatabaseId) -> Option<String> {
        let lens = &self.explore.get(id)?.map;
        match lens.loaded.as_ref()? {
            Loaded::Points(points) => {
                let n = side_panel::in_area(&points.places);
                let ms = lens.took.map_or(0, |t| t.as_millis());
                Some(format!("{}, {ms} ms", side_panel::place_count_words(n)))
            }
            Loaded::Failed(why) => Some(why.clone()),
        }
    }
}

/// The box the map shows now, for the count in view.
pub(super) fn visible_box(lens: &MapLens, cx: &gpui::App) -> GeoBox {
    lens.view.read(cx).viewport().visible_box()
}

#[cfg(test)]
mod tests;
