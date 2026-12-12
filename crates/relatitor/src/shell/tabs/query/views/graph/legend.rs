//! The legend of the Query graph: a chip per label, in the label's colour
//! slot (ADR-0017), with how many nodes it colours. Clicking a chip shows
//! that label in the inspector and selects its nodes on the graph; clicking it
//! again clears the selection. The chip of the label showing is marked with
//! the accent border, not with colour alone: its count reads "selected" too.

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::graph::result_view::LegendChip;
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{DatabaseId, Selected};

use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;

/// What a chip says after its label: its count, and whether it is showing.
pub fn chip_count(chip: &LegendChip, showing: bool) -> String {
    let count = group_thousands(chip.count);
    if showing {
        format!("{count} · selected")
    } else {
        count
    }
}

/// The legend row of database `id`'s Query graph.
pub fn legend_row(shell: &Shell, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let showing = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| match db.selection() {
            Some(Selected::Label(label)) => Some(label.clone()),
            _ => None,
        });
    let chips: Vec<LegendChip> = shell
        .query
        .get(id)
        .map(|t| t.views.graph.legend().to_vec())
        .unwrap_or_default();
    div()
        .id("graph-legend")
        .debug_selector(|| "graph-legend".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .children(chips.into_iter().enumerate().map(|(index, chip)| {
            let on = showing.as_deref() == Some(chip.label.as_str());
            let fill = theme.label(chip.slot as usize).fill;
            let label = chip.label.clone();
            let selector = format!("legend-chip-{}", chip.label);
            SMALL
                .apply(div().id(("legend-chip", index)))
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(22.))
                .px(px(8.))
                .rounded(px(11.))
                .border_1()
                .border_color(if on { theme.accent } else { theme.line })
                .bg(if on { theme.raised_2 } else { theme.raised })
                .text_color(theme.text)
                .cursor_pointer()
                .hover(|this| this.bg(theme.raised_2))
                .child(div().size(px(10.)).rounded_full().bg(fill))
                .child(label.clone())
                .child(div().text_color(theme.muted).child(chip_count(&chip, on)))
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.toggle_graph_label(id, &label, cx)),
                )
        }))
        .into_any_element()
}
