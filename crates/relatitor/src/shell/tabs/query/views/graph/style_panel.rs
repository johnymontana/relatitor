//! The graph style panel (issue #30, ADR-0031): the Style button at the end
//! of the Query graph's tools row opens it as a popover.
//!
//! ```text
//! ┌ Style ──────────────────────────────┐
//! │ Person  City  Company  KNOWS  …     │  what to style
//! │ Colour   ● ● ● ● ● ● ● ● ○          │  a slot (swaps), or neutral
//! │ Caption  Auto  name  age  …         │
//! │ Size     Fixed  age        − 25 +   │
//! │ Colour by  Label  name  age  …      │
//! └─────────────────────────────────────┘
//! ```
//!
//! For a label: its colour slot (choosing a taken slot swaps the two labels,
//! ADR-0017), its caption property, its size (fixed, or by a number
//! property) and colour by a property instead of by label (groups for text,
//! the amounts scale for numbers; one label at a time). For a relationship
//! type: its caption property and its width (fixed, or by a number
//! property). The properties come from the catalog. Every change is saved
//! for the database and redraws the graph ([`Shell::change_preferences`]).
//! While a label is coloured by a property the other labels keep their
//! colours, and the legend names both (issue #279). Until the saved style is
//! read the panel says so and offers nothing.

use gpui::{AnyElement, Context, ElementId, Rgba, SharedString, div, prelude::*, px};
use relatitor_core::catalog::PropertyEntry;
use relatitor_core::graph::LABEL_SLOTS;
use relatitor_core::graph::style::{
    MAX_NODE_SIZE, MAX_REL_WIDTH, MIN_NODE_SIZE, MIN_REL_WIDTH, STATUS, fixed_node_size,
    fixed_rel_width, is_number_property, short_number,
};
use relatitor_core::settings::{ColourSlot, DatabasePreferences};
use relatitor_core::shell::{DatabaseId, DatabaseTab, PreferencesState};

use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::popover::{Popover, popover_panel};

/// How much one step of the fixed size changes it, in NVL's units.
pub const SIZE_STEP: f64 = 5.;

/// How much one step of the fixed width changes it, in NVL's units.
pub const WIDTH_STEP: f64 = 1.;

/// The panel's width: wider than a plain popover, for the property chips.
const PANEL_WIDTH: f32 = 320.;

/// What the style panel shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleTarget {
    Label(String),
    Type(String),
}

/// The labels (by first label, in legend order) and relationship types of
/// database `id`'s Query graph.
fn targets(shell: &Shell, id: DatabaseId) -> Vec<StyleTarget> {
    let Some(model) = shell
        .route
        .workspace()
        .get(id)
        .and_then(|db| db.graph(DatabaseTab::Query))
    else {
        return Vec::new();
    };
    let mut out: Vec<StyleTarget> = relatitor_core::graph::result_view::legend(model)
        .into_iter()
        .map(|chip| StyleTarget::Label(chip.label))
        .collect();
    let mut types: Vec<&str> = model
        .relationships()
        .iter()
        .map(|r| r.rel_type.as_str())
        .collect();
    types.sort_unstable();
    types.dedup();
    out.extend(types.into_iter().map(|t| StyleTarget::Type(t.to_owned())));
    out
}

/// The step a fixed value moves to, held inside `lo` to `hi`.
pub fn stepped(value: f64, step: f64, lo: f64, hi: f64) -> f64 {
    (value + step).clamp(lo, hi)
}

impl Shell {
    /// Opens or closes the style panel of database `id`'s Query graph.
    pub(in crate::shell) fn toggle_style_panel(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let first = targets(self, id).into_iter().next();
        if let Some(tab) = self.query.get_mut(id) {
            let view = &mut tab.views.graph;
            view.style_open = !view.style_open;
            if view.style_target.is_none() {
                view.style_target = first;
            }
        }
        cx.notify();
    }

