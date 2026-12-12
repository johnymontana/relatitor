//! The Labels and Relationship types sections of the Query sidebar: one row
//! per label or type from the catalog, with its count as the Overview shows
//! it, and its properties under a chevron.

use gpui::{AnyElement, ClickEvent, Context, SharedString, Window, div, prelude::*, px};
use relatitor_core::catalog::{CatalogState, Count, PropertyEntry};
use relatitor_core::graph::style::label_slot;
use relatitor_core::query::sample::{
    label_insert_text, property_insert_text, relationship_type_insert_text,
};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenDatabase};

use super::SidebarState;
use crate::icons::Icon;
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::Interaction;
use crate::ui::button::Button;
use crate::ui::interaction::Interactive;
use crate::ui::list_row::{ListRow, row_look};
use crate::ui::section_caption::SectionCaption;

/// What the sections say while the store is counted, as the Overview says it.
pub const COUNTING: &str = "Counting…";

/// The glyph before a relationship type, as the style panel writes one.
pub const TYPE_GLYPH: &str = "→";

/// Whether a row is a label or a relationship type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Label,
    Type,
}

impl EntryKind {
    fn name(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Type => "type",
        }
    }
}

/// One label or type as the sidebar lists it, worked out from the catalog.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryRow {
    pub name: String,
    /// The count the row shows: the catalog's count when it is known, as the
    /// Overview's row is given it. `None` draws no count.
    pub count: Option<u64>,
    pub properties: Vec<PropertyEntry>,
}

/// The rows of the labels and of the relationship types in `state`'s
/// catalog, in the catalog's order. Empty before the catalog is read.
pub fn entry_rows(state: &CatalogState) -> (Vec<EntryRow>, Vec<EntryRow>) {
    let Some(catalog) = state.catalog() else {
        return (Vec::new(), Vec::new());
    };
    let row = |name: &str, count: Count, properties: &[PropertyEntry]| EntryRow {
        name: name.to_owned(),
        count: count.known(),
        properties: properties.to_vec(),
    };
    (
        catalog
            .labels
            .iter()
            .map(|l| row(&l.name, l.count, &l.properties))
            .collect(),
        catalog
            .relationship_types
            .iter()
            .map(|t| row(&t.name, t.count, &t.properties))
            .collect(),
    )
}

/// What a property row says after its name: its types, `STRING, INTEGER`.
pub fn property_types(property: &PropertyEntry) -> String {
    property.types.join(", ")
}

/// The words of a load that failed. The error names what went wrong in
/// Relate's words.
pub fn failed_words(error: &impl std::fmt::Display) -> String {
    format!("The counts could not be read: {error}")
}

fn muted_line(text: impl Into<SharedString>, theme: &Theme) -> AnyElement {
    SMALL
        .apply(div())
        .px(px(12.))
        .pb(px(4.))
        .text_color(theme.muted)
        .child(text.into())
        .into_any_element()
}

/// The Labels and Relationship types sections for `db`.
pub fn sections(
    db: &OpenDatabase,
    sidebar: Option<&SidebarState>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let id = db.id();
    let state = db.catalog();
    let (labels, types) = entry_rows(state);
    // What sits above the rows while the catalog is not loaded.
    let status: Option<AnyElement> = match state {
        CatalogState::Loaded(_) => None,
        CatalogState::Failed { error, .. } => Some(
            div()
                .debug_selector(|| "sidebar-catalog-failed".into())
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(12.))
                .pb(px(6.))
                .child(
                    SMALL
                        .apply(div())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(theme.warn)
                        .child(crate::icons::icon(Icon::Warning).size(px(12.)))
                        .child(failed_words(error)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Reload it from the Overview."),
                )
                .child(div().child(
                    Button::new("sidebar-show-overview", "Show Overview").on_click(
                        cx.listener(|shell, _, _, cx| shell.select_tab(DatabaseTab::Overview, cx)),
                    ),
                ))
                .into_any_element(),
        ),
        CatalogState::NotRead | CatalogState::Cold(_) => Some(
            div()
                .debug_selector(|| "sidebar-counting".into())
                .child(muted_line(COUNTING, &theme))
                .into_any_element(),
        ),
    };
    let colours = db.label_colours();
    let empty = |what: &'static str| {
        if state.catalog().is_some() {
            Some(muted_line(what, &theme))
        } else {
            None
        }
    };
    let label_children: Vec<AnyElement> = labels
        .iter()
        .enumerate()
        .map(|(ix, row)| {
            let slot = label_slot(colours, std::slice::from_ref(&row.name));
            let dot = theme.label(slot as usize).fill;
            let open = sidebar.is_some_and(|s| s.open_labels.contains(&row.name));
            entry(id, EntryKind::Label, ix, row, Some(dot), open, &theme, cx)
        })
        .collect();
    let type_children: Vec<AnyElement> = types
        .iter()
        .enumerate()
        .map(|(ix, row)| {
            let open = sidebar.is_some_and(|s| s.open_types.contains(&row.name));
            entry(id, EntryKind::Type, ix, row, None, open, &theme, cx)
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .debug_selector(|| "sidebar-labels".into())
                .flex()
                .flex_col()
                .child(SectionCaption::new("Labels").count(labels.len() as u64))
                .children(status)
                .children(labels.is_empty().then(|| empty("No labels.")).flatten())
                .children(label_children),
        )
        .child(
            div()
                .debug_selector(|| "sidebar-types".into())
                .flex()
                .flex_col()
                .child(SectionCaption::new("Relationship types").count(types.len() as u64))
                .children(
                    types
                        .is_empty()
                        .then(|| empty("No relationship types."))
                        .flatten(),
                )
                .children(type_children),
        )
        .into_any_element()
}

