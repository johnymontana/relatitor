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
mod coordinates;
mod lines;
mod load;
mod matches;
mod schema;
mod side_panel;

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Subscription, Window, div, prelude::*, px,
};
use relatitor_core::basemap::projection::GeoBox;
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::area::{Shape, area_filter, shape_of};
use relatitor_core::explore::filter::{AreaFilter, CompiledFilter, Filter, PlaceWeight};
use relatitor_core::explore::frame::ChipKind;
use relatitor_core::explore::map::{
    MapChoice, MapLensState, MapPoints, Place, dot_radius, max_weight, not_mappable_words,
    weight_words,
};
use relatitor_core::graph::LABEL_SLOTS;
use relatitor_core::graph::style::label_slot;
use relatitor_core::shell::{DatabaseId, Selected};

use super::state;
use crate::query_runner::{QueryRunner, RunEvent};
use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::empty_state::EmptyState;
use crate::ui::map::overlay::{Dot, OverlayColour, OverlayLayer, OverlayShape};
use crate::ui::map::{MapEvent, MapTool, MapView, REGION_LAYER};
use crate::ui::progress::InlineProgress;
use relatitor_core::basemap::regions::Level;

/// The id of the dots' overlay layer.
pub const PLACES_LAYER: &str = "places";

gpui::actions!(
    explore,
    [
        /// Draw a search box on the Map lens.
        MapDrawBox,
        /// Draw a search circle on the Map lens.
        MapDrawCircle,
        MapDrawPolygon,
        MapToggleShading,
        MapReviewMatches,
        MapShadeCountries,
        MapShadeStates,
        ClosePolygon,
        /// Remove the search area of the Explore filter.
        MapClearArea,
    ]
);

/// Registers the Map lens's search actions (issue #50). Listed in
/// `shell::registry::PROVIDERS`. Drawing a box or a circle maps to the engine
/// predicate it compiles to; clearing the area changes only the app's view.
/// Enter closes a polygon only with the map focused.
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
    r.register(ActionEntry::new::<MapReviewMatches>(
        "explore.map_matches",
        "Review place names matched to map areas",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<MapToggleShading>(
        "explore.map_shade",
        "Toggle region shading",
        db,
        MapsTo::Relate("point()"),
    ))?;
    r.register(ActionEntry::new::<MapShadeCountries>(
        "explore.map_shade_countries",
        "Shade countries by count",
        db,
        MapsTo::Relate("point()"),
    ))?;
    r.register(ActionEntry::new::<MapShadeStates>(
        "explore.map_shade_states",
        "Shade states and provinces by count",
        db,
        MapsTo::Relate("point()"),
    ))?;
    r.register(ActionEntry::new::<MapDrawPolygon>(
        "explore.map_draw_polygon",
        "Draw a search polygon on the map",
        db,
        MapsTo::Relate("point.withinBBox"),
    ))?;
    r.register(
        ActionEntry::new::<ClosePolygon>(
            "explore.map_close_polygon",
            "Close the map polygon",
            db,
            MapsTo::Relate("point.withinBBox"),
        )
        .shortcut("enter", Some(crate::ui::map::CONTEXT), "↵"),
    )?;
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
    .on_action(cx.listener(|s, _: &MapReviewMatches, _, cx| {
        s.draw_on_map(MapTool::Select, cx);
        if let Some(id) = s.route.workspace().active_id() {
            s.match_page(id, Some(0), cx);
        }
    }))
    .on_action(cx.listener(|s, _: &MapToggleShading, _, cx| s.shade_map(None, cx)))
    .on_action(cx.listener(|s, _: &MapShadeCountries, _, cx| s.shade_map(Some(Level::Country), cx)))
    .on_action(cx.listener(|s, _: &MapShadeStates, _, cx| s.shade_map(Some(Level::State), cx)))
    .on_action(cx.listener(|shell, _: &MapDrawPolygon, _, cx| {
        shell.draw_on_map(MapTool::Polygon, cx);
    }))
    .on_action(cx.listener(|shell, _: &ClosePolygon, _, cx| {
        if let Some(id) = shell.route.workspace().active_id()
            && let Some(tab) = shell.explore.get(id)
        {
            tab.map.view.update(cx, |map, cx| map.close_polygon(cx));
        }
    }))
    .on_action(cx.listener(|shell, _: &MapClearArea, _, cx| {
        if let Some(id) = shell.route.workspace().active_id() {
            shell.clear_map_area(id, cx);
        }
    }))
}

/// The unfiltered statement identifies the dots independently of which
/// ones pass the current filter (the statement shown by the side panel).
#[derive(Debug, Clone, PartialEq)]
struct PlacesRead {
    source: Rc<CompiledFilter>,
    points: MapPoints,
    took: Duration,
}

