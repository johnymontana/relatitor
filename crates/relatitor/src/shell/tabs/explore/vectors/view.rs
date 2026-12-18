//! Native controls, scatter legend and the Vectors inspector.
use super::{Command, DatabaseTab, Lens, Picker, Progress, Property, Vectors, canvas};
use crate::{
    icons::Icon,
    shell::{Shell, inspector},
    theme::ActiveTheme,
    typography::{BODY, MONO, SMALL},
    ui::{
        button::Button,
        list_row::ListRow,
        pill::Pill,
        popover::{Popover, popover_panel},
        progress::InlineProgress,
        section_caption::SectionCaption,
        tooltip::Tooltip,
        value_view::{ValueView, Variant},
    },
};
use gpui::{AnyElement, Context, Div, div, prelude::*, px};
use relatitor_core::{
    explore::scatter,
    inspect::similar,
    result::{group_thousands, table::cell_text},
    shell::DatabaseId,
};

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2()
}

enum Choice {
    Property(Property, bool),
    Colour(Option<String>),
}
impl Choice {
    fn name(&self) -> String {
        match self {
            Self::Property(p, _) => format!("{}.{}", p.label, p.name),
            Self::Colour(name) => name.clone().unwrap_or_else(|| "Label".into()),
        }
    }
}

fn picker(
    id: DatabaseId,
    v: &Vectors,
    kind: Picker,
    items: Vec<Choice>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let (name, title, chosen) = match kind {
        Picker::Property => (
            "vectors-property",
            "Property",
            v.property.clone().map(|p| Choice::Property(p, false)),
        ),
        Picker::Colour => (
            "vectors-colour",
            "Colour",
            Some(Choice::Colour(v.colour.clone())),
        ),
    };
    let chosen = chosen.map_or_else(|| "Choose…".into(), |c| c.name());
    let mut list = popover_panel(cx.theme())
        .id(format!("{name}-list"))
        .w(px(if kind == Picker::Property { 365. } else { 272. }))
        .max_h(px(340.))
        .overflow_y_scroll()
        .when(kind == Picker::Property, |list| {
            list.child(
                SMALL
                    .apply(div())
                    .px(px(12.))
                    .text_color(cx.theme().muted)
                    .child("Indexed properties support neighbours and search by meaning."),
            )
        });
    for (index, choice) in items.into_iter().enumerate() {
        let text = choice.name();
        let label = match &choice {
            Choice::Property(_, true) => format!("Indexed · {text}"),
            Choice::Property(_, false) => format!("PCA only · {text}"),
            Choice::Colour(_) => text.clone(),
        };
        let selector = if kind == Picker::Property {
            format!("vectors-option-{label}")
        } else {
            format!("{name}-{index}")
        };
        list = list.child(
            div().debug_selector(move || selector).child(
                ListRow::new((name, index), label)
                    .selected(text == chosen)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(v) = shell.vector_view_mut(id) {
                            v.picker = None;
                            match &choice {
                                Choice::Property(p, _) => {
                                    v.property = Some(p.clone());
                                    shell.set_explore_label(id, &p.label, cx);
                                }
                                Choice::Colour(c) => v.colour = c.clone(),
                            }
                            cx.notify();
                        }
                    })),
            ),
        );
    }
    let owner = cx.entity().downgrade();
    div()
        .debug_selector(move || name.into())
        .child(
            Popover::new(name, v.picker == Some(kind))
                .trigger(
                    Pill::new(format!("{name}-trigger"), format!("{title} · {chosen}"))
                        .icon(Icon::ChevronDown)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            if let Some(v) = shell.vector_view_mut(id) {
                                v.picker = (v.picker != Some(kind)).then_some(kind);
                                cx.notify();
                            }
                        })),
                )
                .content(list)
                .on_dismiss(move |_, cx| {
                    owner
                        .update(cx, |shell, cx| {
                            if let Some(v) =
                                shell.vector_view_mut(id).filter(|v| v.picker == Some(kind))
                            {
                                v.picker = None;
                                cx.notify();
                            }
                        })
                        .ok();
                }),
        )
        .into_any_element()
}

