//! The Map lens bar: the point property, what sizes the dots, how many places
//! are shown and of how many, the points not on the map, the size legend and
//! the basemap's state. The search tools (issue #50): Select, Box and Circle,
//! and Clear area.

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::catalog::Catalog;
use relatitor_core::explore::filter::PlaceWeight;
use relatitor_core::explore::map::{
    MapPoints, cap_words, legend_steps, max_weight, not_mappable_words, weight_properties,
    weight_title, weight_words,
};
use relatitor_core::result::group_thousands;
use relatitor_core::shell::DatabaseId;

use super::MapPopover;
use super::side_panel::{in_area, place_count_words};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::list_row::ListRow;
use crate::ui::map::MapTool;
use crate::ui::pill::Pill;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use relatitor_core::basemap::regions::Level;

/// What the bar draws.
pub struct BarModel<'a> {
    /// Every point property of a label, as label and property.
    pub points: &'a [(String, String)],
    /// The label and point property shown.
    pub shown: Option<(&'a str, &'a str)>,
    pub catalog: Option<&'a Catalog>,
    pub weight: &'a PlaceWeight,
    pub loaded: Option<&'a MapPoints>,
    /// The basemap's zoom.
    pub zoom: f64,
    pub popover: Option<MapPopover>,
    /// The dots' colour slot.
    pub slot: u32,
    /// What a press-drag on the map does.
    pub tool: MapTool,
    pub coordinates: Option<&'a super::coordinates::Coordinates>,
    pub shade: Option<Level>,
    /// Whether the shared filter has an area, for Clear area.
    pub has_area: bool,
    /// The Lines pill (issue #51).
    pub lines: super::lines::LinesPill,
}

/// The tools, in the order the bar shows them.
pub const TOOLS: [MapTool; 4] = [
    MapTool::Select,
    MapTool::Box,
    MapTool::Circle,
    MapTool::Polygon,
];

/// The words and icon of a tool.
pub fn tool_title(tool: MapTool) -> (&'static str, Icon) {
    match tool {
        MapTool::Select => ("Select", Icon::Select),
        MapTool::Box => ("Box", Icon::BoxSelect),
        MapTool::Circle => ("Circle", Icon::CircleSelect),
        MapTool::Polygon => ("Polygon", Icon::Polygon),
    }
}

/// What the bar says about how many places are shown: "1,000 of 3,965
/// places, the heaviest first" when the cap left some out, else "11 places".
/// With a search area, the drawn total includes faded dots (#439).
/// The cap is a display limit, never protection (ADR-0048).
pub fn count_words(points: &MapPoints, has_area: bool) -> String {
    if let Some(shading) = &points.shading {
        return format!("{} points", group_thousands(shading.total));
    }
    let drawn = match cap_words(points.places.len(), points.mappable_total) {
        Some(cap) => format!("{cap} places, the heaviest first"),
        None => place_count_words(points.places.len()),
    };
    if has_area {
        let matches = group_thousands(in_area(&points.places));
        format!("The map draws {drawn} · {matches} in the area")
    } else {
        drawn
    }
}

/// The zoom, shading level and whether lines are on.
pub fn basemap_words(zoom: f64, lines: bool, shade: Option<Level>) -> String {
    let level = shade.map_or("Shading off", Level::name);
    let lines = if lines { "on" } else { "off" };
    format!("Zoom {zoom:.1} · {level} · Lines {lines}")
}

pub fn lens_bar(
    id: DatabaseId,
    model: &BarModel<'_>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let property = property_picker(id, model, theme, cx);
    let tools = tools(id, model, cx);
    let weight = model
        .shown
        .map(|(label, _)| weight_picker(id, label, model, theme, cx));
    let open = model.popover == Some(MapPopover::Lines);
    let lines = model
        .shown
        .map(|_| super::lines::lines_pill(id, &model.lines, open, theme, cx));
    let count = model.loaded.map(|points| {
        SMALL
            .apply(div())
            .debug_selector(|| "explore-map-count".into())
            .text_color(theme.text)
            .child(count_words(points, model.has_area))
    });
    let off_map = model
        .loaded
        .and_then(|points| not_mappable_words(points.not_mappable))
        .map(|words| {
            div()
                .debug_selector(|| "explore-map-not-mappable".into())
                .flex()
                .items_center()
                .gap(px(4.))
                .text_color(theme.muted)
                .child(icon(Icon::Info).size(px(12.)))
                .child(SMALL.apply(div()).child(words))
        });
    let legend = model.loaded.and_then(|points| {
        let steps = legend_steps(max_weight(&points.places));
        if steps.is_empty() {
            return None;
        }
        let colour = theme.label(model.slot as usize).fill;
        let items = steps.into_iter().map(|(value, radius)| {
            let d = px(radius * 2.);
            div()
                .flex()
                .items_center()
                .gap(px(3.))
                .child(
                    div()
                        .size(d)
                        .flex_none()
                        .rounded_full()
                        .bg(colour)
                        .border(px(1.5))
                        .border_color(theme.ground),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(weight_words(value)),
                )
        });
        Some(
            div()
                .debug_selector(|| "explore-map-legend".into())
                .flex()
                .items_center()
                .gap(px(8.))
                .children(items),
        )
    });
    let shade = div()
        .flex()
        .gap(px(4.))
        .items_center()
        .child(
            div().debug_selector(|| "explore-map-shade".into()).child(
                Pill::new("explore-map-shade", "Shade")
                    .tone(if model.shade.is_some() {
                        crate::ui::pill::PillTone::Accent
                    } else {
                        crate::ui::pill::PillTone::Neutral
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.shade_map(None, cx))),
            ),
        )
        .when_some(model.shade, |d, level| {
            let next = if level == Level::Country {
                Level::State
            } else {
                Level::Country
            };
            d.child(
                div()
                    .debug_selector(|| "explore-map-shade-level".into())
                    .child(
                        Pill::new(
                            "explore-map-shade-level",
                            format!("Show {}", next.name().to_lowercase()),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| s.shade_map(Some(next), cx))),
                    ),
            )
        });
    let basemap = SMALL
        .apply(div())
        .debug_selector(|| "explore-map-basemap".into())
        .text_color(theme.muted)
        .child(basemap_words(
            model.zoom,
            model.lines.chosen.is_some(),
            model.shade,
        ));

    div()
        .debug_selector(|| "explore-map-bar".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .border_b_1()
        .border_color(theme.line)
        .child(property)
        .when(model.shade.is_none(), |d| d.children(weight))
        .child(tools)
        .child(super::coordinates::Coordinates::render(
            model.coordinates,
            id,
            model.popover,
            model.shown.is_some(),
            theme,
            cx,
        ))
        .when(model.shown.is_some(), |d| d.child(shade))
        .children(lines)
        .children(count)
        .children(off_map)
        .child(div().flex_1())
        .when(model.shade.is_none(), |d| d.children(legend))
        .child(basemap)
        .into_any_element()
}

