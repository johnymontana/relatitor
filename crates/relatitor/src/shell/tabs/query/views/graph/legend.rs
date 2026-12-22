//! The legend of the Query graph (issue #24, issue #30). A legend is always
//! shown with the graph; it is one of four kinds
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
//! - Status: a composed graph coloured by `rt_status`, a chip per status with
//!   its count, and unknown for nodes with no status that can be read; then
//!   the labels in view, so that a label can be hidden and shown again.
//!
//! In both, Other counts the label's nodes drawn in the neutral, those without
//! the property among them (issue #251); it is left out when there are none.
//!
//! In the last two, the other labels keep their colours (issue #279), so the
//! legend has two named parts: first the chip that names the label and the
//! property (`City by country`) with its groups or steps and Other
//! (`legend-colour-by`), then the caption Labels and a chip per other label
//! in view, drawn as in a legend of labels (`legend-labels`). The chip that
//! names the coloured label selects its nodes, as a label chip does.
//!
//! Every chip that names a label has an eye beside its words, its own hit
//! target (issue #33): it hides that label's nodes from the view, or shows
//! them again. A hidden label keeps its chip, which says "hidden" in the
//! muted text with the eye pressed, not by colour alone. Hidden labels stay
//! hidden across results while the database is open, and a hidden label's
//! chip stays when a result holds none of its nodes, with no count, so that
//! it can be shown again (issue #281).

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
use crate::typography::{CAPTION, SMALL};
use crate::ui::interaction::focus_ring;
use crate::ui::tooltip::Tooltip;

/// What a chip says after its label: its count, whether it is showing, and
/// whether its nodes are hidden. A hidden label the graph holds none of
/// (issue #281) has no count: its chip says only "hidden".
pub fn chip_count(chip: &LegendChip, showing: bool, hidden: bool) -> String {
    let mut parts = Vec::with_capacity(3);
    if chip.count > 0 || !hidden {
        parts.push(group_thousands(chip.count));
    }
    if showing {
        parts.push("selected".to_owned());
    }
    if hidden {
        parts.push("hidden".to_owned());
    }
    parts.join(" · ")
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

/// A chip with a swatch, its words and a count: a status, a group, a step
/// of the amounts scale, or Other.
fn swatch_chip(
    id: impl Into<gpui::ElementId>,
    selector: String,
    fill: gpui::Rgba,
    text: impl Into<gpui::SharedString>,
    count: usize,
    theme: &Theme,
) -> AnyElement {
    chip(id, selector, theme)
        .child(swatch(fill))
        .child(text.into())
        .child(div().text_color(theme.muted).child(group_thousands(count)))
        .into_any_element()
}

/// The Other chip of a legend coloured by a property: the neutral swatch,
/// the word and how many of the label's nodes are drawn in the neutral.
fn other_chip(count: usize, theme: &Theme) -> AnyElement {
    let fill = theme.slot(LABEL_SLOTS).fill;
    swatch_chip(
        "legend-other",
        "legend-other".into(),
        fill,
        "Other",
        count,
        theme,
    )
}

fn visibility_button(
    id: DatabaseId,
    index: usize,
    label: &str,
    hidden: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let eye_label = label.to_owned();
    let ring = focus_ring(theme);
    div()
        .id(("legend-eye", index))
        .tab_index(0)
        .role(gpui::Role::Button)
        .aria_label(eye_tip(label, hidden))
        .focus_visible(move |style| style.shadow(ring))
        .debug_selector({
            let label = label.to_owned();
            move || format!("legend-eye-{label}")
        })
        .flex()
        .items_center()
        .justify_center()
        .size(px(18.))
        .rounded(px(9.))
        .cursor_pointer()
        .text_color(if hidden { theme.text } else { theme.muted })
        .when(hidden, |this| {
            this.bg(theme.raised_2)
                .border_1()
                .border_color(theme.line_strong)
        })
        .hover(|this| this.bg(theme.raised_2))
        .tooltip(Tooltip::text(eye_tip(label, hidden), None))
        .child(icon(Icon::Eye).size(px(12.)))
        .on_click(cx.listener(move |shell, _, _, cx| {
            cx.stop_propagation();
            shell.toggle_label_hidden(id, &eye_label, cx)
        }))
}

struct LabelControls<'a> {
    id: DatabaseId,
    showing: Option<&'a str>,
    hidden: &'a std::collections::BTreeSet<String>,
    theme: &'a Theme,
}

impl LabelControls<'_> {
    fn chip(
        &self,
        index: usize,
        label: &str,
        text: String,
        entry: Option<&LegendChip>,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let Self {
            id,
            showing,
            hidden,
            theme,
        } = *self;
        let on = showing == Some(label);
        let hidden = hidden.contains(label);
        let selector = format!("legend-chip-{label}");
        let slot = entry.map(|chip| chip.slot);
        let count = match entry {
            Some(c) => Some(chip_count(c, on, hidden)),
            None => hidden.then(|| "hidden".to_owned()),
        };
        let eye = visibility_button(id, index, label, hidden, theme, cx);
        let label = label.to_owned();
        let ring = focus_ring(theme);
        let words = div()
            .id(("legend-chip-words", index))
            .tab_index(0)
            .role(gpui::Role::Button)
            .aria_label(
                count
                    .as_ref()
                    .map_or_else(|| text.clone(), |count| format!("{text} {count}")),
            )
            .focus_visible(move |style| style.shadow(ring))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .when_some(slot, |this, slot| this.child(swatch(theme.slot(slot).fill)))
            .child(
                div()
                    .when(hidden, |this| this.text_color(theme.muted))
                    .child(text),
            )
            .when_some(count, |this, count| {
                this.child(div().text_color(theme.muted).child(count))
            })
            .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_graph_label(id, &label, cx)));
        chip(("legend-chip", index), selector, theme)
            .pr(px(3.))
            .border_color(if on { theme.accent } else { theme.line })
            .bg(if on { theme.raised_2 } else { theme.raised })
            .child(words)
            .child(eye)
            .into_any_element()
    }
}