    fn close_style_panel(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.style_open = false;
        }
        cx.notify();
    }

    fn show_style_target(&mut self, id: DatabaseId, target: StyleTarget, cx: &mut Context<Self>) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.style_target = Some(target);
        }
        cx.notify();
    }
}

/// A chip that can be chosen: marked with the accent border and a "✓" word
/// when it is the one chosen, not by colour alone.
fn option_chip(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    chosen: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    let text: SharedString = text.into();
    SMALL
        .apply(div().id(id))
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(22.))
        .px(px(8.))
        .rounded(px(11.))
        .border_1()
        .border_color(if chosen { theme.accent } else { theme.line })
        .bg(if chosen { theme.raised_2 } else { theme.raised })
        .text_color(theme.text)
        .cursor_pointer()
        .hover(|this| this.bg(theme.raised_2))
        .when(chosen, |this| this.child("✓"))
        .child(text)
}

/// A row of the panel: its name, then its controls.
fn row(name: &'static str, theme: &Theme, controls: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(SMALL.apply(div()).text_color(theme.muted).child(name))
        .child(div().flex().flex_wrap().gap(px(4.)).children(controls))
        .into_any_element()
}

/// A colour swatch that can be chosen.
fn swatch_option(
    id: impl Into<ElementId>,
    fill: Rgba,
    chosen: bool,
    theme: &Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .size(px(20.))
        .rounded_full()
        .bg(fill)
        .border_2()
        .border_color(if chosen { theme.text } else { theme.ground })
        .cursor_pointer()
}

/// The Style button and its panel, for database `id`'s Query graph.
/// The style changes the saved preferences, the legend and the table too, so
/// it works whether or not the surface shows the Query graph.
pub(in crate::shell) fn style_button(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let open = shell
        .query
        .get(id)
        .is_some_and(|t| t.views.graph.style_open);
    let shell_entity = cx.entity().downgrade();
    let content = open.then(|| panel(shell, id, &theme, cx));
    div()
        .debug_selector(|| "graph-style".into())
        .child(
            Popover::new("graph-style", open)
                .trigger(
                    Button::new("graph-style-button", "Style").on_click(
                        cx.listener(move |shell, _, _, cx| shell.toggle_style_panel(id, cx)),
                    ),
                )
                .content(content.unwrap_or_else(|| div().into_any_element()))
                .on_dismiss(move |_, cx| {
                    shell_entity
                        .update(cx, |shell, cx| shell.close_style_panel(id, cx))
                        .ok();
                }),
        )
        .into_any_element()
}

/// The panel's content.
fn panel(shell: &Shell, id: DatabaseId, theme: &Theme, cx: &mut Context<Shell>) -> AnyElement {
    let base = popover_panel(theme)
        .debug_selector(|| "graph-style-panel".into())
        .w(px(PANEL_WIDTH));
    let Some(db) = shell.route.workspace().get(id) else {
        return base.into_any_element();
    };
    let PreferencesState::Loaded(prefs) = db.preferences() else {
        return base
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child("Reading the saved style…"),
            )
            .into_any_element();
    };
    let prefs: DatabasePreferences = (**prefs).clone();
    let catalog = db.catalog().catalog().cloned();
    let all = targets(shell, id);
    let target = shell
        .query
        .get(id)
        .and_then(|t| t.views.graph.style_target.clone())
        .filter(|t| all.contains(t))
        .or_else(|| all.first().cloned());

    let target_chips: Vec<AnyElement> = all
        .into_iter()
        .enumerate()
        .map(|(index, t)| {
            let chosen = Some(&t) == target.as_ref();
            let text = match &t {
                StyleTarget::Label(l) => l.clone(),
                StyleTarget::Type(r) => format!("→ {r}"),
            };
            let selector = format!("style-target-{text}");
            option_chip(("style-target", index), text, chosen, theme)
                .debug_selector(move || selector)
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.show_style_target(id, t.clone(), cx)),
                )
                .into_any_element()
        })
        .collect();
    let mut body = base;
    if catalog.as_ref().is_some_and(composed_catalog) {
        body = body.child(colouring_row(&prefs, id, theme, cx));
    }
    let mut body = body.child(div().flex().flex_wrap().gap(px(4.)).children(target_chips));

    let properties = |target: &StyleTarget| -> Vec<PropertyEntry> {
        let Some(catalog) = &catalog else {
            return Vec::new();
        };
        match target {
            StyleTarget::Label(l) => catalog
                .labels
                .iter()
                .find(|e| &e.name == l)
                .map(|e| e.properties.clone())
                .unwrap_or_default(),
            StyleTarget::Type(r) => catalog
                .relationship_types
                .iter()
                .find(|e| &e.name == r)
                .map(|e| e.properties.clone())
                .unwrap_or_default(),
        }
    };

    match target {
        None => {}
        Some(StyleTarget::Label(label)) => {
            let props = properties(&StyleTarget::Label(label.clone()));
            body = body.children(label_rows(&label, &prefs, &props, id, theme, cx));
        }
        Some(StyleTarget::Type(rel_type)) => {
            let props = properties(&StyleTarget::Type(rel_type.clone()));
            body = body.children(type_rows(&rel_type, &prefs, &props, id, theme, cx));
        }
    }
    body.into_any_element()
}