/// One label or type: the chevron, then the row, then its properties when
/// open.
#[allow(clippy::too_many_arguments)]
fn entry(
    id: DatabaseId,
    kind: EntryKind,
    ix: usize,
    row: &EntryRow,
    dot: Option<gpui::Rgba>,
    open: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let which = kind.name();
    let name = row.name.clone();
    let chevron = {
        let name = name.clone();
        div()
            .debug_selector(move || format!("sidebar-{which}-chevron-{ix}"))
            .flex_none()
            .child(
                Button::icon_only(
                    (SharedString::from(format!("sidebar-{which}-chevron")), ix),
                    if open {
                        Icon::ChevronDown
                    } else {
                        Icon::ChevronRight
                    },
                    if open {
                        "Hide properties"
                    } else {
                        "Show properties"
                    },
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.toggle_sidebar_entry(id, &name, kind == EntryKind::Type, cx)
                })),
            )
    };
    let label: SharedString = match kind {
        EntryKind::Label => row.name.clone().into(),
        EntryKind::Type => format!("{TYPE_GLYPH} {}", row.name).into(),
    };
    let mut list_row = ListRow::new(
        (SharedString::from(format!("sidebar-{which}-row")), ix),
        label,
    )
    .on_click({
        let name = name.clone();
        cx.listener(move |shell, event: &ClickEvent, window, cx| {
            on_entry_click(shell, id, kind, &name, event, window, cx)
        })
    });
    if let Some(dot) = dot {
        list_row = list_row.dot(dot);
    }
    if let Some(count) = row.count {
        list_row = list_row.count(count);
    }
    let line = div()
        .debug_selector(move || format!("sidebar-{which}-{ix}"))
        .flex()
        .items_center()
        .pl(px(4.))
        .pr(px(4.))
        .child(chevron)
        .child(div().flex_1().min_w_0().child(list_row));
    let properties = open.then(|| properties(id, kind, ix, &row.properties, theme, cx));
    div()
        .flex()
        .flex_col()
        .child(line)
        .children(properties)
        .into_any_element()
}

/// A click on a label or type: Option-click inserts it at the cursor, a
/// plain click runs its sample.
fn on_entry_click(
    shell: &mut Shell,
    id: DatabaseId,
    kind: EntryKind,
    name: &str,
    event: &ClickEvent,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    match (kind, event.modifiers().alt) {
        (EntryKind::Label, true) => {
            shell.insert_in_editor(id, &label_insert_text(name), window, cx)
        }
        (EntryKind::Type, true) => {
            shell.insert_in_editor(id, &relationship_type_insert_text(name), window, cx)
        }
        (EntryKind::Label, false) => shell.run_label_sample(id, name, cx),
        (EntryKind::Type, false) => shell.run_type_sample(id, name, cx),
    }
}

/// The properties of an open label or type: the name in Fira Code, then its
/// types, muted. A click inserts the name at the cursor.
fn properties(
    id: DatabaseId,
    kind: EntryKind,
    ix: usize,
    properties: &[PropertyEntry],
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let which = kind.name();
    if properties.is_empty() {
        return div()
            .pl(px(28.))
            .child(muted_line("No properties.", theme))
            .into_any_element();
    }
    let rows: Vec<AnyElement> = properties
        .iter()
        .enumerate()
        .map(|(at, property)| {
            let text = property_insert_text(&property.name);
            let element = div()
                .id((SharedString::from(format!("sidebar-{which}-{ix}-prop")), at))
                .debug_selector(move || format!("sidebar-{which}-{ix}-prop-{at}"))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(24.))
                .ml(px(32.))
                .mr(px(4.))
                .px(px(8.))
                .rounded(px(4.))
                .border_1()
                .child(
                    MONO.apply(div())
                        .flex_none()
                        .max_w(px(160.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(property.name.clone()),
                )
                .child(
                    SMALL
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(theme.muted)
                        .child(property_types(property)),
                );
            Interactive::Live
                .apply(
                    element,
                    |state: Interaction| row_look(false, state, theme),
                    theme,
                )
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.insert_in_editor(id, &text, window, cx)
                }))
                .into_any_element()
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .pb(px(4.))
        .children(rows)
        .into_any_element()
}
