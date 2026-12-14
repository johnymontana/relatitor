//! The lens row: the second row of tabs, one per lens. A lens the data does
//! not support, or that is still being checked, is drawn disabled, not
//! hidden, with its reason in a tooltip.

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::explore::frame::{Availability, CHECKING, lens_title};
use relatitor_core::settings::Lens;
use relatitor_core::shell::DatabaseId;

use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::tab_bar::{Tab, TabBar, TabBarKind};

/// The icon of a lens's tab.
pub fn lens_icon(lens: Lens) -> Icon {
    match lens {
        Lens::Graph => Icon::Graph,
        Lens::Table => Icon::Table,
        Lens::Map => Icon::Map,
        Lens::Time => Icon::Calendar,
        Lens::Vectors => Icon::Vectors,
        Lens::Reader => Icon::Reader,
    }
}

/// The lens row of database `id`, with `showing` selected.
pub fn lens_row(
    id: DatabaseId,
    row: &[(Lens, Availability); 6],
    showing: Lens,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let selected = row.iter().position(|(l, _)| *l == showing).unwrap_or(0);
    let lenses: Vec<Lens> = row.iter().map(|(l, _)| *l).collect();
    let mut bar = TabBar::new("explore-lenses", TabBarKind::Secondary).selected(selected);
    for (lens, availability) in row {
        let tab = Tab::new(lens_title(*lens)).icon(lens_icon(*lens));
        let tab = match availability.reason() {
            Some(reason) => tab.disabled(true).tooltip(reason),
            None => tab,
        };
        bar = bar.tab(tab);
    }
    let entity = cx.entity().downgrade();
    let bar = bar.on_select(move |at, _, cx| {
        if let Some(lens) = lenses.get(*at).copied() {
            entity
                .update(cx, |shell, cx| shell.select_lens(id, lens, cx))
                .ok();
        }
    });
    let checking = row.iter().any(|(_, a)| *a == Availability::Checking);
    div()
        .debug_selector(|| "explore-lens-row".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .border_b_1()
        .border_color(theme.line)
        .child(bar)
        .when(!checking, |d| d.child(super::reader::mapping_button(cx)))
        .when(checking, |this| {
            this.child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-checking".into())
                    .text_color(theme.muted)
                    .child(CHECKING),
            )
        })
        .into_any_element()
}