fn action(name: &'static str, label: &'static str, cmd: Command, cx: &mut Context<Shell>) -> Div {
    div().debug_selector(move || name.into()).child(
        Button::new(name, label)
            .on_click(cx.listener(move |s, _, w, cx| s.vector_action(cmd, w, cx))),
    )
}

pub(in crate::shell::tabs::explore) fn render(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let (Some(v), Some(profile)) = (
        shell.vector_view(id),
        super::super::state::profile(shell, id),
    ) else {
        return InlineProgress::new("vectors-profile", "Reading vector properties…")
            .into_any_element();
    };
    let properties = scatter::properties(profile);
    if properties.is_empty() {
        return div()
            .p_4()
            .child("No node vector has a known dimension.")
            .into_any_element();
    }
    let properties: Vec<_> = properties
        .into_iter()
        .map(|p| {
            let indexed = Vectors::index_for(&p, shell, id).is_some();
            Choice::Property(p, indexed)
        })
        .collect();
    let has_alternative = properties
        .iter()
        .any(|p| matches!(p, Choice::Property(_, true)));
    let mut toolbar = row()
        .px_3()
        .py_2()
        .bg(theme.raised)
        .border_b_1()
        .border_color(theme.line)
        .child(picker(id, v, Picker::Property, properties, cx))
        .child(Pill::new("vectors-pca", "PCA"));
    if let Some(property) = &v.property {
        let choices = std::iter::once(Choice::Colour(None))
            .chain(
                scatter::colours(profile, &property.label)
                    .into_iter()
                    .map(|s| Choice::Colour(Some(s))),
            )
            .collect();
        toolbar = toolbar.child(picker(id, v, Picker::Colour, choices, cx));
    }
    toolbar = toolbar.child(super::meaning::toggle(v.meaning.is_some(), cx));
    if v.property.is_some() && v.index(shell, id).is_none() {
        toolbar = toolbar.child(
            SMALL
                .apply(div())
                .debug_selector(|| "vectors-no-index".into())
                .text_color(theme.muted)
                .child("Requires a vector index"),
        );
        if has_alternative {
            toolbar = toolbar.child(
                div()
                    .debug_selector(|| "vectors-indexed-alternatives".into())
                    .child(
                        Button::new("vectors-indexed-alternatives", "Choose property…").on_click(
                            cx.listener(move |shell, _, _, cx| {
                                if let Some(v) = shell.vector_view_mut(id) {
                                    v.picker = Some(Picker::Property);
                                    cx.notify();
                                }
                            }),
                        ),
                    ),
            );
        }
    }
    let mut frame = div()
        .debug_selector(|| "vectors-lens".into())
        .size_full()
        .flex()
        .flex_col()
        .child(toolbar);
    if let Some(panel) = &v.meaning {
        frame = frame.child(super::meaning::render(id, v, panel, cx));
    }
    if let Some(error) = &v.error {
        return frame
            .child(row().p_4().child(error.clone()).child(
                Button::new("vectors-retry", "Retry").on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(v) = s.vector_view_mut(id) {
                        v.request = None;
                        cx.notify();
                    }
                })),
            ))
            .into_any_element();
    }
    let Some(plot) = &v.plot else {
        let progress = match v.progress.as_ref().and_then(|p| p.lock().ok().map(|p| *p)) {
            Some(Progress::Reading { examined }) => {
                format!("Reading vectors · {examined} examined")
            }
            Some(Progress::Projecting { pass, passes }) => {
                format!("Computing PCA · pass {pass} of {passes}")
            }
            _ => "Reading groups…".to_owned(),
        };
        return frame
            .child(
                row()
                    .p_4()
                    .child(InlineProgress::new("vectors-loading", progress))
                    .child(Button::new("vectors-stop", "Stop").on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(v) = s.vector_view_mut(id) {
                                v.work = None;
                                v.error = Some("Stopped the vector plot.".into());
                                cx.notify();
                            }
                        },
                    ))),
            )
            .into_any_element();
    };
    let mut legend = row()
        .px_3()
        .py_2()
        .debug_selector(|| "vectors-legend".into());
    for chip in &plot.legend {
        let count = group_thousands(chip.count);
        let text = format!("{}  {count}", chip.value);
        let colour = theme.label(chip.slot as usize).fill;
        let slot = chip.slot;
        legend = legend.child(
            SMALL
                .apply(div())
                .id(("vectors-chip", slot as usize))
                .debug_selector(move || format!("vectors-group-{slot}"))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .py_1()
                .rounded_full()
                .border_1()
                .border_color(theme.line_strong)
                .bg(theme.raised)
                .child(div().size(px(8.)).flex_none().rounded_full().bg(colour))
                .child(div().max_w(px(146.)).truncate().child(chip.value.clone()))
                .child(div().flex_none().child(count))
                .tooltip(Tooltip::text(text, None))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(plot) = s.vector_view(id).and_then(|v| v.plot.as_ref()) {
                        let ids = plot
                            .dots
                            .iter()
                            .filter(|d| d.slot == slot)
                            .map(|d| d.point.id)
                            .collect();
                        s.select_vectors(id, ids, false, cx);
                    }
                })),
        );
    }
    let mode = if v.surface.lasso {
        ("Select", Command::Select)
    } else {
        ("Lasso", Command::Lasso)
    };
    legend = legend
        .child(div().flex_1())
        .child(action("vectors-tool", mode.0, mode.1, cx))
        .child(action("vectors-fit", "Fit", Command::Fit, cx));
    frame = frame.child(legend);
    if !v.selection.ids.is_empty() {
        frame = frame.child(
            row()
                .px_3()
                .pb_1()
                .child(format!(
                    "{} selected",
                    group_thousands(v.selection.ids.len())
                ))
                .child(
                    div().debug_selector(|| "vectors-graph".into()).child(
                        Button::new("vectors-graph", "Show as graph")
                            .when_some(v.selection.ranked.as_ref(), |b, ranked| {
                                b.track_focus(&ranked.graph_focus)
                            })
                            .on_click(
                                cx.listener(|s, _, w, cx| s.vector_action(Command::Graph, w, cx)),
                            ),
                    ),
                )
                .child(action("vectors-table", "Show as table", Command::Table, cx)),
        );
    }
    let surface = if plot.dots.is_empty() {
        div()
            .p_4()
            .child("No projected points match this filter.")
            .into_any_element()
    } else {
        canvas::render(id, v, plot.clone(), cx).into_any_element()
    };
    let visible = v.surface.visible(plot);
    frame
        .child(div().flex_1().min_h_0().child(surface))
        .child(
            SMALL
                .apply(div())
                .debug_selector(|| "vectors-note".into())
                .px_3()
                .py_2()
                .text_color(theme.muted)
                .border_t_1()
                .border_color(theme.line)
                .flex()
                .items_center()
                .child(div().flex_1().min_w_0().child(plot.note()))
                // Reserve a stable count column while panning or zooming.
                // Reflowing the note as the count changes would resize the plot.
                .when(
                    v.surface.view.can_clip() || plot.dots.len() < plot.projection.points.len(),
                    |footer| {
                        footer.child(
                            div()
                                .w(px(112.))
                                .flex_none()
                                .text_right()
                                .debug_selector(move || format!("vectors-in-view-{visible}"))
                                .children(plot.visible_count(visible)),
                        )
                    },
                ),
        )
        .into_any_element()
}