/// What the map and its side panel show for the current target.
/// A refresh keeps the dots visible but has no new counts or statement yet.
#[derive(Debug, Clone, PartialEq)]
enum Presentation {
    Loading { previous: Option<Rc<PlacesRead>> },
    Ready(Rc<PlacesRead>),
    Failed(String),
}

impl Presentation {
    fn retained(&self) -> Option<&Rc<PlacesRead>> {
        match self {
            Self::Ready(read) => Some(read),
            Self::Loading { previous } => previous.as_ref(),
            Self::Failed(_) => None,
        }
    }

    /// Timing and side-panel counts can change without moving or recolouring any dot.
    fn same_dots(&self, other: &Self) -> bool {
        match (self.retained(), other.retained()) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                // The same displayed dots can have different counts or outlines.
                Rc::ptr_eq(a, b)
                    || (a.points.shading.is_none()
                        && b.points.shading.is_none()
                        && a.source == b.source
                        && a.points.places == b.points.places)
            }
            _ => false,
        }
    }
}

/// Which popover of the lens bar is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapPopover {
    Property,
    Weight,
    Lines,
    Dates,
    Coordinates,
}

/// The Map lens of one database.
pub struct MapLens {
    pub(super) view: Entity<MapView>,
    pub(super) state: MapLensState,
    shade: Option<Level>,
    matches: matches::Matches,
    coordinates: Option<coordinates::Coordinates>,
    runner: Entity<QueryRunner<MapPoints>>,
    load: load::PlacesLoad,
    /// Bumped when the plotted places change, so the overlays are built again.
    generation: u64,
    /// What the overlays were last built from: the load, the selection and
    /// the lines.
    drawn: Option<(u64, Option<String>, u64)>,
    /// The index of the place under the pointer.
    pub(super) hovered: Option<usize>,
    pub(super) popover: Option<MapPopover>,
    brush_drag: Option<brush::Drag>,
    /// The label's places statement the view was last fitted for: a new area
    /// reads again but keeps the view.
    fitted: Option<Rc<CompiledFilter>>,
    schema: schema::Schema,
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
                    load::done(shell, id, cx);
                }
            }),
            cx.subscribe(&view, move |shell, _, event: &MapEvent, cx| {
                map_event(shell, id, event, cx);
            }),
        ];
        Self {
            view,
            state: MapLensState::default(),
            shade: None,
            matches: Default::default(),
            coordinates: None,
            runner,
            load: load::PlacesLoad::Starting { previous: None },
            generation: 0,
            drawn: None,
            hovered: None,
            popover: None,
            brush_drag: None,
            fitted: None,
            schema: schema::Schema::new(id, cx),
            lines: lines::LinesLens::new(id, cx),
            _subscriptions: subscriptions,
        }
    }

    /// While refreshing, only the dots use the previous result.
    fn places(&self) -> &[Place] {
        self.load.retained().map_or(&[], |read| &read.points.places)
    }

    fn points(&self) -> Option<&MapPoints> {
        self.load.ready().map(|read| &read.points)
    }

    fn is_loading(&self) -> bool {
        matches!(self.load.presentation(), Presentation::Loading { .. })
    }
}

/// What the lens shows for `id` now: the filter to read (its label is the
/// label shown) and the point property, or `None` while there is nothing to
/// read.
fn target(shell: &Shell, id: DatabaseId) -> Option<(Filter, String)> {
    let (label, property) = state::point_choice(shell, id)?;
    let filter = shell.explore_frame(id)?.filter();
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
        .is_some_and(|frame| frame.filter().is_some());
    if !has_label {
        shell.set_explore_label(id, &filter.label, cx);
    }
    load::start(shell, id, &filter, &property, cx);
    draw(shell, id, cx);
    // The shared filter's area, wherever it was set.
    let shape = filter.area.as_ref().and_then(shape_of);
    if let Some(lens) = shell.explore.get(id).map(|tab| &tab.map) {
        lens.view.update(cx, |map, cx| map.set_area(shape, cx));
    }
    schema::prepare(shell, id, cx);
    lines::prepare(shell, id, cx);
    if shell
        .explore_frame(id)
        .is_some_and(|frame| frame.date_path().is_some())
    {
        super::date_counts::ensure(shell, id, super::date_counts::Demand::Months, cx);
    }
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
            area: false,
            radius: dot_radius(place.weight, max),
            faded: !place.in_filter,
            selected: selected == Some(place.id.as_str()),
        })
        .collect()
}

