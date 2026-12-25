//! The portable, read-only views of the active result. Selecting a point,
//! day or text uses the same ids as the graph, table and inspector.
use super::*;
use crate::typography::{CAPTION, HEADING, SMALL};
use gpui::{Bounds, Div, canvas, div, fill, point, px, relative, size};
use relatitor_core::geo::land_mask;
use relatitor_core::result::node_caption;

impl Viewer {
    pub(super) fn explore(&self, data: &Data, cx: &mut Context<Self>) -> Div {
        let owner = self.db.source;
        let frame = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(16.))
            .p(px(20.));
        match data.lens {
            Lens::Map => frame
                .child(HEADING.text(format!("{} places · WGS-84", data.lenses.places.len())))
                .child(self.plot(data, &data.lenses.places, cx))
                .child(SMALL.text("World outline · Natural Earth")),
            Lens::Time => {
                let mut rows = div()
                    .id("days")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(3.));
                let max = data.lenses.days.values().map(Vec::len).max().unwrap_or(1);
                for (i, (day, ids)) in data.lenses.days.iter().enumerate() {
                    let selection = Selection::of_nodes(ids.iter().map(ToString::to_string));
                    let count = ids.len();
                    rows = rows.child(
                        div()
                            .id(("day", i))
                            .flex()
                            .items_center()
                            .gap(px(14.))
                            .px(px(10.))
                            .py(px(6.))
                            .cursor_pointer()
                            .hover(|s| s.bg(self.theme.raised_2))
                            .child(div().w(px(98.)).child(day.to_string()))
                            .child(div().w(px(45.)).child(count.to_string()))
                            .child(
                                div().flex_1().child(
                                    div()
                                        .rounded(px(3.))
                                        .bg(self.theme.accent)
                                        .h(px(9.))
                                        .w(relative(count as f32 / max as f32)),
                                ),
                            )
                            .on_click(cx.listener(move |v, _, _, cx| {
                                if owner != v.db.source {
                                    return;
                                }
                                v.inspect(selection.clone());
                                cx.notify();
                            })),
                    );
                }
                frame
                    .child(HEADING.text("Nodes per day · typed dates and times"))
                    .child(rows)
            }
            Lens::Vectors => {
                if let Some(property) = &data.lenses.vectors
                    && let Some(Ok(points)) = &data.plot
                    && !points.is_empty()
                {
                    frame
                        .child(HEADING.text(format!(
                            "{} · {}.{} · {} dimensions",
                            points.len(),
                            property.label,
                            property.name,
                            property.dimension
                        )))
                        .child(self.plot(data, points, cx))
                        .child(SMALL.text(
                            "PCA · up to 1,000 vectors and 262,144 coordinates from this result",
                        ))
                } else {
                    frame.child(
                        data.plot
                            .as_ref()
                            .and_then(|plot| plot.as_ref().err())
                            .cloned()
                            .unwrap_or_else(|| "No usable nonzero vectors in this result.".into()),
                    )
                }
            }
            Lens::Reader => {
                let mut rows = div()
                    .id("texts")
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(14.));
                for (i, (id, key)) in data.lenses.texts.iter().enumerate() {
                    let Some(node) = data.graph.nodes.iter().find(|n| n.id == *id) else {
                        continue;
                    };
                    let Some(Value::String(text)) = node.properties.get(key) else {
                        continue;
                    };
                    let selection = Selection::of_nodes([id.to_string()]);
                    let mut card = div()
                        .flex()
                        .flex_col()
                        .gap(px(9.))
                        .p(px(16.))
                        .rounded(px(8.))
                        .bg(self.theme.raised)
                        .child(
                            div()
                                .id(("source", i))
                                .cursor_pointer()
                                .text_color(self.theme.accent)
                                .child(HEADING.text(node_caption(node)))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if owner != v.db.source {
                                        return;
                                    }
                                    v.inspect(selection.clone());
                                    cx.notify();
                                })),
                        )
                        .child(text.clone());
                    let mut related = div().flex().flex_wrap().gap(px(8.));
                    let mut total = 0;
                    for (j, r) in data.graph.relationships.iter().enumerate() {
                        let other = if r.end == *id {
                            r.start
                        } else if r.start == *id {
                            r.end
                        } else {
                            continue;
                        };
                        let Some(n) = data.model.node(&other.to_string()) else {
                            continue;
                        };
                        let selection = Selection::of_nodes([other.to_string()]);
                        total += 1;
                        related = related.child(
                            div()
                                .id(("link", i * data.graph.relationships.len() + j))
                                .rounded(px(5.))
                                .bg(self.theme.raised_2)
                                .px(px(8.))
                                .py(px(4.))
                                .cursor_pointer()
                                .child(SMALL.text(format!("{} · {}", r.rel_type, n.caption)))
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if owner != v.db.source {
                                        return;
                                    }
                                    v.inspect(selection.clone());
                                    cx.notify();
                                })),
                        );
                    }
                    if total > 0 {
                        card = card
                            .child(CAPTION.text("Connected in this result"))
                            .child(related);
                    }
                    rows = rows.child(card);
                }
                frame.child(HEADING.text("Source text")).child(rows)
            }
            _ => unreachable!("Graph and Table have their own views"),
        }
    }

    fn plot(&self, data: &Data, dots: &[Dot], cx: &mut Context<Self>) -> Div {
        let owner = self.db.source;
        let geo = data.lens == Lens::Map;
        let (sea, land) = (self.theme.m_sea, self.theme.m_land);
        let mut chart = div()
            .relative()
            .flex_1()
            .mx(px(10.))
            .my(px(10.))
            .bg(self.theme.deep);
        if geo {
            chart = chart.child(
                canvas(
                    |_, _, _| (),
                    move |b, _, window, _| {
                        window.paint_quad(fill(b, sea));
                        let mask = land_mask();
                        let w = b.size.width / mask.width() as f32;
                        let h = b.size.height / mask.height() as f32;
                        for row in 0..mask.height() {
                            for (start, length) in mask.runs(row) {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        b.origin + point(w * start as f32, h * row as f32),
                                        size(w * length as f32, h),
                                    ),
                                    land,
                                ));
                            }
                        }
                    },
                )
                .size_full(),
            );
        }
        for (index, dot) in dots.iter().enumerate() {
            let Some(node) = data.model.node(&dot.id.to_string()) else {
                continue;
            };
            let selected = data.model.selection().nodes.contains(&node.id);
            let selection = Selection::of_nodes([node.id.clone()]);
            let radius = if selected { 8. } else { 5. };
            chart = chart.child(
                div()
                    .id(("dot", index))
                    .absolute()
                    .left(relative(dot.x))
                    .top(relative(dot.y))
                    .ml(px(-radius))
                    .mt(px(-radius))
                    .size(px(2. * radius))
                    .rounded_full()
                    .bg(self.theme.label(node.slot as usize).fill)
                    .border_1()
                    .border_color(if selected {
                        self.theme.select
                    } else {
                        self.theme.ground
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if owner != v.db.source {
                            return;
                        }
                        v.inspect(selection.clone());
                        cx.notify();
                    })),
            );
        }
        chart
    }
}
