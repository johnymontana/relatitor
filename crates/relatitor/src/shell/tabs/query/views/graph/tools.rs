//! The graph tools row: zoom in, zoom out, fit, select or pan, and, on the
//! Query graph, the Style button (issue #30), the exploring tools (issue #33:
//! Expand, Remove from view, Force or Hierarchy, Re-run layout, Reset view),
//! the count of what is in view, and the search by caption with its match
//! count. The search is a GPUI text input, not a field in the page, so copy,
//! paste and undo work (issue #120).
//!
//! The row is written for any tab that draws a graph (the Overview's schema
//! graph is issue #19). Its buttons act only while the database's surface
//! holds that tab's graph (ADR-0047), and are disabled otherwise.
//!
//! The tools come in groups that wrap onto a further line as a whole when the
//! row is narrow, as it is at 1280 wide with both side panels open. The
//! counts and the search are one group at the right, and are never squeezed
//! or clipped (issue #267).

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::graph::bridge::Layout;
use relatitor_core::graph::explore::{view_counts, view_counts_text};
use relatitor_core::shell::{DatabaseId, DatabaseTab};

use super::ZOOM_STEP;
use crate::icons::Icon;
use crate::shell::Shell;
use crate::shell::edit::canvas::Command;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::segmented::{Segment, SegmentedControl};

/// The width of the search field: room for its icon, the whole "Search
/// captions" placeholder and the clear button (issue #267).
pub const SEARCH_WIDTH: f32 = 220.;

