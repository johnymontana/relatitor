//! A label or a relationship type in the inspector, from the catalog the
//! Overview loads: how many there are, their properties with types, and the
//! indexes and constraints on them. "Counting…" until the catalog is in.
//! Under the head, Show on schema graph and Open in Schema (issue #252).

use gpui::{AnyElement, Context, Div, SharedString, div, prelude::*, px};
use relatitor_core::catalog::{CatalogState, Count, PropertyEntry};
use relatitor_core::inspect::{TypeDetails, type_details};
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{OpenDatabase, Selected};

use super::{chip_slot, label_chip, note, type_chip};
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::key_value::KeyValueRow;
use crate::ui::section_caption::SectionCaption;

/// What a count reads: `30`, `1,024`, or `unknown`.
pub fn count_text(count: Count) -> String {
    match count {
        Count::Known(n) => group_thousands(usize::try_from(n).unwrap_or(usize::MAX)),
        Count::Unknown => "unknown".to_owned(),
    }
}

/// A property's types, and whether it is mandatory: `STRING NOT NULL ·
/// mandatory`.
pub fn property_text(property: &PropertyEntry) -> String {
    let types = if property.types.is_empty() {
        "type unknown".to_owned()
    } else {
        property.types.join(" | ")
    };
    match property.mandatory {
        Some(true) => format!("{types} · mandatory"),
        Some(false) => format!("{types} · optional"),
        None => types,
    }
}

/// Show on schema graph and Open in Schema (issue #252), under the head.
fn links(cx: &mut Context<Shell>) -> Div {
    div()
        .flex()
        .flex_wrap()
        .gap(px(6.))
        .px(px(12.))
        .child(
            div()
                .debug_selector(|| "inspector-show-schema-graph".into())
                .child(
                    Button::new("inspector-show-schema-graph", "Show on schema graph")
                        .icon(Icon::Graph)
                        .on_click(
                            cx.listener(|shell, _, _, cx| shell.show_selected_on_schema_graph(cx)),
                        ),
                ),
        )
        .child(
            div()
                .debug_selector(|| "inspector-open-schema".into())
                .child(
                    Button::new("inspector-open-schema", "Open in Schema")
                        .icon(Icon::Table)
                        .on_click(cx.listener(|shell, _, _, cx| shell.open_selected_in_schema(cx))),
                ),
        )
}

pub fn render(
    db: &OpenDatabase,
    selected: &Selected,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let chip = match selected {
        Selected::Label(name) => label_chip(name, chip_slot(db, std::slice::from_ref(name)), theme),
        other => type_chip(other.key(), theme),
    };
    let head = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .pt(px(8.))
        .child(chip)
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child(selected.kind()),
        );
    let details = db
        .catalog()
        .catalog()
        .and_then(|c| type_details(c, selected));
    let body = match (details, db.catalog()) {
        (Some(details), _) => details_view(&details, theme),
        (None, CatalogState::Loaded(_)) => note(
            format!(
                "No {} is named {}.",
                selected.kind().to_lowercase(),
                selected.key()
            ),
            theme,
        ),
        (None, CatalogState::Failed { error, .. }) => {
            note(format!("The catalog could not be read: {error}"), theme)
        }
        (None, _) => note("Counting…", theme).debug_selector(|| "inspector-counting".into()),
    };
    div()
        .debug_selector(|| "inspector-type".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(head)
        .child(links(cx))
        .child(body)
        .into_any_element()
}

fn details_view(details: &TypeDetails, theme: &Theme) -> Div {
    let line = |name: &str, detail: String| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(2.))
            .child(BODY.apply(div()).flex_none().child(name.to_owned()))
            .child(
                MONO.apply(div())
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.muted)
                    .child(SharedString::from(detail)),
            )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .debug_selector(|| "inspector-type-count".into())
                .child(KeyValueRow::new("count", count_text(details.count)).mono()),
        )
        .child(SectionCaption::new("Properties").count(details.properties.len() as u64))
        .when(details.properties.is_empty(), |this| {
            this.child(note("No properties.", theme))
        })
        .children(details.properties.iter().map(|p| {
            let selector = format!("inspector-type-property-{}", p.name);
            line(&p.name, property_text(p)).debug_selector(move || selector)
        }))
        .child(SectionCaption::new("Indexes").count(details.indexes.len() as u64))
        .when(details.indexes.is_empty(), |this| {
            this.child(note("No indexes.", theme))
        })
        .children(
            details
                .indexes
                .iter()
                .map(|i| line(&i.name, format!("{} · {}", i.kind, i.properties.join(", ")))),
        )
        .child(SectionCaption::new("Constraints").count(details.constraints.len() as u64))
        .when(details.constraints.is_empty(), |this| {
            this.child(note("No constraints.", theme))
        })
        .children(
            details
                .constraints
                .iter()
                .map(|c| line(&c.name, format!("{} · {}", c.kind, c.properties.join(", ")))),
        )
}
