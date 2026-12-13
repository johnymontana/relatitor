//! Several selected elements: a count and a list of what each is. A click on
//! one narrows the selection to it.

use std::rc::Rc;

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::graph::GraphModel;
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{DatabaseTab, OpenDatabase, Selected, SelectedElements};

use super::state::{ROW_HEIGHT, VISIBLE_ROWS};
use super::{chip_slot, label_chip, note, type_chip};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::{BODY, HEADING, SMALL};
use crate::ui::virtual_list::VirtualList;

/// The count above the list: `12 selected`.
pub fn count_title(n: usize) -> String {
    format!("{} selected", group_thousands(n))
}

/// What one row of the list shows: the element's kind, its first label (for a
/// node on a graph the window holds) and its caption or id.
#[derive(Debug, Clone, PartialEq)]
pub struct ManyRow {
    pub selected: Selected,
    pub label: Option<(String, u32)>,
    pub text: String,
}

/// The graphs a row looks its element up in, in order: the graph of the tab
/// showing, when that tab draws one (Overview, Query, Explore), then the Query
/// graph. So a box selection on the Explore Graph lens finds its nodes, and an
/// element only in the last Query result still shows.
pub(super) fn row_graphs(db: &OpenDatabase) -> [Option<&GraphModel>; 2] {
    let tab = db.tab();
    let showing = tab.shows_graph().then(|| db.graph(tab)).flatten();
    let query = (tab != DatabaseTab::Query)
        .then(|| db.graph(DatabaseTab::Query))
        .flatten();
    [showing, query]
}

/// The rows of the list, from the graph of the tab showing, else the Query
/// graph, where one holds the element.
pub fn many_rows(db: &OpenDatabase, elements: &SelectedElements) -> Vec<ManyRow> {
    let graphs = row_graphs(db);
    let graphs = || graphs.iter().flatten();
    elements
        .items()
        .iter()
        .map(|selected| {
            let (label, text) = match selected {
                Selected::Node(id) => match graphs().find_map(|m| m.node(id)) {
                    Some(node) => (
                        node.labels
                            .first()
                            .map(|l| (l.clone(), chip_slot(db, &node.labels))),
                        node.caption.clone(),
                    ),
                    None => (None, format!("#{id}")),
                },
                Selected::Relationship(id) => match graphs().find_map(|m| m.relationship(id)) {
                    Some(rel) => (None, format!("{} #{id}", rel.rel_type)),
                    None => (None, format!("#{id}")),
                },
                Selected::Label(name) | Selected::RelationshipType(name) => (None, name.clone()),
            };
            ManyRow {
                selected: selected.clone(),
                label,
                text,
            }
        })
        .collect()
}

pub fn render(
    shell: &Shell,
    db: &OpenDatabase,
    elements: &SelectedElements,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let id = db.id();
    let Some(state) = shell.inspector.get(id) else {
        return note(count_title(elements.len()), &theme).into_any_element();
    };
    let rows = Rc::new(many_rows(db, elements));
    let height = ROW_HEIGHT * rows.len().min(VISIBLE_ROWS * 2) as f32;
    let row_theme = theme.clone();
    let shell_entity = cx.entity().downgrade();
    let list = VirtualList::new("inspector-many", &state.many, move |ix, _, _| {
        let Some(row) = rows.get(ix) else {
            return div().into_any_element();
        };
        let theme = &row_theme;
        let shell = shell_entity.clone();
        let narrow = row.selected.clone();
        BODY.apply(div().id(("inspector-many-row", ix)))
            .debug_selector(move || format!("inspector-many-{ix}"))
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.raised_2))
            .child(
                SMALL
                    .apply(div())
                    .w(px(80.))
                    .flex_none()
                    .text_color(theme.muted)
                    .child(row.selected.kind()),
            )
            .when_some(row.label.clone(), |this, (label, slot)| {
                this.child(label_chip(&label, slot, theme))
            })
            .when(
                matches!(row.selected, Selected::RelationshipType(_)),
                |this| this.child(type_chip(row.selected.key(), theme)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.text)
                    .child(row.text.clone()),
            )
            .on_click(move |_, _, cx| {
                let narrow = narrow.clone();
                shell
                    .update(cx, |shell, cx| {
                        if let Some(db) = shell.route.workspace_mut().get_mut(id) {
                            db.select(Some(narrow));
                        }
                        cx.notify();
                    })
                    .ok();
            })
            .into_any_element()
    });
    div()
        .debug_selector(|| "inspector-many".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            HEADING
                .apply(div())
                .debug_selector(|| "inspector-many-count".into())
                .px(px(12.))
                .pt(px(8.))
                .text_color(theme.text)
                .child(count_title(elements.len())),
        )
        .child(note("Select one to see it here.", &theme))
        .child(div().h(px(height)).child(list))
        .into_any_element()
}
