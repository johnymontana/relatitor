//! A relationship in the inspector: its type, its start and end nodes as
//! chips (a click selects the node), and its properties.

use gpui::{AnyElement, Context, Div, div, prelude::*, px};
use relatitor_core::result;
use relatitor_core::shell::OpenDatabase;

use super::state::Details;
use super::{caption, chip_slot, label_chip, note, type_chip};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, SMALL};
use crate::ui::button::Button;
use crate::ui::key_value::KeyValueRow;

pub fn render(shell: &Shell, db: &OpenDatabase, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let id = db.id();
    let Some(state) = shell.inspector.get(id) else {
        return note("Reading the relationship…", &theme).into_any_element();
    };
    let (rel, ends) = match state.details() {
        Details::Relationship(d) => (&d.relationship, Some(d)),
        Details::Loading {
            relationship: Some(r),
            ..
        } => (r, None),
        other => {
            let words = match other {
                Details::NotFound => "This relationship is not in the store.".to_owned(),
                Details::Failed(why) => format!("The relationship could not be read: {why}"),
                _ => "Reading the relationship…".to_owned(),
            };
            return div()
                .debug_selector(|| "inspector-relationship-waiting".into())
                .child(note(words, &theme))
                .into_any_element();
        }
    };
    let ends_view = match ends {
        Some(d) => div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(end_row(
                "start",
                "inspector-start",
                db,
                &d.start,
                &theme,
                cx,
            ))
            .child(end_row("end", "inspector-end", db, &d.end, &theme, cx)),
        None => note("Reading its ends…", &theme),
    };
    div()
        .debug_selector(|| "inspector-relationship".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .pt(px(8.))
                .child(type_chip(&rel.rel_type, &theme)),
        )
        .child(KeyValueRow::new("element id", rel.id.to_string()).mono())
        .child(ends_view)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .px(px(12.))
                .child(
                    Button::new("inspector-copy-json", "Copy as JSON")
                        .icon(Icon::Copy)
                        .on_click(cx.listener(|shell, _, _, cx| shell.inspector_copy_json(cx))),
                )
                .child(
                    Button::new("inspector-copy-cypher", "Copy Cypher")
                        .icon(Icon::Code)
                        .on_click(cx.listener(|shell, _, _, cx| shell.inspector_copy_cypher(cx))),
                )
                .child(super::node::open_in_query_button(cx)),
        )
        .children(super::sources::render(
            shell,
            id,
            super::sources::Element::Relationship(rel),
            &theme,
        ))
        .child(
            super::fields::render(shell, db, state, cx).unwrap_or_else(|| {
                super::node::properties(
                    id,
                    state.cells.cells(),
                    &rel.properties,
                    None,
                    &state.open_values,
                    &theme,
                    cx,
                )
            }),
        )
        .into_any_element()
}

/// One end: what it is, its label chip and caption. A click selects it, and
/// adds both ends and the relationship to the Query graph if missing.
fn end_row(
    which: &'static str,
    selector: &'static str,
    db: &OpenDatabase,
    node: &result::Node,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    let id = db.id();
    let label = node.labels.first().cloned();
    let slot = chip_slot(db, &node.labels);
    div().child(
        BODY.apply(div().id(selector))
            .debug_selector(move || selector.into())
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(2.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.raised_2))
            .child(
                SMALL
                    .apply(div())
                    .w(px(40.))
                    .flex_none()
                    .text_color(theme.muted)
                    .child(which),
            )
            .when_some(label, |this, label| {
                this.child(label_chip(&label, slot, theme))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.text)
                    .child(caption(node)),
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                // The relationship the inspector shows when clicked.
                let Some(Details::Relationship(details)) =
                    shell.inspector.get(id).map(|state| state.details())
                else {
                    return;
                };
                let details = details.clone();
                let (go, other) = if which == "start" {
                    (&details.start, &details.end)
                } else {
                    (&details.end, &details.start)
                };
                shell.inspector_go_to(
                    id,
                    go,
                    std::slice::from_ref(other),
                    std::slice::from_ref(&details.relationship),
                    cx,
                )
            })),
    )
}