/// The point property pill and its list of every label's point properties.
fn property_picker(
    id: DatabaseId,
    model: &BarModel<'_>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let open = model.popover == Some(MapPopover::Property);
    let text = match model.shown {
        Some((label, property)) => format!("{label}.{property}"),
        None => "Choose a point property".to_owned(),
    };
    let rows: Vec<AnyElement> = model
        .points
        .iter()
        .enumerate()
        .map(|(at, (label, property))| {
            let (l, p) = (label.clone(), property.clone());
            ListRow::new(("explore-map-property", at), format!("{label}.{property}"))
                .icon(Icon::Map)
                .selected(model.shown == Some((label.as_str(), property.as_str())))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let _ = shell.set_map_property(id, &l, &p, cx);
                }))
                .into_any_element()
        })
        .collect();
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "explore-map-property-pill".into())
        .child(
            Popover::new("explore-map-property", open)
                .trigger(
                    Pill::new("explore-map-property-pill", text)
                        .icon(Icon::Map)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.toggle_map_popover(id, MapPopover::Property, cx)
                        })),
                )
                .content(
                    popover_panel(theme)
                        .id("explore-map-property-list")
                        .debug_selector(|| "explore-map-property-list".into())
                        .w(px(260.))
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .child(SectionCaption::new("Point property"))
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

/// The weight pill and its list: the degree, then the label's numeric
/// properties.
fn weight_picker(
    id: DatabaseId,
    label: &str,
    model: &BarModel<'_>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let open = model.popover == Some(MapPopover::Weight);
    let mut choices = vec![PlaceWeight::Degree];
    if let Some(catalog) = model.catalog {
        choices.extend(
            weight_properties(catalog, label)
                .into_iter()
                .map(PlaceWeight::Property),
        );
    }
    let rows: Vec<AnyElement> = choices
        .into_iter()
        .enumerate()
        .map(|(at, weight)| {
            let selected = &weight == model.weight;
            ListRow::new(("explore-map-weight", at), weight_title(&weight))
                .selected(selected)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_map_weight(id, weight.clone(), cx);
                }))
                .into_any_element()
        })
        .collect();
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "explore-map-weight-pill".into())
        .child(
            Popover::new("explore-map-weight", open)
                .trigger(
                    Pill::new(
                        "explore-map-weight-pill",
                        format!("Size by {}", weight_title(model.weight)),
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.toggle_map_popover(id, MapPopover::Weight, cx)
                    })),
                )
                .content(
                    popover_panel(theme)
                        .id("explore-map-weight-list")
                        .debug_selector(|| "explore-map-weight-list".into())
                        .w(px(220.))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .gap(px(4.))
                        .child(SectionCaption::new("Size dots by"))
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

/// Select, Box and Circle, and Clear area. Box and Circle make a press-drag
/// on the map draw; Clear area removes the shared filter's area.
fn tools(id: DatabaseId, model: &BarModel<'_>, cx: &mut Context<Shell>) -> AnyElement {
    let selected = TOOLS.iter().position(|t| *t == model.tool).unwrap_or(0);
    let entity = cx.entity().downgrade();
    let mut segments = SegmentedControl::new("explore-map-tools").selected(selected);
    for tool in TOOLS {
        let (title, each) = tool_title(tool);
        let help = match tool {
            MapTool::Select => "Select a place or drag to pan the map.",
            MapTool::Box => "Drag between corners or use Coordinates to enter the edges.",
            MapTool::Circle => {
                "Drag from the centre or use Coordinates to enter the centre and radius."
            }
            MapTool::Polygon => {
                "Click vertices and press Enter or use Coordinates to enter the vertices."
            }
        };
        segments = segments.option(Segment::new(title).icon(each).help(help));
    }
    let segments = segments.on_select(move |index, _, cx| {
        let tool = TOOLS.get(*index).copied().unwrap_or_default();
        entity
            .update(cx, |shell, cx| shell.set_map_tool(id, tool, cx))
            .ok();
    });
    let clear = Button::icon_only("explore-map-clear-area", Icon::Close, "Clear area")
        .disabled(!model.has_area)
        .on_click(cx.listener(move |shell, _, _, cx| shell.clear_map_area(id, cx)));
    div()
        .debug_selector(|| "explore-map-tools".into())
        .flex()
        .items_center()
        .gap(px(4.))
        .child(segments)
        .child(
            div()
                .debug_selector(|| "explore-map-clear-area".into())
                .child(clear),
        )
        .into_any_element()
}
