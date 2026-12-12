//! The Overview's lists: labels and relationship types with their counts,
//! and the catalog of indexes (by kind) and constraints.

use std::rc::Rc;

use gpui::{AnyElement, App, SharedString, div, prelude::*, px};
use relatitor_core::catalog::{
    Catalog, CatalogSource, ConstraintEntry, Count, EntityKind, IndexEntry, IndexKind,
    indexes_by_kind,
};

use super::state::ROW_HEIGHT;
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::{BODY, CAPTION, MONO, SMALL};
use crate::ui::list_row::ListRow;
use crate::ui::section_caption::SectionCaption;
use crate::ui::virtual_list::{VirtualList, VirtualListState};

/// How many rows a list shows before it scrolls.
pub const VISIBLE_ROWS: usize = 10;

/// What a label or index covers: `:Person(id)`, `[:KNOWS](since)`, or
/// `:Item(a, b)`.
pub fn target(entity: EntityKind, label: &str, properties: &[String]) -> String {
    let owner = match entity {
        EntityKind::Node => format!(":{label}"),
        EntityKind::Relationship => format!("[:{label}]"),
    };
    format!("{owner}({})", properties.join(", "))
}

/// An index kind as a group heading: `Range`, `Vector`, `HNSW`.
pub fn kind_heading(kind: &IndexKind) -> String {
    let word = kind.to_string();
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => word,
    }
}

fn index_target(index: &IndexEntry) -> String {
    target(
        index.entity,
        &index.labels_or_types.join("|"),
        &index.properties,
    )
}

fn constraint_target(constraint: &ConstraintEntry) -> String {
    target(
        constraint.entity,
        &constraint.label_or_type,
        &constraint.properties,
    )
}

/// A muted line in place of a list that has nothing to show yet.
fn waiting(text: &'static str, cx: &App) -> AnyElement {
    SMALL
        .apply(div())
        .text_color(cx.theme().muted)
        .px(px(12.))
        .py(px(4.))
        .child(text)
        .into_any_element()
}

/// A list of names with counts, in a virtual list as tall as its rows, up to
/// [`VISIBLE_ROWS`].
fn counted_list(
    id: &'static str,
    caption: &'static str,
    lead: Icon,
    rows: Vec<(String, Count)>,
    state: &VirtualListState,
    empty: &'static str,
    cx: &App,
) -> AnyElement {
    let count = rows.len();
    let body = if count == 0 {
        waiting(empty, cx)
    } else {
        let rows = Rc::new(rows);
        let height = ROW_HEIGHT * count.min(VISIBLE_ROWS) as f32;
        div()
            .h(px(height))
            .child(VirtualList::new(id, state, move |ix, _, _| {
                let Some((name, count)) = rows.get(ix) else {
                    return div().into_any_element();
                };
                let row = ListRow::new((id, ix), SharedString::from(name.clone())).icon(lead);
                match count.known() {
                    Some(n) => row.count(n).into_any_element(),
                    None => row.into_any_element(),
                }
            }))
            .into_any_element()
    };
    div()
        .debug_selector(move || format!("overview-{id}"))
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(SectionCaption::new(caption).count(count as u64))
        .child(body)
        .into_any_element()
}

/// Labels and relationship types with their counts.
pub fn labels_and_types(
    catalog: Option<&Catalog>,
    labels: &VirtualListState,
    types: &VirtualListState,
    cx: &App,
) -> AnyElement {
    let (label_rows, type_rows) = match catalog {
        Some(catalog) => (
            catalog
                .labels
                .iter()
                .map(|l| (l.name.clone(), l.count))
                .collect(),
            catalog
                .relationship_types
                .iter()
                .map(|t| (t.name.clone(), t.count))
                .collect(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let loaded = catalog.is_some_and(|c| c.source == CatalogSource::Open);
    let (no_labels, no_types) = if loaded {
        ("No labels.", "No relationship types.")
    } else {
        (
            "Listed once the store is counted.",
            "Listed once the store is counted.",
        )
    };
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(counted_list(
            "labels",
            "Labels",
            Icon::Tag,
            label_rows,
            labels,
            no_labels,
            cx,
        ))
        .child(counted_list(
            "types",
            "Relationship types",
            Icon::Route,
            type_rows,
            types,
            no_types,
            cx,
        ))
        .into_any_element()
}

/// One catalog line: a name and what it covers.
fn entry_row(name: &str, detail: String, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(ROW_HEIGHT))
        .px(px(12.))
        .child(
            BODY.apply(div())
                .flex_none()
                .min_w(px(160.))
                .child(name.to_owned()),
        )
        .child(
            MONO.apply(div())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(theme.muted)
                .child(detail),
        )
        .into_any_element()
}

/// Indexes grouped by kind (range, point, vector, fulltext, then others) and
/// constraints with their kind.
pub fn catalog_entries(catalog: Option<&Catalog>, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let mut indexes = div()
        .debug_selector(|| "overview-indexes".into())
        .flex()
        .flex_col()
        .gap(px(4.));
    let mut constraints = div()
        .debug_selector(|| "overview-constraints".into())
        .flex()
        .flex_col()
        .gap(px(4.));
    // The cold read of a JSON or Markdown codec store lists nothing: its
    // indexes are not "none", they are not known yet (ADR-0037).
    let catalog =
        catalog.filter(|c| !(c.source == CatalogSource::Cold && c.nodes == Count::Unknown));
    match catalog {
        Some(catalog) => {
            indexes =
                indexes.child(SectionCaption::new("Indexes").count(catalog.indexes.len() as u64));
            if catalog.indexes.is_empty() {
                indexes = indexes.child(waiting("No indexes.", cx));
            }
            for (kind, entries) in indexes_by_kind(catalog) {
                indexes = indexes.child(
                    CAPTION
                        .apply(div())
                        .px(px(12.))
                        .pt(px(4.))
                        .text_color(theme.muted)
                        .child(kind_heading(&kind)),
                );
                for index in entries {
                    indexes = indexes.child(entry_row(&index.name, index_target(index), cx));
                }
            }
            constraints = constraints
                .child(SectionCaption::new("Constraints").count(catalog.constraints.len() as u64));
            if catalog.constraints.is_empty() {
                constraints = constraints.child(waiting("No constraints.", cx));
            }
            for constraint in &catalog.constraints {
                let detail = format!("{} · {}", constraint.kind, constraint_target(constraint));
                constraints = constraints.child(entry_row(&constraint.name, detail, cx));
            }
        }
        None => {
            let wait = "Listed once the store's metadata is read.";
            indexes = indexes
                .child(SectionCaption::new("Indexes"))
                .child(waiting(wait, cx));
            constraints = constraints
                .child(SectionCaption::new("Constraints"))
                .child(waiting(wait, cx));
        }
    }
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(indexes)
        .child(constraints)
        .into_any_element()
}
