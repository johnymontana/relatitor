//! The graph tools row: zoom in, zoom out, fit, select or pan, and, on the
//! Query graph, the Style button (issue #30) and the search by caption with
//! its match count. A GPUI text
//! input, not a field in the page, so copy, paste and undo work (issue #120).
//!
//! The row is written for any tab that draws a graph (the Overview's schema
//! graph is issue #19). Its buttons act only while the database's surface
//! holds that tab's graph (ADR-0047), and are disabled otherwise.

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::shell::{DatabaseId, DatabaseTab};

use super::ZOOM_STEP;
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::segmented::{Segment, SegmentedControl};

/// The match count beside the search: `3 matches`, `No matches`.
pub fn matches_text(matches: usize) -> String {
    match matches {
        0 => "No matches".to_owned(),
        1 => "1 match".to_owned(),
        n => format!("{} matches", relatitor_core::result::group_thousands(n)),
    }
}

/// The tools row of `tab`'s graph for database `id`.
pub(in crate::shell) fn graph_tools(
    shell: &Shell,
    id: DatabaseId,
    tab: DatabaseTab,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let live = shell.surfaces.tab_of(id) == Some(tab);
    let select = shell.graph_select_mode(id, tab, cx);
    let search = (tab == DatabaseTab::Query)
        .then(|| shell.query.get(id))
        .flatten()
        .map(|t| (t.views.graph.search.clone(), t.views.graph.matches));

    div()
        .id("graph-tools")
        .debug_selector(|| "graph-tools".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(6.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .child(
            Button::icon_only("graph-zoom-in", Icon::ZoomIn, "Zoom in")
                .disabled(!live)
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.zoom_graph(id, tab, ZOOM_STEP, cx)),
                ),
        )
        .child(
            Button::icon_only("graph-zoom-out", Icon::ZoomOut, "Zoom out")
                .disabled(!live)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.zoom_graph(id, tab, 1. / ZOOM_STEP, cx)
                })),
        )
        .child(
            Button::icon_only("graph-fit", Icon::Fit, "Fit the graph into view")
                .disabled(!live)
                .on_click(cx.listener(move |shell, _, _, cx| shell.fit_graph(id, tab, cx))),
        )
        .child(div().w(px(8.)))
        .child(
            div().debug_selector(|| "graph-drag-mode".into()).child(
                SegmentedControl::new("graph-drag-mode")
                    .option(Segment::new("Pan").disabled(!live))
                    .option(Segment::new("Select").icon(Icon::Select).disabled(!live))
                    .selected(usize::from(select))
                    .on_select(cx.listener(move |shell, index: &usize, _, cx| {
                        shell.set_graph_select_mode(id, tab, *index == 1, cx)
                    })),
            ),
        )
        .when(tab == DatabaseTab::Query, |this| {
            this.child(div().w(px(8.)))
                .child(super::style_panel::style_button(shell, id, cx))
        })
        .child(div().flex_1())
        .when_some(search, |this, (input, matches)| {
            this.when_some(matches, |this, n| {
                this.child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "graph-search-matches".into())
                        .text_color(theme.muted)
                        .child(matches_text(n)),
                )
            })
            .when_some(input, |this, input| {
                this.child(
                    div()
                        .debug_selector(|| "graph-search".into())
                        .w(px(220.))
                        .child(input),
                )
            })
        })
        .into_any_element()
}
