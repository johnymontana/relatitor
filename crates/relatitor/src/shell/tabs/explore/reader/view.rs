//! Three linked columns: the chain, the original text and the extraction.
use super::*;
use crate::{
    shell::edit::review::Review,
    theme::ActiveTheme,
    typography::{BODY, HEADING, MONO, SMALL},
    ui::{
        button::{Button, ButtonKind},
        progress::InlineProgress,
        section_caption::SectionCaption,
        tooltip::Tooltip,
    },
};
use gpui::{AnyElement, Div, HighlightStyle, StyledText, div, px};
use relatitor_core::{edit::Stage, explore::reader::Corrections};
use std::collections::BTreeMap;

fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2()
}
fn column() -> Div {
    div().flex().flex_col().gap_2()
}

// The heading and the body share the same three tracks. The entity bar
// belongs to its count, and the similarity column uses the remaining width.
const POSITION: f32 = 40.;
const ENTITIES: f32 = 72.;
const BAR: f32 = 42.;

pub(super) fn chunk_total(count: usize) -> String {
    if count == 1 {
        "1 chunk".into()
    } else {
        format!("{} chunks", relatitor_core::result::group_thousands(count))
    }
}

fn chunk_row() -> Div {
    div().flex().items_center().gap(px(6.)).px(px(10.))
}

pub(in crate::shell::tabs::explore) fn mapping_button(cx: &mut Context<Shell>) -> Div {
    div().debug_selector(|| "reader-mapping".into()).child(
        Button::new("reader-mapping", "Reader mapping…")
            .on_click(cx.listener(|s, _, w, cx| s.reader_mapping(w, cx))),
    )
}

pub(in crate::shell::tabs::explore) fn mapping_form(
    id: DatabaseId,
    v: &Reader,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let e = v.editor.as_ref()?;
    let theme = cx.theme().clone();
    let mut fields = row();
    for (i, label) in [
        "Document label",
        "Chunk label",
        "Chunk to document",
        "Next chunk",
        "Entity link (optional)",
    ]
    .into_iter()
    .enumerate()
    {
        fields = fields.child(
            SMALL
                .apply(column())
                .debug_selector(move || format!("reader-role-{i}"))
                .flex_1()
                .min_w(px(140.))
                .child(label)
                .child(e.fields[i].clone()),
        );
    }
    Some(
        column()
            .debug_selector(|| "reader-editor".into())
            .p_3()
            .border_b_1()
            .border_color(theme.line)
            .bg(theme.raised)
            .child(fields)
            .child(
                row()
                    .child(
                        div().debug_selector(|| "reader-save".into()).child(
                            Button::new("reader-save", "Save and read")
                                .kind(ButtonKind::Primary)
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.save_reader_mapping(id, false, w, cx)
                                })),
                        ),
                    )
                    .child(
                        Button::new("reader-automatic", "Use detected mapping").on_click(
                            cx.listener(move |s, _, w, cx| s.save_reader_mapping(id, true, w, cx)),
                        ),
                    )
                    .child(
                        Button::new("reader-cancel", "Cancel")
                            .on_click(cx.listener(|s, _, w, cx| s.reader_mapping(w, cx))),
                    )
                    .when_some(e.error.clone(), |d, err| {
                        d.child(SMALL.apply(div()).text_color(theme.warn).child(err))
                    }),
            )
            .into_any_element(),
    )
}

