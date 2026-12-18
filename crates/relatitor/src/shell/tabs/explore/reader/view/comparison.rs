use super::*;

pub(super) fn controls(
    id: DatabaseId,
    active: Option<&ActiveComparison>,
    cx: &mut Context<Shell>,
) -> Div {
    let mut buttons = row().px_3();
    for (id, label, by) in [
        ("reader-compare", "By position", MatchBy::Position),
        ("reader-by-text", "By text", MatchBy::Text),
    ] {
        let mut button = Button::new(id, label);
        if active.is_some_and(|c| c.by == by) {
            button = button
                .kind(ButtonKind::Primary)
                .aria_label(format!("{label}, active"));
        }
        buttons = buttons.child(
            div()
                .debug_selector(move || id.into())
                .child(button.on_click(cx.listener(move |s, _, _, cx| s.compare_reader(by, cx)))),
        );
    }
    column()
        .child(SectionCaption::new("Same chunk, other runs").rule())
        .child(buttons)
        .when_some(active, |d, c| {
            d.child(comparison_status(id, c.by, c.results.is_empty(), cx))
        })
}

fn comparison_status(id: DatabaseId, by: MatchBy, empty: bool, cx: &mut Context<Shell>) -> Div {
    let status = if empty {
        "Open another database to compare extractions."
    } else {
        match by {
            MatchBy::Position => "Matching by position",
            MatchBy::Text => "Matching by exact text",
        }
    };
    column()
        .child(
            div()
                .px_3()
                .debug_selector(|| "reader-stop-comparison".into())
                .child(
                    Button::new("reader-stop-comparison", "Stop comparing").on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(v) = s.reader_mut(id) {
                                v.stop_comparison();
                                cx.notify();
                            }
                        },
                    )),
                ),
        )
        .child(
            SMALL
                .apply(div())
                .px_3()
                .text_color(cx.theme().muted)
                .child(status),
        )
}

pub(super) fn results(
    id: DatabaseId,
    v: &ActiveComparison,
    baseline: &str,
    title: &str,
    chunk: &Chunk,
    cx: &mut Context<Shell>,
) -> Div {
    let mut panel = column().child(run(0, baseline, title, &chunk.extraction(None), cx));
    let mut unmatched = vec![];
    for (i, r) in v.results.iter().enumerate() {
        match &r.state {
            ComparisonState::Matched(m) => {
                panel = panel.child(
                    div()
                        .debug_selector(move || format!("reader-run-{i}"))
                        .child(run(i + 1, &r.database, &m.title, &m.extraction, cx)),
                )
            }
            ComparisonState::Unmatched(reason) => unmatched.push((i, &r.database, reason)),
            ComparisonState::Reading { .. } => {
                panel = panel.child(
                    SMALL
                        .apply(div())
                        .px_3()
                        .child(format!("{} · Reading…", r.database)),
                )
            }
        }
    }
    if !unmatched.is_empty() {
        let verb = if v.show_unmatched { "Hide" } else { "Show" };
        let noun = if unmatched.len() == 1 {
            "store"
        } else {
            "stores"
        };
        panel = panel.child(
            div()
                .px_3()
                .debug_selector(|| "reader-unmatched-stores".into())
                .child(
                    Button::new(
                        "reader-unmatched-stores",
                        format!("{verb} {} unmatched {noun}", unmatched.len()),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(v) = s.reader_mut(id).and_then(|v| v.comparison.as_mut()) {
                            v.show_unmatched = !v.show_unmatched;
                            cx.notify();
                        }
                    })),
                ),
        );
        if v.show_unmatched {
            let mut reasons = column()
                .px_3()
                .id("reader-unmatched-list")
                .role(gpui::Role::List)
                .aria_label("Unmatched stores");
            for (i, name, reason) in unmatched {
                let text = format!("{name} · {reason}");
                reasons = reasons.child(detail(i, text.clone(), text, cx));
            }
            panel = panel.child(reasons);
        }
    }
    panel
}

fn run(
    index: usize,
    database: &str,
    title: &str,
    extraction: &Extraction,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let located = extraction.located.len();
    let unlocated = extraction.unlocated.len();
    let total = located + unlocated;
    let entities = if total == 1 { "entity" } else { "entities" };
    let mentions = extraction.mentions;
    let relationships = extraction.relationships.len();
    let counts = format!("{total} {entities} · {located} located · {unlocated} unlocated");
    let links = format!(
        "{mentions} mention{} · {relationships} relationship{}",
        if mentions == 1 { "" } else { "s" },
        if relationships == 1 { "" } else { "s" }
    );
    let source = format!("{title} · Chunk {}", extraction.position);
    let mut body = column()
        .id(("reader-extraction", index))
        .role(gpui::Role::List)
        .aria_label(format!("{database} · {source} · {counts} · {links}"))
        .px_3()
        .py_2()
        .gap_1()
        .border_t_1()
        .border_color(theme.line)
        .child(BODY.apply(div()).child(database.to_owned()))
        .child(SMALL.apply(div()).text_color(theme.muted).child(source))
        .child(SMALL.apply(div()).child(counts))
        .child(SMALL.apply(div()).child(links));
    let rows = extraction
        .located
        .iter()
        .map(|e| format!("Located · {e}"))
        .chain(
            extraction
                .unlocated
                .iter()
                .map(|e| format!("Unlocated · {e}")),
        )
        .chain(
            extraction
                .relationships
                .iter()
                .map(|r| format!("Relationship · {r}")),
        )
        .chain(extraction.changes.iter().cloned());
    for (i, text) in rows.enumerate() {
        body = body.child(detail(i, format!("{database} · {text}"), text, cx));
    }
    body
}

fn detail(
    index: usize,
    label: String,
    text: String,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let ring = crate::ui::interaction::focus_ring(cx.theme());
    SMALL
        .apply(div())
        .id(("reader-detail", index))
        .tab_index(0)
        .role(gpui::Role::ListItem)
        .aria_label(label)
        .focus_visible(move |s| s.shadow(ring))
        .rounded_sm()
        .px_1()
        .py_1()
        .bg(cx.theme().raised)
        .child(text)
}