/// One named part of a legend coloured by a property: its chips, wrapping
/// together.
fn part(selector: &'static str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .debug_selector(move || selector.into())
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .children(children)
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
    let tab = shell.query.get(id);
    let no_legend = Legend::default();
    let legend = tab.map_or(&no_legend, |t| t.views.graph.legend());
    let no_hidden = std::collections::BTreeSet::new();
    let hidden = tab.map_or(&no_hidden, |t| t.views.graph.exploration().hidden_labels());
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
    let controls = LabelControls {
        id,
        showing: showing.as_deref(),
        hidden,
        theme: &theme,
    };
    // A chip per label in its slot, with its count; `first` is the index of
    // the first, so that the chips' ids differ from the head's.
    let label_chips = |chips: &[LegendChip], first: usize, cx: &mut Context<Shell>| {
        chips
            .iter()
            .enumerate()
            .map(|(index, c)| controls.chip(first + index, &c.label, c.label.clone(), Some(c), cx))
            .collect::<Vec<AnyElement>>()
    };
    // The second part of a legend coloured by a property or by status: the
    // other labels.
    let labels_part = |labels: &[LegendChip], cx: &mut Context<Shell>| {
        (!labels.is_empty()).then(|| {
            let caption = div()
                .debug_selector(|| "legend-labels-caption".into())
                .text_color(theme.muted)
                .pl(px(6.))
                .child(CAPTION.text("Labels"))
                .into_any_element();
            let mut children = vec![caption];
            children.extend(label_chips(labels, 1, cx));
            part("legend-labels", children)
        })
    };
    let row = match legend {
        Legend::Labels(chips) => {
            let children = label_chips(chips, 0, cx);
            row.children(children)
        }
        Legend::Status {
            statuses,
            unknown,
            labels,
        } => {
            let mut children: Vec<AnyElement> = statuses
                .iter()
                .enumerate()
                .map(|(index, c)| {
                    let word = c.status.word();
                    let fill = theme.slot(c.status.slot()).fill;
                    let selector = format!("legend-status-{word}");
                    swatch_chip(
                        ("legend-status", index),
                        selector,
                        fill,
                        word,
                        c.count,
                        &theme,
                    )
                })
                .collect();
            if *unknown > 0 {
                let fill = theme.slot(LABEL_SLOTS).fill;
                let selector = "legend-status-unknown".to_owned();
                children.push(swatch_chip(
                    "legend-status-unknown",
                    selector,
                    fill,
                    "unknown",
                    *unknown,
                    &theme,
                ));
            }
            let labels = labels_part(labels, cx);
            row.child(part("legend-status", children)).children(labels)
        }
        Legend::Groups {
            label,
            property,
            groups,
            other,
            labels,
        } => {
            let head = controls.chip(0, label, coloured_by(label, property), None, cx);
            let mut children = vec![head];
            for (index, g) in groups.iter().enumerate() {
                let fill = theme.slot(g.slot).fill;
                let selector = format!("legend-group-{index}");
                children.push(swatch_chip(
                    ("legend-group", index),
                    selector,
                    fill,
                    g.value.clone(),
                    g.count,
                    &theme,
                ));
            }
            if *other > 0 {
                children.push(other_chip(*other, &theme));
            }
            let labels = labels_part(labels, cx);
            row.child(part("legend-colour-by", children))
                .children(labels)
        }
        Legend::Amounts {
            label,
            property,
            steps,
            other,
            labels,
        } => {
            let fills = amount_fills(&theme);
            let head = controls.chip(0, label, coloured_by(label, property), None, cx);
            let mut children = vec![head];
            for s in steps {
                let fill = fills[usize::from(s.step.clamp(1, 4)) - 1];
                let selector = format!("legend-step-{}", s.step);
                children.push(swatch_chip(
                    ("legend-step", usize::from(s.step)),
                    selector,
                    fill,
                    s.range(),
                    s.count,
                    &theme,
                ));
            }
            if *other > 0 {
                children.push(other_chip(*other, &theme));
            }
            let labels = labels_part(labels, cx);
            row.child(part("legend-colour-by", children))
                .children(labels)
        }
    };
    let pending = shell
        .query
        .get(id)
        .map(|tab| &tab.views.graph.pending_counts)
        .filter(|text| !text.is_empty());
    row.when_some(pending, |this, counts| {
        let text = format!("Pending · {counts}");
        this.child(
            SMALL
                .apply(div().id("graph-pending-counts"))
                .debug_selector(|| "graph-pending-counts".into())
                .role(gpui::Role::Status)
                .aria_label(text.clone())
                .text_color(theme.warn)
                .child(text),
        )
    })
    .into_any_element()
}