/// The space between two groups of tools on a line.
const GROUP_GAP: f32 = 16.;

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
    let counts = (tab == DatabaseTab::Query)
        .then(|| shell.route.workspace().get(id))
        .flatten()
        .and_then(|db| db.graph(DatabaseTab::Query))
        .map(|model| {
            let (nodes, relationships) = view_counts(model);
            view_counts_text(nodes, relationships)
        });

    let mut groups: Vec<AnyElement> =
        vec![
            group()
                .debug_selector(|| "graph-zoom".into())
                .child(
                    Button::icon_only("graph-zoom-in", Icon::ZoomIn, "Zoom in")
                        .disabled(!live)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.zoom_graph(id, tab, ZOOM_STEP, cx)
                        })),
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
                .into_any_element(),
            group()
                .debug_selector(|| "graph-drag-mode".into())
                .child(
                    SegmentedControl::new("graph-drag-mode")
                        .option(Segment::new("Pan").disabled(!live))
                        .option(Segment::new("Select").icon(Icon::Select).disabled(!live))
                        .selected(usize::from(select))
                        .on_select(cx.listener(move |shell, index: &usize, _, cx| {
                            shell.set_graph_select_mode(id, tab, *index == 1, cx)
                        })),
                )
                .into_any_element(),
        ];
    if tab == DatabaseTab::Query {
        groups.push(
            group()
                .child(super::style_panel::style_button(shell, id, cx))
                .into_any_element(),
        );
        groups.extend(explore_tools(shell, id, cx));
        if let Some(canvas) = shell.edits.canvas(id) {
            groups.push(
                group()
                    .child(
                        Button::new("new-graph-node", "Create node…")
                            .disabled(!live)
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.canvas_action(Command::Create, window, cx)
                            })),
                    )
                    .child(
                        Button::new(
                            "graph-draw",
                            if canvas.drawing {
                                "Stop drawing"
                            } else {
                                "Draw edge"
                            },
                        )
                        .disabled(!live)
                        .on_click(cx.listener(
                            move |shell, _, window, cx| {
                                if shell.edits.canvas(id).is_some_and(|c| c.drawing) {
                                    shell.set_graph_select_mode(id, tab, false, cx);
                                } else {
                                    shell.canvas_action(Command::Draw, window, cx);
                                }
                            },
                        )),
                    )
                    .child(
                        Button::new("graph-connect", "Connect nodes…")
                            .disabled(!live)
                            .on_click(cx.listener(|shell, _, window, cx| {
                                shell.canvas_action(Command::Connect, window, cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
    }

    // The count of what is in view and the search keep their full width: as
    // one group they move to a line of their own, at the right, when the
    // tools before them leave too little room, and the search moves under
    // the counts when even that line is too narrow (issue #267).
    let find = (counts.is_some() || search.is_some()).then(|| {
        div()
            .debug_selector(|| "graph-find".into())
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap_x(px(8.))
            .gap_y(px(6.))
            .ml_auto()
            .when_some(counts, |this, text| {
                this.child(
                    SMALL
                        .apply(div().id("graph-counts"))
                        .debug_selector(|| "graph-counts".into())
                        .role(gpui::Role::Status)
                        .aria_label(text.clone())
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(theme.muted)
                        .child(text),
                )
            })
            .when_some(search, |this, (input, matches)| {
                this.when_some(matches, |this, n| {
                    this.child(
                        SMALL
                            .apply(div())
                            .debug_selector(|| "graph-search-matches".into())
                            .flex_none()
                            .whitespace_nowrap()
                            .text_color(theme.muted)
                            .child(matches_text(n)),
                    )
                })
                .when_some(input, |this, input| {
                    this.child(
                        div()
                            .debug_selector(|| "graph-search".into())
                            .flex_none()
                            .w(px(SEARCH_WIDTH))
                            .child(input),
                    )
                })
            })
    });

    div()
        .id("graph-tools")
        .debug_selector(|| "graph-tools".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap_x(px(GROUP_GAP))
        .gap_y(px(6.))
        .px(px(12.))
        .py(px(6.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .children(groups)
        .children(find)
        .into_any_element()
}

/// One group of tools that stays together on a line: its members sit 4 apart,
/// and the row wraps only between groups.
fn group() -> gpui::Div {
    div().flex().flex_none().items_center().gap(px(4.))
}

/// The Query graph's exploring tools (issue #33): Expand, Remove from view,
/// the layout, Re-run layout and Reset view. They change the Query graph
/// only; while the surface shows another tab, they change the model it
/// reloads from.
fn explore_tools(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let selection = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.graph(DatabaseTab::Query))
        .map(|m| m.selection().clone())
        .unwrap_or_default();
    let one_node = shell.selected_node(id).is_some();
    let busy = shell
        .query
        .get(id)
        .and_then(|t| t.views.graph.expand.as_ref())
        .is_some_and(|runner| runner.read(cx).is_busy());
    let has_result = shell
        .query
        .get(id)
        .is_some_and(|t| t.views.graph.base.is_some());
    let layout = shell.graph_layout(id);
    let selection_tools = [
        div()
            .debug_selector(|| "graph-expand".into())
            .child(
                Button::icon_only("graph-expand", Icon::Expand, "Expand the selected node")
                    .disabled(!one_node || busy)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.expand_selected(id, cx))),
            )
            .into_any_element(),
        div()
            .debug_selector(|| "graph-remove".into())
            .child(
                Button::icon_only(
                    "graph-remove",
                    Icon::Close,
                    "Remove the selected elements from the view",
                )
                .disabled(selection.is_empty() || !has_result)
                .on_click(cx.listener(move |shell, _, _, cx| shell.remove_from_view(id, cx))),
            )
            .into_any_element(),
    ];
    let layout_tools = [
        div()
            .debug_selector(|| "graph-layout".into())
            .child(
                SegmentedControl::new("graph-layout")
                    .option(Segment::new("Force"))
                    .option(Segment::new("Hierarchy"))
                    .selected(usize::from(layout == Layout::Hierarchical))
                    .on_select(cx.listener(move |shell, index: &usize, _, cx| {
                        let layout = if *index == 1 {
                            Layout::Hierarchical
                        } else {
                            Layout::ForceDirected
                        };
                        shell.set_graph_layout(id, layout, cx)
                    })),
            )
            .into_any_element(),
        div()
            .debug_selector(|| "graph-relayout".into())
            .child(
                Button::icon_only(
                    "graph-relayout",
                    Icon::Sync,
                    "Unpin every node and lay the graph out again",
                )
                .on_click(cx.listener(move |shell, _, _, cx| shell.relayout_graph(id, cx))),
            )
            .into_any_element(),
        div()
            .debug_selector(|| "graph-reset".into())
            .child(
                Button::icon_only("graph-reset", Icon::History, "Show the last result again")
                    .disabled(!has_result)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.reset_graph_view(id, cx))),
            )
            .into_any_element(),
    ];
    vec![
        group().children(selection_tools).into_any_element(),
        group().children(layout_tools).into_any_element(),
    ]
}

#[cfg(test)]
mod tests;