/// Whether the catalog is a composed graph's: its nodes carry `rt_status`.
fn composed_catalog(catalog: &relatitor_core::catalog::Catalog) -> bool {
    catalog
        .labels
        .iter()
        .any(|l| l.properties.iter().any(|p| p.name == STATUS))
}

/// A composed graph's choice between colouring by status and by label.
fn colouring_row(
    prefs: &DatabasePreferences,
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let by_status = prefs.graph_style.status_colouring.unwrap_or(true);
    let chips = [("Status", true), ("Labels", false)]
        .into_iter()
        .map(|(text, status)| {
            option_chip(
                ("style-colouring", usize::from(status)),
                text,
                by_status == status,
                theme,
            )
            .debug_selector(move || format!("style-colouring-{text}"))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.change_preferences(
                    id,
                    move |p| p.graph_style.status_colouring = Some(status),
                    cx,
                );
            }))
            .into_any_element()
        })
        .collect();
    row("Colour composed graph by", theme, chips)
}

/// The rows for `label`.
fn label_rows(
    label: &str,
    prefs: &DatabasePreferences,
    props: &[PropertyEntry],
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let style = prefs
        .graph_style
        .labels
        .get(label)
        .cloned()
        .unwrap_or_default();
    let current = prefs.label_colours.slot(label).map(ColourSlot::graph_slot);

    // Colour: the eight slots, then the neutral.
    let swatches: Vec<AnyElement> = (0..=LABEL_SLOTS)
        .map(|slot| {
            let chosen = current.unwrap_or(LABEL_SLOTS) == slot;
            let l = label.to_owned();
            let name = if slot == LABEL_SLOTS {
                "neutral".to_owned()
            } else {
                (slot + 1).to_string()
            };
            let selector = format!("style-slot-{name}");
            swatch_option(
                ("style-slot", slot as usize),
                theme.label(slot as usize).fill,
                chosen,
                theme,
            )
            .debug_selector(move || selector)
            .on_click(cx.listener(move |shell, _, _, cx| {
                let l = l.clone();
                shell.change_preferences(
                    id,
                    move |p| match ColourSlot::from_graph_slot(slot) {
                        Some(s) => {
                            p.label_colours.assign(&l, s);
                            p.graph_style.label_mut(&l).neutral = false;
                        }
                        None => {
                            p.label_colours.clear(&l);
                            p.graph_style.label_mut(&l).neutral = true;
                        }
                    },
                    cx,
                )
            }))
            .into_any_element()
        })
        .collect();

    // Caption: inferred, or a property.
    let mut captions = vec![{
        let l = label.to_owned();
        option_chip("style-caption-auto", "Auto", style.caption.is_none(), theme)
            .debug_selector(|| "style-caption-auto".into())
            .on_click(cx.listener(move |shell, _, _, cx| {
                let l = l.clone();
                shell.change_preferences(
                    id,
                    move |p| p.graph_style.label_mut(&l).caption = None,
                    cx,
                )
            }))
            .into_any_element()
    }];
    for (index, p) in props.iter().enumerate() {
        let (l, name) = (label.to_owned(), p.name.clone());
        let chosen = style.caption.as_deref() == Some(p.name.as_str());
        let selector = format!("style-caption-{}", p.name);
        captions.push(
            option_chip(("style-caption", index), p.name.clone(), chosen, theme)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let (l, name) = (l.clone(), name.clone());
                    shell.change_preferences(
                        id,
                        move |p| p.graph_style.label_mut(&l).caption = Some(name),
                        cx,
                    )
                }))
                .into_any_element(),
        );
    }

    // Size: fixed, with steps, or by a number property.
    let fixed = fixed_node_size(Some(&style));
    let mut sizes = vec![{
        let l = label.to_owned();
        option_chip("style-size-fixed", "Fixed", style.size_by.is_none(), theme)
            .debug_selector(|| "style-size-fixed".into())
            .on_click(cx.listener(move |shell, _, _, cx| {
                let l = l.clone();
                shell.change_preferences(
                    id,
                    move |p| p.graph_style.label_mut(&l).size_by = None,
                    cx,
                )
            }))
            .into_any_element()
    }];
    if style.size_by.is_none() {
        sizes.push(stepper(
            "style-size",
            fixed,
            label,
            id,
            theme,
            cx,
            |p, l, v| p.graph_style.label_mut(l).size = Some(v),
            SIZE_STEP,
            (MIN_NODE_SIZE, MAX_NODE_SIZE),
        ));
    }
    for (index, p) in props.iter().filter(|p| is_number_property(p)).enumerate() {
        let (l, name) = (label.to_owned(), p.name.clone());
        let chosen = style.size_by.as_deref() == Some(p.name.as_str());
        let selector = format!("style-size-{}", p.name);
        sizes.push(
            option_chip(("style-size-by", index), p.name.clone(), chosen, theme)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let (l, name) = (l.clone(), name.clone());
                    shell.change_preferences(
                        id,
                        move |p| p.graph_style.label_mut(&l).size_by = Some(name),
                        cx,
                    )
                }))
                .into_any_element(),
        );
    }

    // Colour by: the label, or a property.
    let mut colour_by = vec![{
        let l = label.to_owned();
        option_chip(
            "style-colour-label",
            "Label",
            style.colour_by.is_none(),
            theme,
        )
        .debug_selector(|| "style-colour-label".into())
        .on_click(cx.listener(move |shell, _, _, cx| {
            let l = l.clone();
            shell.change_preferences(id, move |p| p.graph_style.set_colour_by(&l, None), cx)
        }))
        .into_any_element()
    }];
    for (index, p) in props.iter().enumerate() {
        let (l, name) = (label.to_owned(), p.name.clone());
        let chosen = style.colour_by.as_deref() == Some(p.name.as_str());
        let selector = format!("style-colour-{}", p.name);
        colour_by.push(
            option_chip(("style-colour-by", index), p.name.clone(), chosen, theme)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let (l, name) = (l.clone(), name.clone());
                    shell.change_preferences(
                        id,
                        move |p| p.graph_style.set_colour_by(&l, Some(name)),
                        cx,
                    )
                }))
                .into_any_element(),
        );
    }

    vec![
        row("Colour", theme, swatches),
        row("Caption", theme, captions),
        row("Size", theme, sizes),
        row("Colour by", theme, colour_by),
    ]
}

