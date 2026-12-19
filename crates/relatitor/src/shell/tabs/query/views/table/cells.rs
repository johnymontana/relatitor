//! One cell of the result table: its value drawn by type, a chip for a node or
//! a relationship, the selected cell's outline, and the clicks.
//!
//! Every value is drawn by [`ValueView`], compact, except nodes and
//! relationships, which draw a chip: the first label (or the type) on its
//! label colour (ADR-0017), then the caption. The slot comes from
//! `relatitor_core::result::table::label_slots`, so the chip and the graph's
//! circle agree. A relationship's chip is neutral: relationship types have no
//! colour slots. A cell shown whole draws the expanded [`ValueView`].

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, SharedString, WeakEntity, Window, div, prelude::*,
    px,
};
use relatitor_core::result::table::slot_of;
use relatitor_core::result::{CAPTION_KEYS, Map, Node, Relationship, ResultSet, Value};
use relatitor_core::shell::{DatabaseId, Selected};

use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{BODY, SMALL};
use crate::ui::interaction::focus_ring;
use crate::ui::value_view::{COMPACT_CHARS, ValueView, Variant};

use super::{ROW_HEIGHT, ResultTable};

/// What every cell of one frame needs.
pub(super) struct CellContext {
    pub result: Arc<ResultSet>,
    pub score_column: Option<usize>,
    pub order: Rc<Vec<usize>>,
    pub slots: Rc<BTreeMap<String, u32>>,
    pub expanded: Rc<HashSet<(usize, usize)>>,
    /// The selected cell, as (row, column).
    pub selected_cell: Option<(usize, usize)>,
    pub table: WeakEntity<ResultTable>,
    pub shell: WeakEntity<Shell>,
    pub database: DatabaseId,
    pub theme: Rc<Theme>,
}

/// An id for the cell at `shown`, `column`, unique in the table.
fn cell_id(name: &'static str, shown: usize, column: usize) -> ElementId {
    ElementId::NamedInteger(
        name.into(),
        ((shown as u64) << 16) | (column as u64 & 0xffff),
    )
}

/// Whether a value has more to show than one line: a long or several-line
/// string, a collection, a node, a relationship or a path.
pub(super) fn foldable(value: &Value) -> bool {
    match value {
        Value::String(text) => text.contains('\n') || text.chars().nth(COMPACT_CHARS).is_some(),
        Value::List(_)
        | Value::Map(_)
        | Value::Node(_)
        | Value::Relationship(_)
        | Value::Path(_) => true,
        _ => false,
    }
}

/// The cell shown at row `shown`, column `column`.
pub(super) fn cell(
    context: &CellContext,
    shown: usize,
    column: usize,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    let Some(&row) = context.order.get(shown) else {
        return div().into_any_element();
    };
    let Some(value) = context
        .result
        .rows
        .get(row)
        .and_then(|values| values.get(column))
    else {
        return div().into_any_element();
    };
    let theme = &context.theme;
    let expanded = context.expanded.contains(&(row, column));
    let selected = context.selected_cell == Some((row, column));
    let content: AnyElement = if expanded {
        let table = context.table.clone();
        ValueView::new(cell_id("value", shown, column), value.clone())
            .variant(Variant::Expanded)
            .expanded(true)
            .on_toggle(move |_, cx| {
                table
                    .update(cx, |table, cx| table.toggle_expanded(row, column, cx))
                    .ok();
            })
            .into_any_element()
    } else {
        match value {
            Value::Float(score) if context.score_column == Some(column) => {
                let text = relatitor_core::inspect::similar::score_text(*score);
                crate::typography::MONO
                    .apply(div())
                    .id(cell_id("value", shown, column))
                    .role(gpui::Role::Cell)
                    .w_full()
                    .text_right()
                    .text_color(theme.text)
                    .aria_label(text.clone())
                    .child(text)
                    .into_any_element()
            }
            Value::Node(node) => node_chip(context, shown, column, node).into_any_element(),
            Value::Relationship(rel) => {
                relationship_chip(context, shown, column, rel).into_any_element()
            }
            _ => ValueView::new(cell_id("value", shown, column), value.clone()).into_any_element(),
        }
    };
    let content = crate::shell::images::for_value(
        cell_id("cell-image", shown, column),
        &context.shell,
        context.database,
        value,
        expanded,
        content,
    );
    let table = context.table.clone();
    let ring = focus_ring(theme);
    div()
        .id(cell_id("cell", shown, column))
        .debug_selector(move || format!("cell-{shown}-{column}"))
        .w_full()
        .min_w_0()
        .min_h(px(ROW_HEIGHT - 1.))
        .flex()
        .items_center()
        .when(expanded, |this| this.py(px(4.)).items_start())
        .rounded(px(3.))
        .when(selected, |this| this.shadow(ring))
        .on_click(move |event, window, cx| {
            let double = matches!(event, ClickEvent::Mouse(click) if click.down.click_count >= 2);
            let modifiers = event.modifiers();
            table
                .update(cx, |table, cx| {
                    table.click_cell(shown, column, modifiers, double, window, cx)
                })
                .ok();
        })
        .child(content)
        .into_any_element()
}

