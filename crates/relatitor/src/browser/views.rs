//! View slots are in logical pixels, as are CSS pixels at the current zoom.
use super::*;
use crate::typography::{BODY, CAPTION, HEADING, MONO, SMALL};
use gpui::{Div, Stateful, canvas, div, px};
use relatitor_core::result::{Map, group_thousands, table::cell_text};

fn slot(id: &'static str) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, _, _| {
            place(
                id,
                bounds.origin.x.into(),
                bounds.origin.y.into(),
                bounds.size.width.into(),
                bounds.size.height.into(),
            );
        },
    )
    .size_full()
}

fn short(value: &str, limit: usize) -> String {
    value
        .char_indices()
        .nth(limit)
        .map_or_else(|| value.into(), |(end, _)| format!("{}…", &value[..end]))
}

fn shown(value: &Value) -> String {
    let text = match value {
        Value::Null => "null".into(),
        Value::Node(n) => relatitor_core::result::node_caption(n),
        Value::Relationship(r) => relatitor_core::result::relationship_caption(r),
        Value::Vector(v) => v.type_name(),
        _ => cell_text(value),
    };
    short(&text, 260)
}

impl Viewer {
    fn button(
        &self,
        title: &'static str,
        active: bool,
        click: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = &self.theme;
        let owner = self.db.source;
        div()
            .id(title)
            .flex_none()
            .rounded(px(5.))
            .px(px(12.))
            .py(px(6.))
            .when(active, |d| d.bg(t.accent_strong).text_color(t.on_strong))
            .when(!active, |d| d.hover(|s| s.bg(t.raised_2)))
            .cursor_pointer()
            .child(title)
            .on_click(cx.listener(move |view, _, _, cx| {
                if owner == view.db.source {
                    click(view);
                    cx.notify();
                }
            }))
    }

    fn navigation(&self, cx: &mut Context<Self>) -> Div {
        let mut bar = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(16.))
            .h(px(46.))
            .flex_none()
            .border_b_1()
            .border_color(self.theme.line)
            .bg(self.theme.raised);
        for (title, tab) in [
            ("Overview", Tab::Overview),
            ("Query", Tab::Query),
            ("Explore", Tab::Explore),
        ] {
            bar = bar.child(self.button(title, self.db.tab == tab, move |app| app.switch(tab), cx));
        }
        if let Some(data) = self.data()
            && self.db.tab != Tab::Overview
        {
            bar = bar.child(div().w(px(1.)).h(px(18.)).mx(px(6.)).bg(self.theme.line));
            let extra = self.db.tab == Tab::Explore;
            for (title, lens, available) in [
                ("Graph", Lens::Graph, !data.graph.nodes.is_empty()),
                ("Table", Lens::Table, true),
                ("Map", Lens::Map, extra && !data.lenses.places.is_empty()),
                ("Time", Lens::Time, extra && !data.lenses.days.is_empty()),
                (
                    "Vectors",
                    Lens::Vectors,
                    extra && data.lenses.vectors.is_some(),
                ),
                (
                    "Reader",
                    Lens::Reader,
                    extra && !data.lenses.texts.is_empty(),
                ),
            ] {
                if available {
                    bar = bar.child(self.button(
                        title,
                        data.lens == lens,
                        move |app| app.lens(lens),
                        cx,
                    ));
                }
            }
        }
        bar
    }

    fn inspector(&self, data: &Data) -> impl IntoElement {
        let selection = &data.inspected;
        let mut panel = div()
            .id("inspector")
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(px(265.))
            .flex_none()
            .p(px(18.))
            .bg(self.theme.raised)
            .border_l_1()
            .border_color(self.theme.line)
            .overflow_y_scroll()
            .child(CAPTION.text("Inspector"));
        let mut properties: Option<&Map> = None;
        if let Some(id) = selection.nodes.first()
            && let Some(n) = data.graph.nodes.iter().find(|n| n.id.to_string() == *id)
        {
            panel = panel
                .child(HEADING.text(data.model.node(id).unwrap().caption.clone()))
                .child(format!("{} · Node {id}", n.labels.join(" · ")));
            properties = Some(&n.properties);
        } else if let Some(id) = selection.relationships.first()
            && let Some(r) = data
                .graph
                .relationships
                .iter()
                .find(|r| r.id.to_string() == *id)
        {
            panel = panel
                .child(HEADING.text(r.rel_type.clone()))
                .child(format!("{} → {} · Relationship {id}", r.start, r.end));
            properties = Some(&r.properties);
        }
        if let Some(properties) = properties {
            let n = selection.nodes.len() + selection.relationships.len();
            if n > 1 {
                panel = panel.child(format!("First of {n} selected"));
            }
            for (key, value) in properties {
                panel = panel.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .child(
                            SMALL
                                .apply(div())
                                .text_color(self.theme.muted)
                                .child(format!("{key} · {}", value.type_name())),
                        )
                        .child(MONO.text(shown(value))),
                );
            }
        } else {
            panel = panel
                .child("Select a node or relationship to see its properties.")
                .child(CAPTION.text("Labels in view"));
            let mut labels = BTreeMap::new();
            for node in data.model.nodes() {
                for label in &node.labels {
                    *labels.entry(label).or_insert(0) += 1;
                }
            }
            for (label, n) in labels {
                panel = panel.child(format!("{label}   {n}"));
            }
        }
        panel
    }

    fn table(&self, data: &Data, cx: &mut Context<Self>) -> impl IntoElement {
        let mut rows = div().id("rows").flex_1().min_w_0().overflow_scroll();
        let cell = |text: String| {
            div()
                .w(px(210.))
                .flex_none()
                .px(px(12.))
                .py(px(8.))
                .truncate()
                .child(text)
        };
        rows = rows.child(
            div()
                .flex()
                .bg(self.theme.chrome)
                .children(data.result.columns.iter().map(|c| cell(c.name.clone()))),
        );
        for (i, row) in data.result.rows.iter().enumerate() {
            let mut cells = div().flex().border_b_1().border_color(self.theme.line);
            for (j, value) in row.iter().enumerate() {
                let target = match value {
                    Value::Node(n) => self.db.source.map(|source| source.node(n.id)),
                    Value::Relationship(r) => self.db.source.map(|source| {
                        let [_, edge, _] = source.relationship(r);
                        edge
                    }),
                    _ => None,
                };
                let text = shown(value);
                cells = cells.child(
                    cell(text)
                        .id(("cell", i * data.result.columns.len() + j))
                        .when_some(target, |cell, s| {
                            cell.text_color(self.theme.accent)
                                .cursor_pointer()
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if let Some(selection) =
                                        v.db.source.and_then(|owner| s.selection(owner))
                                    {
                                        v.inspect(selection);
                                        cx.notify();
                                    }
                                }))
                        }),
                );
            }
            rows = rows.child(cells);
        }
        rows
    }

    fn main_view(&self, data: &Data, cx: &mut Context<Self>) -> Div {
        let mut main = div().flex().flex_1().min_h_0();
        main = match data.lens {
            Lens::Graph => main.child(div().flex_1().min_w_0().child(slot("viz"))),
            Lens::Table => main.child(self.table(data, cx)),
            _ => main.child(self.explore(data, cx)),
        };
        main.child(self.inspector(data))
    }
}