pub(in crate::shell) fn inspector(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let db = shell.workspace().active()?;
    if db.tab() != DatabaseTab::Explore || db.explore().frame.lens != Lens::Vectors {
        return None;
    }
    let id = db.id();
    let v = shell.vector_view(id)?;
    let property = v.property.as_ref()?;
    let theme = cx.theme().clone();
    let mut panel = div()
        .debug_selector(|| "vectors-inspector".into())
        .flex()
        .flex_col()
        .gap_2()
        .pb_3();
    if v.neighbours.is_meaning_search() {
        panel = panel.child(SectionCaption::new("Search by meaning").rule());
        return Some(panel.child(neighbours(shell, id, v, cx)).into_any_element());
    }
    panel = panel.child(SectionCaption::new("Selected node").rule());
    let [node] = v.selection.ids.as_slice() else {
        let text = if v.selection.ids.is_empty() {
            "Select a point to see its vector and nearest neighbours.".to_owned()
        } else {
            format!(
                "{} points selected. Open them in Graph or Table.",
                v.selection.ids.len()
            )
        };
        return Some(
            panel
                .child(
                    SMALL
                        .apply(div())
                        .px_3()
                        .text_color(theme.muted)
                        .child(text),
                )
                .into_any_element(),
        );
    };
    if let Some(n) = inspector::selected_vector_node(shell, id).filter(|n| n.id == *node) {
        panel = panel.child(BODY.apply(div()).px_3().child(inspector::caption(n)));
        if let Some(key) = &v.colour
            && let Some(value) = n.properties.get(key)
        {
            panel = panel.child(
                SMALL
                    .apply(div())
                    .px_3()
                    .child(format!("{key} · {}", cell_text(value))),
            );
        }
        if let Some(value) = n.properties.get(&property.name) {
            panel =
                panel.child(div().px_3().child(
                    ValueView::new("vectors-stripe", value.clone()).variant(Variant::Expanded),
                ));
        }
    } else {
        panel = panel.child(div().px_3().child(format!("Node #{node}")));
    }
    panel = panel.child(SectionCaption::new("Nearest neighbours").rule());
    Some(panel.child(neighbours(shell, id, v, cx)).into_any_element())
}