pub(in crate::shell::tabs::explore) fn render(
    shell: &Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let Some(v) = shell.reader(id) else {
        return div().into_any_element();
    };
    let theme = cx.theme().clone();
    if let Some(error) = &v.error {
        return column()
            .p_4()
            .child(error.clone())
            .child(
                row().child(Button::new("reader-retry", "Retry").on_click(cx.listener(
                    move |s, _, _, cx| {
                        if let Some(v) = s.reader_mut(id) {
                            v.request = None;
                            cx.notify();
                        }
                    },
                ))),
            )
            .into_any_element();
    }
    if v.library.is_none() {
        return row()
            .p_4()
            .child(InlineProgress::new(
                "reader-loading",
                "Reading document chains…",
            ))
            .child(
                Button::new("reader-stop", "Stop").on_click(cx.listener(move |s, _, _, cx| {
                    if let Some(v) = s.reader_mut(id) {
                        v.loading = None;
                        v.error = Some("Stopped reading.".into());
                        cx.notify();
                    }
                })),
            )
            .into_any_element();
    }
    let Some((doc, chunk)) = v.page() else {
        return div()
            .p_4()
            .child("No source chunks match. Check the Reader mapping or clear the filter.")
            .into_any_element();
    };
    let mut left = column()
        .w(px(222.))
        .flex_none()
        .h_full()
        .bg(theme.deep)
        .border_r_1()
        .border_color(theme.line)
        .child(SectionCaption::new("Document").rule())
        .child(
            column()
                .px_3()
                .gap(px(2.))
                .child(HEADING.apply(div()).child(doc.title.clone()))
                .child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "reader-chunk-total".into())
                        .text_color(theme.muted)
                        .child(chunk_total(doc.chunks.len())),
                ),
        );
    if let Some(lib) = &v.library
        && lib.documents.len() > 1
    {
        let mut docs = column()
            .id("reader-documents")
            .max_h(px(112.))
            .overflow_y_scroll()
            .px_2();
        for (i, d) in lib.documents.iter().enumerate() {
            docs = docs.child(
                Button::new(("reader-doc", i), d.title.clone())
                    .disabled(i == v.source)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.turn_reader(id, i, 0, cx);
                    })),
            );
        }
        left = left.child(docs);
    }
    let most = doc
        .chunks
        .iter()
        .map(|c| c.entities.len())
        .max()
        .unwrap_or(0)
        .max(1);
    left = left.child(
        SMALL
            .apply(chunk_row())
            .text_color(theme.muted)
            .child(div().debug_selector(|| "reader-position-title".into()).flex_none().w(px(POSITION)).child("Chunk"))
            .child(div().id("reader-entities-title").debug_selector(|| "reader-entities-title".into()).flex_none().w(px(ENTITIES)).child("Entities")
                .tooltip(Tooltip::text("Entity count relative to the busiest chunk in this document.", None)))
            .child(div().id("reader-cosine-title").debug_selector(|| "reader-cosine-title".into()).flex_1().min_w_0()
                .child(format!("Cosine vs #{}", chunk.position))
                .tooltip(Tooltip::text("Cosine similarity to the open chunk, scaled from 0 (opposite) through 0.5 (perpendicular) to 1 (same direction). A dash means no comparable vectors.", None))),
    );
    let mut chain = div()
        .id("reader-chain")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();
    let changes = shell
        .edits
        .stage(id)
        .filter(|stage| !stage.is_empty())
        .map(Corrections::new);
    for (i, c) in doc.chunks.iter().enumerate() {
        let current = i == v.at;
        let pending = changes.as_ref().is_some_and(|changes| {
            c.entities
                .iter()
                .any(|e| changes.pending(e) != Default::default())
        });
        let n = c.entities.len();
        let score = if current {
            "Open".into()
        } else {
            chunk
                .similarity(c)
                .map_or_else(|| "—".into(), |n| format!("{n:.2}"))
        };
        let source = v.source;
        chain = chain.child(
            MONO.apply(chunk_row())
                .id(("reader-chunk", i))
                .debug_selector(move || format!("reader-chunk-{i}"))
                .py_1()
                .cursor_pointer()
                .when(current, |d| d.bg(theme.select_wash))
                .hover(move |d| d.bg(theme.raised_2))
                .child(
                    div()
                        .debug_selector(move || format!("reader-position-{i}"))
                        .flex_none()
                        .w(px(POSITION))
                        .child(c.position.to_string()),
                )
                .child(
                    div()
                        .debug_selector(move || format!("reader-entities-{i}"))
                        .flex_none()
                        .w(px(ENTITIES))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(n.to_string())
                        .child(
                            div()
                                .w(px(BAR))
                                .h(px(6.))
                                .bg(theme.raised_2)
                                .rounded_full()
                                .child(
                                    div()
                                        .h_full()
                                        .w(px(BAR * n as f32 / most as f32))
                                        .bg(theme.accent_strong)
                                        .rounded_full(),
                                ),
                        ),
                )
                .child(
                    div()
                        .debug_selector(move || format!("reader-cosine-{i}"))
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.muted)
                        .child(score)
                        .when(pending, |d| {
                            d.child(
                                SMALL
                                    .apply(div())
                                    .debug_selector(move || format!("reader-chunk-pending-{i}"))
                                    .text_color(theme.warn)
                                    .child("Pending"),
                            )
                        }),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.turn_reader(id, source, i, cx);
                })),
        );
    }
    left = left.child(chain);
    let controls = row()
        .px_3()
        .py_2()
        .bg(theme.raised)
        .border_b_1()
        .border_color(theme.line)
        .child(
            div().debug_selector(|| "reader-previous".into()).child(
                Button::new("reader-previous", "Previous")
                    .disabled(v.at == 0)
                    .on_click(cx.listener(|s, _, _, cx| s.reader_step(-1, cx))),
            ),
        )
        .child(
            div().debug_selector(|| "reader-next".into()).child(
                Button::new("reader-next", "Next")
                    .disabled(v.at + 1 >= doc.chunks.len())
                    .on_click(cx.listener(|s, _, _, cx| s.reader_step(1, cx))),
            ),
        )
        .child(SMALL.apply(div()).text_color(theme.muted).child(format!(
            "Chunk {} · {} characters",
            chunk.position,
            chunk.text.chars().count()
        )));
    let (ranges, _) = reader::highlights(chunk);
    let highlights = ranges
        .into_iter()
        .map(|h| {
            let slot = chunk
                .entities
                .iter()
                .position(|e| e.id == h.entity)
                .unwrap_or(8);
            let label = theme.label(slot);
            (
                h.bytes,
                HighlightStyle {
                    color: Some(label.ink.into()),
                    background_color: Some(label.fill.into()),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    let text = BODY
        .apply(div())
        .id(("reader-text", chunk.id as usize))
        .debug_selector(|| "reader-text".into())
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p_6()
        .line_height(px(28.))
        .when(chunk.text.is_empty(), |d| {
            d.child("This chunk has no source text.")
        })
        .child(StyledText::new(chunk.text.clone()).with_highlights(highlights));
    div()
        .debug_selector(|| "reader-lens".into())
        .size_full()
        .flex()
        .child(left)
        .child(column().flex_1().min_w_0().child(controls).child(text))
        .into_any_element()
}

pub(in crate::shell) fn inspector(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let id = shell.active_reader()?;
    let v = shell.reader(id)?;
    let Some((doc, chunk)) = v.page() else {
        return Some(div().into_any_element());
    };
    let stage = shell.edits.stage(id);
    let mut panel = column().debug_selector(|| "reader-inspector".into()).pb_4();
    if let Some(by) = v.comparing {
        panel = panel
            .child(comparison_controls(v, cx))
            .child(comparison_status(id, by, v.results.is_empty(), cx));
    }
    if stage.is_some() || v.comparing.is_none() {
        panel = panel.child(entities(id, v, doc, chunk, stage, cx));
    }
    if v.comparing.is_some() {
        let name = &shell.workspace().get(id)?.database().name;
        let baseline = if stage.is_some() {
            "Stored baseline"
        } else {
            "Current"
        };
        panel = panel
            .child(run(
                0,
                &format!("{baseline} · {name}"),
                &doc.title,
                &chunk.extraction(None),
                cx,
            ))
            .child(other_runs(id, v, cx));
    } else {
        panel = panel.child(comparison_controls(v, cx));
    }
    Some(panel.into_any_element())
}

fn entities(
    id: DatabaseId,
    v: &Reader,
    doc: &Document,
    chunk: &Chunk,
    stage: Option<&Stage>,
    cx: &mut Context<Shell>,
) -> Div {
    let theme = cx.theme().clone();
    let mut panel = column();
    let revision = stage.map(Stage::revision);
    let changes = stage.map(Corrections::new).unwrap_or_default();
    let (_, unmatched) = reader::highlights(chunk);
    let mut body = column().px_3();
    if let Some((at, message)) = &v.notice
        && Some(*at) == revision
    {
        body = body.child(
            SMALL
                .apply(div())
                .debug_selector(|| "reader-notice".into())
                .child(message.clone()),
        );
    }
    if let Some(form) = &v.edit
        && Some(form.revision) == revision
    {
        body = body.child(correction(doc, form, v.merging.is_some(), cx));
    } else if stage.is_some() {
        body = body.child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Select an entity to stage a correction."),
        );
    }
    panel = panel.child(body);
    for missing in [false, true] {
        let n = if missing {
            unmatched.len()
        } else {
            chunk.entities.len() - unmatched.len()
        };
        if missing && n == 0 {
            continue;
        }
        let title = if missing {
            "Not found in the text"
        } else {
            "Extracted from this chunk"
        };
        panel = panel.child(
            div()
                .debug_selector(move || {
                    if missing {
                        "reader-unmatched".into()
                    } else {
                        "reader-matched".into()
                    }
                })
                .child(SectionCaption::new(title).count(n as u64).rule()),
        );
        for (i, e) in chunk
            .entities
            .iter()
            .enumerate()
            .filter(|(_, e)| unmatched.contains(&e.id) == missing)
        {
            let pending = changes.pending(e);
            let mut caption = if e.name.is_empty() {
                format!("Entity #{}", e.id)
            } else {
                e.name.clone()
            };
            if let Some(name) = pending.name {
                caption.push_str(&format!(" → {name}"));
            }
            let mut item = row()
                .id(("reader-entity", i))
                .debug_selector(move || format!("reader-entity-{i}"))
                .mx_2()
                .px_1()
                .py_1()
                .child(div().size(px(9.)).rounded_full().bg(theme.label(i).fill))
                .child(BODY.apply(div()).flex_1().min_w_0().child(caption.clone()))
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(e.kind.clone()),
                );
            if stage.is_some() && pending.blocked.is_none() && v.merging.is_none() {
                let entity_id = e.id;
                let name = pending.name.unwrap_or(&e.name);
                let ring = crate::ui::interaction::focus_ring(&theme);
                item = item
                    .tab_index(0)
                    .role(gpui::Role::Button)
                    .aria_label(format!("Correct {name} · {} · #{entity_id}", e.kind))
                    .focus_visible(move |style| style.shadow(ring))
                    .cursor_pointer()
                    .hover(move |d| d.bg(theme.raised_2))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.edit_reader_entity(id, entity_id, w, cx);
                    }));
            }
            panel = panel.child(item);
            if pending != Default::default() {
                let status = pending
                    .blocked
                    .map_or_else(|| "Pending".into(), |why| format!("Pending · {why}"));
                panel = panel.child(
                    row()
                        .px_3()
                        .debug_selector(move || format!("reader-pending-{i}"))
                        .child(
                            SMALL
                                .apply(div())
                                .text_color(theme.warn)
                                .child(status.clone()),
                        )
                        .child(
                            Button::new(("reader-review", i), "Review")
                                .aria_label(format!("Review {caption} · {status} · #{}", e.id))
                                .on_click(|_, w, cx| w.dispatch_action(Box::new(Review), cx)),
                        ),
                );
            }
        }
    }
    panel = panel.child(
        SectionCaption::new("Relationships")
            .count(chunk.relationships.len() as u64)
            .rule(),
    );
    for edge in &chunk.relationships {
        panel = panel.child(SMALL.apply(div()).px_3().child(format!(
            "{}  {} → {}",
            chunk.name(edge.start).unwrap_or(""),
            edge.kind,
            chunk.name(edge.end).unwrap_or("")
        )));
    }
    panel
}