impl Render for Viewer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let mut root = BODY
            .apply(div())
            .size_full()
            .bg(t.ground)
            .text_color(t.text)
            .flex()
            .flex_col();
        let mut top = div()
            .h(px(56.))
            .flex_none()
            .px(px(18.))
            .gap(px(18.))
            .flex()
            .items_center()
            .bg(t.chrome)
            .child(HEADING.text("Relatitor"));
        if let Some(store) = &self.db.store {
            top = top.child(short(&store.name, 30)).child(
                SMALL.apply(div()).text_color(t.muted).child(if store.live {
                    "Live · App-owned · Read-only".to_string()
                } else {
                    format!("Read-only · Relate {}", store.version)
                }),
            );
        }
        root = root.child(top.child(div().flex_1().h_full().child(slot("files"))));
        if self.has_files {
            root = root.child(
                div()
                    .flex_none()
                    .h(px(42.))
                    .bg(t.raised)
                    .child(slot("sources")),
            );
        } else {
            place("sources", 0., 0., 0., 0.);
        }
        let data = self.data();
        if data.is_none_or(|d| d.lens != Lens::Graph) {
            place("viz", 0., 0., 0., 0.);
        }
        if self.db.tab != Tab::Query {
            place("query", 0., 0., 0., 0.);
        }
        if self.db.store.is_some() {
            root = root.child(self.navigation(cx));
            if self.db.tab == Tab::Query {
                root = root.child(
                    div()
                        .h(px(92.))
                        .flex_none()
                        .px(px(16.))
                        .py(px(10.))
                        .child(slot("query")),
                );
            } else if self.db.tab == Tab::Overview
                && let (Some(nodes), Some(edges)) = (self.db.nodes, self.db.edges)
            {
                root = root.child(
                    div()
                        .h(px(54.))
                        .flex()
                        .items_center()
                        .px(px(18.))
                        .gap(px(36.))
                        .flex_none()
                        .child(HEADING.text(format!("{nodes} nodes")))
                        .child(HEADING.text(format!("{edges} relationships")))
                        .child(SMALL.text("Graph sample · up to 200 rows")),
                );
            }
            if let Some(data) = data {
                root = root.child(self.main_view(data, cx));
            }
        } else {
            root=root.child(div().flex().flex_col().items_center().justify_center().flex_1().gap(px(12.))
                .child(CAPTION.text("Read-only viewer"))
                .child(HEADING.text("Drop .rl files here"))
                .child("Choose Relate JSON snapshots up to 32 MiB each, or open a saved browser copy.")
                .child(SMALL.apply(div()).text_color(t.muted).child("Your file stays on this device. Only Keep a copy saves it in browser storage.")));
        }
        let status = if !self.db.notice.is_empty() {
            self.db.notice.clone()
        } else if let Some(d) = data {
            format!(
                "{} · {} of {} rows · {} nodes in view · {} selected · {}",
                d.lens.name(),
                d.result.kept_rows,
                d.result.total_rows,
                group_thousands(d.graph.nodes.len()),
                d.inspected.nodes.len() + d.inspected.relationships.len(),
                if self.db.store.as_ref().is_some_and(|store| store.live) {
                    "Live · App-enforced policy · Independent observation"
                } else {
                    "Safe mode · 30 s timeout · Show first 1,000 rows"
                }
            )
        } else {
            "Local browser session · No API keys or uploads".into()
        };
        if let Some(node) =
            data.and_then(|d| d.inspected.nodes.first().and_then(|id| d.model.node(id)))
        {
            announce(&format!("{status} · {}", short(&node.caption, 80)));
        } else {
            announce(&status);
        }
        root.child(
            SMALL
                .apply(div())
                .flex_none()
                .p(px(9.))
                .bg(t.chrome)
                .child(short(&status, 380)),
        )
    }
}