/// The rows for relationship type `rel_type`.
fn type_rows(
    rel_type: &str,
    prefs: &DatabasePreferences,
    props: &[PropertyEntry],
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let style = prefs
        .graph_style
        .relationships
        .get(rel_type)
        .cloned()
        .unwrap_or_default();
    let mut captions = vec![{
        let t = rel_type.to_owned();
        option_chip("style-caption-type", "Type", style.caption.is_none(), theme)
            .debug_selector(|| "style-caption-type".into())
            .on_click(cx.listener(move |shell, _, _, cx| {
                let t = t.clone();
                shell.change_preferences(
                    id,
                    move |p| p.graph_style.relationship_mut(&t).caption = None,
                    cx,
                )
            }))
            .into_any_element()
    }];
    for (index, p) in props.iter().enumerate() {
        let (t, name) = (rel_type.to_owned(), p.name.clone());
        let chosen = style.caption.as_deref() == Some(p.name.as_str());
        let selector = format!("style-caption-{}", p.name);
        captions.push(
            option_chip(("style-caption", index), p.name.clone(), chosen, theme)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let (t, name) = (t.clone(), name.clone());
                    shell.change_preferences(
                        id,
                        move |p| p.graph_style.relationship_mut(&t).caption = Some(name),
                        cx,
                    )
                }))
                .into_any_element(),
        );
    }

    let fixed = fixed_rel_width(Some(&style));
    let mut widths = vec![{
        let t = rel_type.to_owned();
        option_chip(
            "style-width-fixed",
            "Fixed",
            style.width_by.is_none(),
            theme,
        )
        .debug_selector(|| "style-width-fixed".into())
        .on_click(cx.listener(move |shell, _, _, cx| {
            let t = t.clone();
            shell.change_preferences(
                id,
                move |p| p.graph_style.relationship_mut(&t).width_by = None,
                cx,
            )
        }))
        .into_any_element()
    }];
    if style.width_by.is_none() {
        widths.push(stepper(
            "style-width",
            fixed,
            rel_type,
            id,
            theme,
            cx,
            |p, t, v| p.graph_style.relationship_mut(t).width = Some(v),
            WIDTH_STEP,
            (MIN_REL_WIDTH, MAX_REL_WIDTH),
        ));
    }
    for (index, p) in props.iter().filter(|p| is_number_property(p)).enumerate() {
        let (t, name) = (rel_type.to_owned(), p.name.clone());
        let chosen = style.width_by.as_deref() == Some(p.name.as_str());
        let selector = format!("style-width-{}", p.name);
        widths.push(
            option_chip(("style-width-by", index), p.name.clone(), chosen, theme)
                .debug_selector(move || selector)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let (t, name) = (t.clone(), name.clone());
                    shell.change_preferences(
                        id,
                        move |p| p.graph_style.relationship_mut(&t).width_by = Some(name),
                        cx,
                    )
                }))
                .into_any_element(),
        );
    }
    vec![row("Caption", theme, captions), row("Width", theme, widths)]
}