fn comparison_controls(v: &Reader, cx: &mut Context<Shell>) -> Div {
    let mut buttons = row().px_3();
    for (id, label, by) in [
        ("reader-compare", "By position", MatchBy::Position),
        ("reader-by-text", "By text", MatchBy::Text),
    ] {
        let mut button = Button::new(id, label);
        if v.comparing == Some(by) {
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

fn other_runs(id: DatabaseId, v: &Reader, cx: &mut Context<Shell>) -> Div {
    let mut panel = column();
    let mut unmatched = vec![];
    for (i, r) in v.results.iter().enumerate() {
        match &r.result {
            Some(Ok(m)) => {
                panel = panel.child(
                    div()
                        .debug_selector(move || format!("reader-run-{i}"))
                        .child(run(i + 1, &r.database, &m.title, &m.extraction, cx)),
                )
            }
            Some(Err(reason)) => unmatched.push((i, &r.database, reason)),
            None => {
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
                        if let Some(v) = s.reader_mut(id) {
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

fn correction(
    doc: &Document,
    form: &CorrectionForm,
    busy: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    if busy {
        return InlineProgress::new("reader-merging", "Reading all links for the merge…")
            .into_any_element();
    }
    let control = |id: &'static str, label: &'static str, action, cx: &mut Context<Shell>| {
        div().debug_selector(move || id.into()).child(
            Button::new(id, label)
                .on_click(cx.listener(move |s, _, _, cx| s.correct_reader(action, cx))),
        )
    };
    let mut body = column()
        .p_2()
        .bg(cx.theme().raised)
        .rounded_md()
        .child(
            SMALL
                .apply(div())
                .child(format!("Correct {}", form.entity.name)),
        )
        .child(form.name.clone())
        .child(
            row()
                .child(control(
                    "reader-rename",
                    "Stage rename",
                    Correction::Rename,
                    cx,
                ))
                .child(control(
                    "reader-unlink",
                    "Remove link",
                    Correction::Unlink,
                    cx,
                ))
                .when(!form.conflicts.contains(&form.entity.id), |d| {
                    d.child(control(
                        "reader-merge",
                        "Merge into…",
                        Correction::PickMerge,
                        cx,
                    ))
                }),
        );
    if form.picking {
        let hint = "Choose the entity to keep. Its values win on conflicts. The merge moves all links and deletes the other node.";
        body = body.child(SMALL.apply(div()).child(hint));
        let mut targets = column()
            .id("reader-merge-targets")
            .max_h(px(180.))
            .overflow_y_scroll();
        let mut choices = BTreeMap::new();
        for e in doc
            .chunks
            .iter()
            .flat_map(|c| &c.entities)
            .filter(|e| e.id != form.entity.id && !form.conflicts.contains(&e.id))
        {
            choices.insert((&e.name, e.id), e);
        }
        if choices.is_empty() {
            targets = targets.child("No other entity is available to merge into.");
        }
        for (i, e) in choices.into_values().enumerate() {
            let to = e.id;
            targets = targets.child(
                div()
                    .debug_selector(move || format!("reader-target-{i}"))
                    .child(
                        Button::new(("reader-target", i), format!("{} · #{}", e.name, to))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.correct_reader(Correction::Merge(to), cx)
                            })),
                    ),
            );
        }
        body = body.child(targets);
    }
    body.into_any_element()
}