/// Builds the dots again when the load or the selection changed.
fn draw(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let selected = selected_node(shell, id);
    let label = state::point_choice(shell, id).map(|(label, _)| label);
    let slot = label.as_deref().map_or(0, |l| dot_slot(shell, id, l));
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) else {
        return;
    };
    if let Some(db) = shell.route.workspace().get(id)
        && let relatitor_core::shell::PreferencesState::Loaded(prefs) = db.preferences()
        && lens.matches.off != prefs.place_dots
    {
        lens.matches.off.clone_from(&prefs.place_dots);
        lens.drawn = None;
        cx.notify();
    }
    let now = (lens.generation, selected.clone(), lens.lines.generation);
    if lens.drawn.as_ref() == Some(&now) {
        return;
    }
    lens.drawn = Some(now);
    let highlights = matches::update(lens, selected.as_deref(), slot);
    // Keep stored points reachable and fit only outlines that are drawn.
    // A new set of places or an explicit preview refits. Filtering does not.
    let points = lens.places().iter().map(|place| place.at);
    let corners = highlights.iter().flat_map(|h| h.area.corners);
    let fit = GeoBox::around(points.chain(corners));
    let camera = match lens.load.ready() {
        Some(read) if lens.fitted.as_ref() != Some(&read.source) => {
            lens.fitted = Some(read.source.clone());
            fit
        }
        _ => None,
    };
    let shading = lens.points().and_then(|p| p.shading.clone());
    let layers = if lens.places().is_empty() {
        Vec::new()
    } else {
        let (mut layers, over) = lines::layers(&lens.lines, &lens.matches);
        if lens.shade.is_none() {
            let mut markers = dots(lens.places(), selected.as_deref());
            for (place, dot) in lens.places().iter().zip(&mut markers) {
                if let Some(label) = lens.matches.label(&place.id) {
                    dot.area = true;
                    dot.at = label;
                    dot.radius = 9.;
                }
            }
            layers.push(OverlayLayer::new(
                PLACES_LAYER,
                OverlayShape::Dots(markers),
                OverlayColour::LabelSlot(slot),
            ));
            layers.extend(over);
        }
        layers
    };
    lens.view.update(cx, |map, cx| {
        map.set_fit_box(fit);
        if let Some(fit) = camera {
            map.fit(fit, cx);
        }
        map.set_layers(layers, shading, highlights, cx)
    });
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
        MapEvent::Click(Some((layer, at))) if layer.as_ref() == REGION_LAYER => {
            if let Some((_, property)) = target(shell, id)
                && let Some(region) = shell
                    .explore
                    .get(id)
                    .and_then(|tab| tab.map.points())
                    .and_then(|p| p.shading.as_ref())
                    .and_then(|s| s.region(*at))
            {
                let _ = shell.set_map_area(id, Some(AreaFilter::Region { property, region }), cx);
            }
        }
        MapEvent::Click(_) => {}
        MapEvent::AreaChanged(shape) => {
            let _ = shell.map_area_changed(id, shape.clone(), cx);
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
    let Some(points) = state::points(shell, id) else {
        return super::super::placeholder_element(
            InlineProgress::new("explore-map-progress", "Checking the data…").into_any_element(),
        );
    };
    let frame_label = shell
        .explore_frame(id)
        .and_then(|f| f.filter())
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
            points,
            shown: shown.as_ref().map(|(f, p)| (f.label.as_str(), p.as_str())),
            catalog: catalog.as_deref(),
            weight: &lens.state.weight,
            loaded: lens.points(),
            zoom: lens.view.read(cx).viewport().zoom(),
            popover: lens.popover,
            slot,
            tool: lens.view.read(cx).tool(),
            coordinates: lens.coordinates.as_ref(),
            shade: lens.shade,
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
    let map = map_area(lens, &filter, &property, &theme, cx);
    let selected = selected_node(shell, id);
    let side = side_panel::side_panel(
        id,
        lens,
        selected.as_deref(),
        filter.area.as_ref(),
        &theme,
        window,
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
        let s = map.hover_anchor().unwrap_or_else(|| {
            map.viewport()
                .lonlat_to_screen(lens.matches.label(&place.id).unwrap_or(place.at))
        });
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
    let status: Option<AnyElement> = match &lens.load.presentation() {
        Presentation::Loading { .. } => Some(
            div()
                .debug_selector(|| "explore-map-loading".into())
                .child(InlineProgress::new(
                    "explore-map-loading",
                    "Reading the places…",
                ))
                .into_any_element(),
        ),
        Presentation::Failed(words) => Some(
            SMALL
                .apply(div())
                .debug_selector(|| "explore-map-failed".into())
                .text_color(theme.danger)
                .child(words.clone())
                .into_any_element(),
        ),
        Presentation::Ready(read) if read.points.places.is_empty() => Some(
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
        Presentation::Ready(_) => None,
    };
    div()
        .id("explore-map")
        .debug_selector(|| "explore-map".into())
        .relative()
        .size_full()
        .child(lens.view.clone())
        .children(tooltip)
        .children(lines::tooltip(lens, theme, cx))
        .children(region_tooltip(lens, theme, cx))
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

fn region_tooltip(
    lens: &MapLens,
    theme: &crate::theme::Theme,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let map = lens.view.read(cx);
    let (layer, i) = map.hovered()?;
    if layer.as_ref() != REGION_LAYER {
        return None;
    }
    let at = map.hover_anchor()?;
    let shade = lens.points()?.shading.as_ref()?;
    let region = shade.region(*i)?;
    let count = shade.count(*i)?;
    let x = (at.x + 10.).min((map.viewport().width() - 225.).max(0.));
    Some(
        SMALL
            .apply(div())
            .debug_selector(|| "explore-map-region-tooltip".into())
            .absolute()
            .left(px(x as f32))
            .top(px((at.y - 42.).max(0.) as f32))
            .p(px(6.))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.line)
            .rounded(px(5.))
            .child(format!(
                "{} · {} points · {} near misses",
                region.name(),
                count.total,
                count.near
            ))
            .into_any_element(),
    )
}

/// What the Map lens does, for its controls, the start words and the tests.
impl Shell {
    fn shade_map(&mut self, level: Option<Level>, cx: &mut Context<Self>) {
        self.draw_on_map(MapTool::Select, cx);
        if let Some(id) = self.route.workspace().active_id()
            && let Some(lens) = self.map_lens_mut(id)
        {
            lens.shade = level.or_else(|| lens.shade.is_none().then_some(Level::Country));
            lens.drawn = None;
            lens.hovered = None;
            lens.popover = None;
            cx.notify();
        }
    }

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

    /// What the map and its side panel show.
    #[cfg(test)]
    fn map_presentation(&self, id: DatabaseId) -> Option<Presentation> {
        self.explore.get(id).map(|tab| tab.map.load.presentation())
    }

    /// Whether the Map lens has a result or error for the current target.
    pub(crate) fn map_settled(&self, id: DatabaseId) -> bool {
        load::settled(self, id)
    }

    /// What the Map lens of `id` says about its places, for the start words:
    /// the property, the count, and the points not on the map.
    pub(crate) fn map_summary(&self, id: DatabaseId) -> Option<String> {
        let (filter, property) = target(self, id)?;
        let words = match &self.explore.get(id)?.map.load.presentation() {
            Presentation::Loading { .. } => return None,
            Presentation::Ready(read) => {
                let points = &read.points;
                let count = bar::count_words(points, filter.area.is_some());
                let mut words = format!("{}.{property}: {count}", filter.label);
                if let Some(off) = not_mappable_words(points.not_mappable) {
                    words.push_str("; ");
                    words.push_str(&off);
                }
                words
            }
            Presentation::Failed(why) => why.clone(),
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
        let known = state::points(self, id)
            .ok_or("the data has not been checked yet")?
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
        let (_, property) = state::point_choice(self, id)?;
        let map = &self.explore.get(id)?.map;
        Some(MapChoice {
            property,
            weight: map.state.weight.clone(),
            shade: map.shade,
        })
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
            if lens.view.read(cx).tool() != tool {
                lens.popover = None;
                lens.coordinates = coordinates::Coordinates::new(id, tool, cx);
            }
            lens.view.update(cx, |map, cx| map.set_tool(tool, cx));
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
        let (_, property) =
            state::point_choice(self, id).ok_or("the Map lens shows no point property")?;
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
        self.explore_frame_mut(id)
            .ok_or("no label is chosen in the Explore filter")?
            .set_area(area)
            .map_err(|_| "no label is chosen in the Explore filter")?;
        cx.notify();
        Ok(())
    }

    /// Clear area, and the area chip's ×: removes the shared filter's area.
    pub(crate) fn clear_map_area(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get(id) {
            tab.map.view.update(cx, |map, cx| map.cancel_drawing(cx));
        }
        self.remove_explore_chip(id, ChipKind::Area, cx);
    }

    /// What the Map lens of `id` says about its area, for the start words:
    /// "3 places, 12 ms", or why the places were not read.
    pub(crate) fn map_area_summary(&self, id: DatabaseId) -> Option<String> {
        let lens = &self.explore.get(id)?.map;
        match &lens.load.presentation() {
            Presentation::Loading { .. } => None,
            Presentation::Ready(read) => {
                let n = side_panel::in_area(&read.points.places);
                let ms = read.took.as_millis();
                Some(format!("{}, {ms} ms", side_panel::place_count_words(n)))
            }
            Presentation::Failed(why) => Some(why.clone()),
        }
    }
}

/// The box the map shows now, for the count in view.
pub(super) fn visible_box(lens: &MapLens, cx: &gpui::App) -> GeoBox {
    lens.view.read(cx).viewport().visible_box()
}

#[cfg(test)]
mod tests;
