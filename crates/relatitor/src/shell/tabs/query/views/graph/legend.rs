//! The legend of the Query graph (issue #24, issue #30). A legend is always
//! shown with the graph; it is one of three kinds
//! ([`relatitor_core::graph::style::Legend`]):
//!
//! - Labels: a chip per label, in the label's colour slot (ADR-0017), with how
//!   many nodes it colours. Clicking a chip shows that label in the inspector
//!   and selects its nodes on the graph; clicking it again clears the
//!   selection. The chip of the label showing is marked with the accent
//!   border, not with colour alone: its count reads "selected" too.
//! - Groups: the label coloured by a text property, then a swatch, the value
//!   and the count of each of at most five groups, and Other in the neutral.
//! - Amounts: the label coloured by a number property, then the four steps of
//!   the amounts scale with the values each covers and its count.
//!
//! In the last two, the chip that names the label selects its nodes, as a
//! label chip does.

use gpui::{AnyElement, Context, Div, Stateful, div, prelude::*, px};
use relatitor_core::graph::LABEL_SLOTS;
use relatitor_core::graph::result_view::LegendChip;
use relatitor_core::graph::style::Legend;
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{DatabaseId, Selected};

use crate::graph::page::amount_fills;
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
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

/// The words of the chip that names a label coloured by a property:
/// `City by country`.
pub fn coloured_by(label: &str, property: &str) -> String {
    format!("{label} by {property}")
}

/// A chip's box, without its content.
fn chip(id: impl Into<gpui::ElementId>, selector: String, theme: &Theme) -> Stateful<Div> {
    SMALL
        .apply(div().id(id))
        .debug_selector(move || selector)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(22.))
        .px(px(8.))
        .rounded(px(11.))
        .border_1()
        .border_color(theme.line)
        .bg(theme.raised)
        .text_color(theme.text)
}

/// A colour swatch for a chip.
fn swatch(fill: gpui::Rgba) -> Div {
    div().size(px(10.)).rounded_full().bg(fill)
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
    let legend: Legend = shell
        .query
        .get(id)
        .map(|t| t.views.graph.legend().clone())
        .unwrap_or_default();
    let row = div()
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
        .border_color(theme.line);
    // The chip that names a label and selects its nodes.
    // The chip that names a label and selects its nodes: its swatch, if it
    // has one, its words and its count, if it has one.
    let label_chip = |index: usize,
                      label: String,
                      text: String,
                      slot: Option<u32>,
                      count: Option<&LegendChip>,
                      cx: &mut Context<Shell>| {
        let on = showing.as_deref() == Some(label.as_str());
        let selector = format!("legend-chip-{label}");
        let count = count.map(|c| chip_count(c, on));
        chip(("legend-chip", index), selector, &theme)
            .border_color(if on { theme.accent } else { theme.line })
            .bg(if on { theme.raised_2 } else { theme.raised })
            .cursor_pointer()
            .hover(|this| this.bg(theme.raised_2))
            .when_some(slot, |this, slot| {
                this.child(swatch(theme.label(slot as usize).fill))
            })
            .child(text)
            .when_some(count, |this, count| {
                this.child(div().text_color(theme.muted).child(count))
            })
            .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_graph_label(id, &label, cx)))
            .into_any_element()
    };
    match legend {
        Legend::Labels(chips) => {
            let children: Vec<AnyElement> = chips
                .into_iter()
                .enumerate()
                .map(|(index, c)| {
                    label_chip(
                        index,
                        c.label.clone(),
                        c.label.clone(),
                        Some(c.slot),
                        Some(&c),
                        cx,
                    )
                })
                .collect();
            row.children(children).into_any_element()
        }
        Legend::Groups {
            label,
            property,
            groups,
            other,
        } => {
            let head = label_chip(
                0,
                label.clone(),
                coloured_by(&label, &property),
                None,
                None,
                cx,
            );
            let mut children = vec![head];
            for (index, g) in groups.into_iter().enumerate() {
                children.push(
                    chip(
                        ("legend-group", index),
                        format!("legend-group-{index}"),
                        &theme,
                    )
                    .child(swatch(theme.label(g.slot as usize).fill))
                    .child(g.value)
                    .child(
                        div()
                            .text_color(theme.muted)
                            .child(group_thousands(g.count)),
                    )
                    .into_any_element(),
                );
            }
            if other > 0 {
                children.push(
                    chip("legend-other", "legend-other".into(), &theme)
                        .child(swatch(theme.label(LABEL_SLOTS as usize).fill))
                        .child("Other")
                        .child(div().text_color(theme.muted).child(group_thousands(other)))
                        .into_any_element(),
                );
            }
            row.children(children).into_any_element()
        }
        Legend::Amounts {
            label,
            property,
            steps,
        } => {
            let fills = amount_fills(&theme);
            let head = label_chip(
                0,
                label.clone(),
                coloured_by(&label, &property),
                None,
                None,
                cx,
            );
            let mut children = vec![head];
            for s in steps {
                let fill = fills[usize::from(s.step.clamp(1, 4)) - 1];
                children.push(
                    chip(
                        ("legend-step", usize::from(s.step)),
                        format!("legend-step-{}", s.step),
                        &theme,
                    )
                    .child(swatch(fill))
                    .child(s.range())
                    .child(
                        div()
                            .text_color(theme.muted)
                            .child(group_thousands(s.count)),
                    )
                    .into_any_element(),
                );
            }
            row.children(children).into_any_element()
        }
    }
}
