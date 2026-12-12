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
//!   the amounts scale with the values each covers and its count, and Other.
//!
//! In both, Other counts the label's nodes drawn in the neutral, those without
//! the property among them (issue #251); it is left out when there are none.
//!
//! In the last two, the chip that names the label selects its nodes, as a
//! label chip does.
//!
//! Every chip that names a label has an eye beside its words, its own hit
//! target (issue #33): it hides that label's nodes from the view, or shows
//! them again. A hidden label keeps its chip, which says "hidden" in the
//! muted text with the eye pressed, not by colour alone.

use gpui::{AnyElement, Context, Div, Stateful, div, prelude::*, px};
use relatitor_core::graph::LABEL_SLOTS;
use relatitor_core::graph::result_view::LegendChip;
use relatitor_core::graph::style::Legend;
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{DatabaseId, Selected};

use crate::graph::page::amount_fills;
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::SMALL;
use crate::ui::tooltip::Tooltip;

/// What a chip says after its label: its count, whether it is showing, and
/// whether its nodes are hidden.
pub fn chip_count(chip: &LegendChip, showing: bool, hidden: bool) -> String {
    let mut text = group_thousands(chip.count);
    if showing {
        text.push_str(" · selected");
    }
    if hidden {
        text.push_str(" · hidden");
    }
    text
}

/// The eye's tooltip: what a click on it does.
pub fn eye_tip(label: &str, hidden: bool) -> String {
    if hidden {
        format!("Show {label} in the graph")
    } else {
        format!("Hide {label} from the graph")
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

/// The Other chip of a legend coloured by a property: the neutral swatch,
/// the word and how many of the label's nodes are drawn in the neutral.
fn other_chip(count: usize, theme: &Theme) -> AnyElement {
    chip("legend-other", "legend-other".into(), theme)
        .child(swatch(theme.label(LABEL_SLOTS as usize).fill))
        .child("Other")
        .child(div().text_color(theme.muted).child(group_thousands(count)))
        .into_any_element()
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
    let hidden: std::collections::BTreeSet<String> = shell
        .query
        .get(id)
        .map(|t| t.views.graph.exploration().hidden_labels().clone())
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
        let is_hidden = hidden.contains(&label);
        let selector = format!("legend-chip-{label}");
        let count = match count {
            Some(c) => Some(chip_count(c, on, is_hidden)),
            None => is_hidden.then(|| "hidden".to_owned()),
        };
        let eye_label = label.clone();
        let eye = div()
            .id(("legend-eye", index))
            .debug_selector({
                let label = label.clone();
                move || format!("legend-eye-{label}")
            })
            .flex()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(9.))
            .cursor_pointer()
            .text_color(if is_hidden { theme.text } else { theme.muted })
            .when(is_hidden, |this| {
                this.bg(theme.raised_2)
                    .border_1()
                    .border_color(theme.line_strong)
            })
            .hover(|this| this.bg(theme.raised_2))
            .tooltip(Tooltip::text(eye_tip(&label, is_hidden), None))
            .child(icon(Icon::Eye).size(px(12.)))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.toggle_label_hidden(id, &eye_label, cx)
            }));
        let words = div()
            .id(("legend-chip-words", index))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .when_some(slot, |this, slot| {
                this.child(swatch(theme.label(slot as usize).fill))
            })
            .child(
                div()
                    .when(is_hidden, |this| this.text_color(theme.muted))
                    .child(text),
            )
            .when_some(count, |this, count| {
                this.child(div().text_color(theme.muted).child(count))
            })
            .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_graph_label(id, &label, cx)));
        chip(("legend-chip", index), selector, &theme)
            .pr(px(3.))
            .border_color(if on { theme.accent } else { theme.line })
            .bg(if on { theme.raised_2 } else { theme.raised })
            .child(words)
            .child(eye)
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
                children.push(other_chip(other, &theme));
            }
            row.children(children).into_any_element()
        }
        Legend::Amounts {
            label,
            property,
            steps,
            other,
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
            if other > 0 {
                children.push(other_chip(other, &theme));
            }
            row.children(children).into_any_element()
        }
    }
}
