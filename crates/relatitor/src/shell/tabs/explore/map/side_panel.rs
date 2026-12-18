//! The Map lens's side panel: the compiled statement of the places, with
//! Copy, the count of places in view, and the top places by weight, each of
//! which selects its node. With a search area (issue #50) it also shows the
//! count in the area, how long the read took and which engine predicate ran.

use gpui::{AnyElement, ClipboardItem, Context, div, prelude::*, px};
use relatitor_core::explore::area::engine_words;
use relatitor_core::explore::filter::AreaFilter;
use relatitor_core::explore::map::{Place, TOP_PLACES, top_places, weight_words};
use relatitor_core::result::group_thousands;
use relatitor_core::shell::DatabaseId;

use super::super::filter_bar::highlighted_lines;
use super::{MapLens, Presentation, visible_box};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::list_row::ListRow;
use crate::ui::section_caption::SectionCaption;

/// The panel's width.
const WIDTH: f32 = 300.;

pub fn side_panel(
    id: DatabaseId,
    lens: &MapLens,
    selected: Option<&str>,
    area: Option<&AreaFilter>,
    theme: &Theme,
    window: &mut gpui::Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let mut panel = div()
        .id("explore-map-side")
        .debug_selector(|| "explore-map-side".into())
        .w(px(WIDTH))
        .flex_none()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&lens.matches.scroll)
        .flex()
        .flex_col()
        .gap(px(10.))
        .p(px(12.))
        .border_l_1()
        .border_color(theme.line)
        .bg(theme.ground);
    let presentation = lens.load.presentation();
    let (points, took) = match &presentation {
        Presentation::Loading { .. } => {
            return panel
                .child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "explore-map-side-loading".into())
                        .text_color(theme.muted)
                        .child("The places are being read."),
                )
                .into_any_element();
        }
        Presentation::Failed(_) => {
            return panel
                .child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "explore-map-side-failed".into())
                        .text_color(theme.danger)
                        .child("The places could not be read."),
                )
                .into_any_element();
        }
        Presentation::Ready(read) => (&read.points, read.took),
    };
    let statement = points.statement.statement.clone();
    let lines = highlighted_lines(&statement, theme);
    let view = visible_box(lens, cx);
    let in_view = points
        .places
        .iter()
        .filter(|place| {
            place.in_filter && view.contains(lens.matches.label(&place.id).unwrap_or(place.at))
        })
        .count();
    let whole = points.places.iter().all(|p| p.weight.fract() == 0.);
    let top: Vec<AnyElement> = top_places(&points.places, TOP_PLACES)
        .into_iter()
        .map(|place| {
            let node = place.id.clone();
            // Whole weights show as the row's count; others in its words.
            let row = if whole && place.weight >= 0. {
                ListRow::new(format!("explore-map-top-{node}"), place.caption.clone())
                    .count(place.weight as u64)
            } else {
                ListRow::new(
                    format!("explore-map-top-{node}"),
                    format!("{} · {}", place.caption, weight_words(place.weight)),
                )
            };
            let selector = format!("explore-map-top-{node}");
            div()
                .debug_selector(|| selector)
                .child(
                    row.selected(selected == Some(place.id.as_str()))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.select_map_place(id, node.clone(), cx);
                        })),
                )
                .into_any_element()
        })
        .collect();
    let top_heading = match top.len() {
        0 => "No places".to_owned(),
        _ => "Top places".to_owned(),
    };
    panel = panel
        .when_some(points.shading.as_ref(), |d, shading| {
            let bands = relatitor_core::basemap::regions::BANDS;
            let colours = crate::ui::map::basemap::amounts(theme);
            d.child(SectionCaption::new(format!(
                "{} · points",
                shading.level().name()
            )))
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-map-bands".into())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .children(bands.into_iter().zip(colours).enumerate().map(
                        |(i, (label, fill))| {
                            div()
                                .debug_selector(move || format!("explore-map-band-{i}"))
                                .flex()
                                .items_center()
                                .gap(px(3.))
                                .child(div().size(px(12.)).rounded(px(2.)).bg(fill))
                                .child(label)
                        },
                    )),
            )
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-map-near".into())
                    .text_color(theme.muted)
                    .child(format!(
                        "{} assigned to the nearest outline within 5 km · {} unassigned",
                        shading.near, shading.unassigned
                    )),
            )
            .child(
                SMALL
                    .apply(div())
                    .child("Click a region to filter all lenses."),
            )
        })
        .child(lens.matches.panel(id, theme, window, cx))
        .child(
            SectionCaption::new("Statement").end(
                div().debug_selector(|| "explore-map-copy".into()).child(
                    Button::new("explore-map-copy", "Copy")
                        .icon(Icon::Copy)
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(statement.clone()));
                        }),
                ),
            ),
        )
        .child(
            MONO.apply(div())
                .id("explore-map-statement")
                .debug_selector(|| "explore-map-statement".into())
                // Keep the highlighted text intact. Extra space between
                // clauses distinguishes them from wrapped continuations.
                .whitespace_normal()
                .flex_none()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(3.))
                .p(px(8.))
                .rounded(px(5.))
                .bg(theme.deep)
                .border_1()
                .border_color(theme.line)
                .children(lines),
        )
        .children(area.map(|area| {
            let n = in_area(&points.places);
            let count =
                if let (AreaFilter::Region { region, .. }, Some(counts)) = (area, points.polygon) {
                    format!("{} points in {}", counts.inside, region.name())
                } else if let Some(counts) = points.polygon {
                    format!(
                        "{} in the bounding box · {} inside the polygon",
                        counts.candidates, counts.inside
                    )
                } else {
                    format!("{} in the area", place_count_words(n))
                };
            let ms = took.as_millis();
            div()
                .debug_selector(|| "explore-map-area".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "explore-map-in-area".into())
                        .text_color(theme.text)
                        .child(format!("{count} · {ms} ms")),
                )
                .child(
                    div()
                        .debug_selector(|| "explore-map-engine".into())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(theme.muted)
                        .child(icon(Icon::Info).size(px(12.)))
                        .child(SMALL.apply(div()).child(engine_words(area))),
                )
        }))
        .when(points.shading.is_none(), |d| {
            d.child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-map-in-view".into())
                    .text_color(theme.text)
                    .child(in_view_words(in_view, area.is_some())),
            )
        })
        .child(SectionCaption::new(top_heading))
        .child(
            div()
                .debug_selector(|| "explore-map-top".into())
                .flex()
                .flex_col()
                .gap(px(2.))
                .children(top),
        )
        .children(super::lines::panel(lens, theme, cx));
    panel.into_any_element()
}

/// The visible count includes only dots that pass the filter.
pub fn in_view_words(n: usize, has_area: bool) -> String {
    let places = place_count_words(n);
    if has_area {
        format!("{places} in the area and in view")
    } else {
        format!("{places} in view")
    }
}

/// How many of `places` pass the filter: with a search area, the places in
/// it.
pub fn in_area(places: &[Place]) -> usize {
    places.iter().filter(|p| p.in_filter).count()
}

/// "1 place", "3 places".
pub fn place_count_words(n: usize) -> String {
    match n {
        1 => "1 place".to_owned(),
        n => format!("{} places", group_thousands(n)),
    }
}