fn neighbours(shell: &Shell, id: DatabaseId, v: &Vectors, cx: &mut Context<Shell>) -> Div {
    let theme = cx.theme().clone();
    let nn = &v.neighbours;
    let mut body = div().flex().flex_col().px_3().gap_2();
    if nn.job.is_some() {
        body = body
            .child(InlineProgress::new(
                "vectors-searching",
                "Searching full vectors…",
            ))
            .child(Button::new("vectors-stop-nn", "Stop").on_click(cx.listener(
                move |s, _, _, cx| {
                    if let Some(v) = s.vector_view_mut(id) {
                        v.neighbours.job = None;
                        v.neighbours.error = Some("Stopped the search.".into());
                        cx.notify();
                    }
                },
            )));
    } else if let Some(error) = &nn.error {
        body = body.child(
            SMALL
                .apply(div())
                .text_color(theme.warn)
                .child(error.clone()),
        );
    } else if nn.request.is_none() {
        let text = if v.index(shell, id).is_none() {
            "No vector index covers this property."
        } else {
            "Click the point to find neighbours."
        };
        body = body.child(SMALL.apply(div()).text_color(theme.muted).child(text));
    } else if nn.hits.is_empty() {
        body = body.child("No neighbours found.");
    } else {
        for (i, hit) in nn.hits.iter().enumerate() {
            let node = hit.node.id;
            body = body.child(
                row()
                    .id(("vectors-hit", i))
                    .debug_selector(move || format!("vectors-hit-{i}"))
                    .cursor_pointer()
                    .child(
                        MONO.apply(div())
                            .text_color(theme.muted)
                            .child(similar::score_text(hit.score)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(inspector::caption(&hit.node)),
                    )
                    .on_click(
                        cx.listener(move |s, _, _, cx| s.select_vectors(id, vec![node], true, cx)),
                    ),
            );
        }
        body = body.child(
            row()
                .child(action(
                    "vectors-nn-graph",
                    "Show as graph",
                    Command::NeighboursGraph,
                    cx,
                ))
                .child(action(
                    "vectors-select-neighbours",
                    "Select neighbours",
                    Command::Neighbours,
                    cx,
                )),
        );
    }
    if let Some(request) = &nn.request {
        let params = if nn.is_meaning_search() {
            format!(
                "$vector · {} dimensions · {} results",
                v.property.as_ref().map_or(0, |p| p.dimension),
                request.count
            )
        } else {
            similar::params_text(&request.params)
        };
        body = body
            .child(SectionCaption::new(if nn.is_meaning_search() {
                "Index search"
            } else {
                "Find similar runs"
            }))
            .child(
                MONO.apply(div())
                    .debug_selector(|| "vectors-statement".into())
                    .p_2()
                    .bg(theme.raised)
                    .rounded_md()
                    .child(request.statement),
            )
            .child(SMALL.apply(div()).text_color(theme.muted).child(params));
    }
    body
}