/// A fixed number with a step down and a step up: `− 25 +`.
#[allow(clippy::too_many_arguments)]
fn stepper(
    selector: &'static str,
    value: f64,
    name: &str,
    id: DatabaseId,
    theme: &Theme,
    cx: &mut Context<Shell>,
    set: fn(&mut DatabasePreferences, &str, f64),
    step: f64,
    (lo, hi): (f64, f64),
) -> AnyElement {
    let button = |which: &'static str, delta: f64, cx: &mut Context<Shell>| {
        let name = name.to_owned();
        let next = stepped(value, delta, lo, hi);
        Button::new(
            SharedString::from(format!("{selector}-{which}")),
            if delta < 0. { "−" } else { "+" },
        )
        .disabled(next == value)
        .on_click(cx.listener(move |shell, _, _, cx| {
            let name = name.clone();
            shell.change_preferences(id, move |p| set(p, &name, next), cx)
        }))
    };
    let down = button("down", -step, cx);
    let up = button("up", step, cx);
    div()
        .debug_selector(move || selector.into())
        .flex()
        .items_center()
        .gap(px(4.))
        .child(down)
        .child(
            SMALL
                .apply(div())
                .min_w(px(28.))
                .flex()
                .justify_center()
                .text_color(theme.text)
                .child(short_number(value)),
        )
        .child(up)
        .into_any_element()
}