/// The caption a chip shows after its label: the `name`, `title`, `caption` or
/// `label` property, else the id.
fn caption(properties: &Map, id: i64) -> String {
    CAPTION_KEYS
        .iter()
        .find_map(|key| match properties.get(*key) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_else(|| format!("#{id}"))
}

/// The chip itself: a rounded tag, then the caption, cut to fit.
fn chip(tag: Div, caption: String, theme: &Theme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(tag.flex_none().px(px(6.)).rounded(px(9.)))
        .child(
            BODY.apply(div())
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .text_color(theme.text)
                .child(caption),
        )
}

/// A node: its first label on its label's colour, then its caption. A click
/// selects the node.
fn node_chip(context: &CellContext, shown: usize, column: usize, node: &Node) -> impl IntoElement {
    let theme = &context.theme;
    let colour = theme.label(slot_of(&context.slots, &node.labels) as usize);
    let label: SharedString = match node.labels.first() {
        Some(label) => label.clone().into(),
        None => "No label".into(),
    };
    let tag = SMALL
        .apply(div())
        .bg(colour.fill)
        .text_color(colour.ink)
        .child(label);
    select_on_click(
        context,
        shown,
        column,
        Selected::Node(node.id.to_string().into()),
        chip(tag, caption(&node.properties, node.id), theme),
    )
}

/// A relationship: its type in a neutral outline, then its caption. A click
/// selects the relationship.
fn relationship_chip(
    context: &CellContext,
    shown: usize,
    column: usize,
    rel: &Relationship,
) -> impl IntoElement {
    let theme = &context.theme;
    let tag = SMALL
        .apply(div())
        .border_1()
        .border_color(theme.line_strong)
        .text_color(theme.muted)
        .child(SharedString::from(rel.rel_type.clone()));
    let caption = CAPTION_KEYS
        .iter()
        .find_map(|key| match rel.properties.get(*key) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default();
    select_on_click(
        context,
        shown,
        column,
        Selected::Relationship(rel.id.to_string().into()),
        chip(tag, caption, theme),
    )
}

/// Makes `chip` a button that selects `selected` in the database, and the cell.
fn select_on_click(
    context: &CellContext,
    shown: usize,
    column: usize,
    selected: Selected,
    chip: Div,
) -> impl IntoElement {
    let shell = context.shell.clone();
    let table = context.table.clone();
    let database = context.database;
    let hover = context.theme.line;
    chip.id(cell_id("chip", shown, column))
        .debug_selector(move || format!("chip-{shown}-{column}"))
        .cursor_pointer()
        .rounded(px(9.))
        .hover(move |style| style.bg(hover))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            let modifiers = event.modifiers();
            table
                .update(cx, |table, cx| {
                    table.click_cell(shown, column, modifiers, false, window, cx)
                })
                .ok();
            let selected = selected.clone();
            shell
                .update(cx, |shell, cx| {
                    if (modifiers.shift || modifiers.secondary(cx))
                        && shell.edits.stage(database).is_some()
                    {
                        return;
                    }
                    shell.select_result_element(database, Some(selected), cx)
                })
                .ok();
        })
}
