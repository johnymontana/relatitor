//! A node in the inspector: label chips and caption, the element id, the
//! actions, the properties drawn by type, and the relationships grouped by
//! type and direction.

use std::cell::OnceCell;
use std::rc::Rc;

use gpui::{AnyElement, Context, Div, ElementId, SharedString, Window, div, prelude::*, px};
use relatitor_core::inspect::Neighbour;
use relatitor_core::inspect::expand::ExpandRequest;
use relatitor_core::result::{self, Map, Value, group_thousands};
use relatitor_core::session::StoreForm;
use relatitor_core::shell::{DatabaseId, OpenDatabase};
use relatitor_core::vectors::identical_pairs;

use super::state::{Details, GroupView, ROW_HEIGHT, RelRow, VISIBLE_ROWS, relationship_rows};
use super::{caption, chip_slot, label_chip, note, similar};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, HEADING, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::key_value::{KEY_WIDTH, KeyValueRow};
use crate::ui::section_caption::SectionCaption;
use crate::ui::tooltip::Tooltip;
use crate::ui::value_view::{ValueView, Variant};
use crate::ui::virtual_list::VirtualList;

/// The words a group's heading shows: `→ LINKS` or `← OWNS`.
pub fn group_title(group: &GroupView) -> String {
    let arrow = if group.group.outgoing { "→" } else { "←" };
    format!("{arrow} {}", group.group.rel_type)
}

/// The words of a Show more row: `Show more · 450 more`, or `Loading…`.
pub fn more_text(group: &GroupView, loading: bool) -> String {
    if loading {
        "Loading…".to_owned()
    } else {
        format!(
            "Show more · {} more",
            group_thousands(group.remaining() as usize)
        )
    }
}

pub fn render(
    shell: &Shell,
    db: &OpenDatabase,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let id = db.id();
    let Some(state) = shell.inspector.get(id) else {
        return note("Reading the node…", &theme).into_any_element();
    };
    // Borrowed, not cloned: the panel is drawn every frame.
    let Some(node) = shown_node(state.details()) else {
        let words = match state.details() {
            Details::NotFound => "This node is not in the store.".to_owned(),
            Details::Failed(why) => format!("The node could not be read: {why}"),
            _ => "Reading the node…".to_owned(),
        };
        return div()
            .debug_selector(|| "inspector-node-waiting".into())
            .child(note(words, &theme))
            .into_any_element();
    };
    let loaded = matches!(state.details(), Details::Node(_));
    div()
        .debug_selector(|| "inspector-node".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(header(db, node, &theme))
        .child(KeyValueRow::new("element id", node.id.to_string()).mono())
        .child(actions(db, node, cx))
        .children(super::sources::render(
            shell,
            id,
            super::sources::Element::Node(node),
            &theme,
        ))
        .children(similar::render(shell, id, node, &theme, cx))
        .child(
            super::fields::render(shell, db, state, cx).unwrap_or_else(|| {
                properties(
                    id,
                    state.cells.cells(),
                    &node.properties,
                    state.cells.vault_body(db, &node.properties),
                    &state.open_values,
                    &theme,
                    cx,
                )
            }),
        )
        .child(relationships(shell, db, node, loaded, &theme, cx))
        .into_any_element()
}

/// The node the inspector shows: the one read, or the one taken from the
/// result while it is read.
fn shown_node(details: &Details) -> Option<&result::Node> {
    match details {
        Details::Node(details) => Some(&details.node),
        Details::Loading { node: Some(n), .. } => Some(n),
        _ => None,
    }
}

/// The properties of the element the inspector shows: a node's, or a
/// relationship's.
fn shown_properties(details: &Details) -> Option<&Map> {
    match details {
        Details::Relationship(d) => Some(&d.relationship.properties),
        Details::Loading {
            relationship: Some(r),
            ..
        } => Some(&r.properties),
        other => shown_node(other).map(|n| &n.properties),
    }
}

/// One property row's key and value. The value is shared, so drawing a row
/// counts a reference rather than copying the value.
pub(super) struct PropertyCell {
    pub key: SharedString,
    pub value: Rc<Value>,
}

/// The property rows of the node the inspector shows, made once per read
/// rather than once per frame (issue #242).
#[derive(Default)]
pub(super) struct PropertyCells {
    /// The node the cells were made from.
    node: Option<i64>,
    cells: Rc<[PropertyCell]>,
    /// Share long note text between frames. Other nodes need no copy.
    body: OnceCell<SharedString>,
    /// Formatted once for this selection in a temporary composed graph.
    pub(super) evidence: OnceCell<Vec<super::sources::Field>>,
}

impl PropertyCells {
    /// The cells of `properties`, in the map's order.
    pub(super) fn from_map(properties: &Map) -> Self {
        Self {
            node: None,
            cells: cells_of(properties),
            body: OnceCell::new(),
            evidence: OnceCell::new(),
        }
    }

    /// Makes the cells of `node` again, unless they already hold its
    /// properties.
    pub(super) fn sync(&mut self, node: &result::Node) {
        let same = self.node == Some(node.id)
            && self.cells.len() == node.properties.len()
            && self
                .cells
                .iter()
                .zip(&node.properties)
                .all(|(cell, (key, value))| &*cell.key == key.as_str() && *cell.value == *value);
        if !same {
            self.node = Some(node.id);
            self.cells = cells_of(&node.properties);
            self.body.take();
            self.evidence.take();
        }
    }

    fn vault_body(&self, db: &OpenDatabase, properties: &Map) -> Option<SharedString> {
        if db.session()?.store().form != StoreForm::MarkdownVault {
            return None;
        }
        let Value::String(text) = properties.get("body")? else {
            return None;
        };
        Some(self.body.get_or_init(|| text.clone().into()).clone())
    }

    pub(super) fn cells(&self) -> &[PropertyCell] {
        &self.cells
    }
}

fn cells_of(properties: &Map) -> Rc<[PropertyCell]> {
    properties
        .iter()
        .map(|(key, value)| PropertyCell {
            key: SharedString::from(key.clone()),
            value: Rc::new(value.clone()),
        })
        .collect()
}

impl Shell {
    /// Copies the value of property `key` of the element database `id`'s
    /// inspector shows, as it is now: a read again between drawing and the
    /// click copies the new value (issue #242).
    pub(super) fn inspector_copy_property(
        &mut self,
        id: DatabaseId,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = super::fields::proposed(self, id, key)
            .or_else(|| {
                self.inspector
                    .get(id)
                    .and_then(|state| shown_properties(state.details()))
                    .and_then(|properties| properties.get(key))
            })
            .map(result::table::cell_text)
        else {
            return;
        };
        self.inspector_copy(text, &format!("the value of {key}"), cx);
    }
}

/// Label chips and the caption.
fn header(db: &OpenDatabase, node: &result::Node, theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(px(12.))
        .pt(px(8.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(node.labels.iter().map(|label| {
                    label_chip(label, chip_slot(db, std::slice::from_ref(label)), theme)
                }))
                .when(node.labels.is_empty(), |this| {
                    this.child(SMALL.apply(div()).text_color(theme.muted).child("No label"))
                }),
        )
        .child(
            HEADING
                .apply(div())
                .debug_selector(|| "inspector-caption".into())
                .text_color(theme.text)
                .child(caption(node)),
        )
}

/// The Find similar button (issue #52): on when a vector index covers one of
/// the node's labels, otherwise off with the reason on hover.
fn find_similar_button(db: &OpenDatabase, node: &result::Node, cx: &mut Context<Shell>) -> Div {
    let id = db.id();
    let node_id = node.id;
    let choices = similar::choices_for(db, &node.labels);
    let button = Button::new("inspector-find-similar", "Find similar").icon(Icon::Vectors);
    match similar::disabled_reason(choices.as_deref()) {
        Some(why) => div().child(
            div()
                .id("inspector-find-similar-tip")
                .debug_selector(|| "inspector-find-similar".into())
                .tooltip(Tooltip::text(why, None))
                .child(button.disabled(true)),
        ),
        None => {
            div()
                .debug_selector(|| "inspector-find-similar".into())
                .child(button.on_click(
                    cx.listener(move |shell, _, _, cx| shell.find_similar(id, node_id, cx)),
                ))
        }
    }
}

fn actions(db: &OpenDatabase, node: &result::Node, cx: &mut Context<Shell>) -> Div {
    let id = db.id();
    let node_id = node.id;
    div()
        .flex()
        .flex_wrap()
        .gap(px(6.))
        .px(px(12.))
        .child(
            div().debug_selector(|| "inspector-expand".into()).child(
                Button::new("inspector-expand", "Expand neighbours")
                    .icon(Icon::Expand)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.expand_node(id, ExpandRequest::all(node_id), cx)
                    })),
            ),
        )
        .child(find_similar_button(db, node, cx))
        .child(
            div().debug_selector(|| "inspector-copy-json".into()).child(
                Button::new("inspector-copy-json", "Copy as JSON")
                    .icon(Icon::Copy)
                    .on_click(cx.listener(|shell, _, _, cx| shell.inspector_copy_json(cx))),
            ),
        )
        .child(
            div()
                .debug_selector(|| "inspector-copy-cypher".into())
                .child(
                    Button::new("inspector-copy-cypher", "Copy Cypher")
                        .icon(Icon::Code)
                        .on_click(cx.listener(|shell, _, _, cx| shell.inspector_copy_cypher(cx))),
                ),
        )
        .child(open_in_query_button(cx))
}

/// Open in Query (issue #243), beside Copy Cypher, for a node and a
/// relationship.
pub(super) fn open_in_query_button(cx: &mut Context<Shell>) -> Div {
    div()
        .debug_selector(|| "inspector-open-in-query".into())
        .child(
            Button::new("inspector-open-in-query", "Open in Query")
                .icon(Icon::Code)
                .on_click(cx.listener(|shell, _, _, cx| shell.inspector_open_in_query(cx))),
        )
}

/// The note under the properties when two vector properties hold the same
/// values (ADR-0019).
pub fn identical_notes(properties: &Map) -> Vec<String> {
    let pairs: Vec<(&str, &Value)> = properties.iter().map(|(k, v)| (k.as_str(), v)).collect();
    identical_pairs(&pairs)
        .into_iter()
        .map(|(a, b)| format!("{a} and {b} hold the same vector."))
        .collect()
}

/// One row per property: its key, its value drawn by type, and Copy. `cells`
/// are the rows of `properties`, in its order; the notes read the map.
pub(super) fn properties(
    id: DatabaseId,
    cells: &[PropertyCell],
    properties: &Map,
    body: Option<SharedString>,
    open: &std::collections::HashSet<String>,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(SectionCaption::new("Properties").count(cells.len() as u64))
        .when(cells.is_empty(), |this| {
            this.child(note("No properties.", theme))
        })
        .children({
            let rows: Vec<Div> = cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| body.is_none() || &*cell.key != "body")
                .map(|(i, cell)| property_row(id, i, cell, open.contains(&*cell.key), theme, cx))
                .collect();
            rows
        })
        .children(vector_notes(properties, theme))
        .when_some(body, |d, text| {
            // Plain text, including Markdown syntax. No URLs are loaded.
            d.child(
                div()
                    .debug_selector(|| "inspector-vault-body".into())
                    .flex()
                    .flex_col()
                    .flex_none()
                    .gap(px(6.))
                    .child(
                        SectionCaption::new("Note body").end(
                            Button::icon_only("copy-vault-body", Icon::Copy, "Copy note body")
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    shell.inspector_copy_property(id, "body", cx);
                                })),
                        ),
                    )
                    .child(BODY.apply(div()).px(px(12.)).child(text)),
            )
        })
}

pub(super) fn vector_notes<'a>(
    properties: &Map,
    theme: &'a Theme,
) -> impl Iterator<Item = Div> + 'a {
    identical_notes(properties).into_iter().map(move |text| {
        div()
            .debug_selector(|| "inspector-identical".into())
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .text_color(theme.muted)
            .child(icon(Icon::Info).size(px(13.)))
            .child(SMALL.apply(div()).child(text))
    })
}

pub(super) fn property_row(
    id: DatabaseId,
    index: usize,
    cell: &PropertyCell,
    expanded: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    let key = &cell.key;
    let selector = format!("inspector-property-{key}");
    let copy_selector = format!("inspector-copy-value-{key}");
    let toggle_key = key.clone();
    // The copy text is made on the click, from the value then shown.
    let copy_key = key.clone();
    let shell = cx.entity().downgrade();
    // The default value column holds roughly sixteen characters. Bound
    // this check even for very large texts, which ValueView folds (#555).
    let stack = matches!(cell.value.as_ref(), Value::String(text)
        if text.chars().nth(16).is_some() || text.contains('\n'));
    let label = SMALL
        .apply(div())
        .font_family(MONO.face.family())
        .truncate()
        .text_color(theme.muted)
        .child(key.clone());
    let value = div()
        .debug_selector(|| format!("inspector-property-value-{key}"))
        .min_w_0()
        .child(crate::shell::images::for_value(
            ElementId::named_usize("inspector-image", index),
            &shell,
            id,
            &cell.value,
            true,
            ValueView::new(
                ElementId::named_usize("inspector-value", index),
                cell.value.clone(),
            )
            .variant(Variant::Expanded)
            .expanded(expanded)
            .on_toggle({
                let shell = shell.clone();
                move |_, cx| {
                    shell
                        .update(cx, |shell, cx| {
                            shell.inspector_toggle_value(id, &toggle_key, cx)
                        })
                        .ok();
                }
            })
            .into_any_element(),
        ));
    let copy =
        div()
            .debug_selector(move || copy_selector)
            .flex_none()
            .child(
                Button::icon_only(
                    ElementId::named_usize("inspector-copy-value", index),
                    Icon::Copy,
                    format!("Copy value of {key}"),
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.inspector_copy_property(id, &copy_key, cx)
                })),
            );
    let row = div()
        .debug_selector(move || selector)
        .flex()
        .px(px(12.))
        .py(px(2.));
    if stack {
        row.flex_col()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(label.flex_1().min_w_0())
                    .child(copy),
            )
            .child(value)
    } else {
        row.items_start()
            .gap(px(10.))
            .child(label.w(px(KEY_WIDTH)).flex_none())
            .child(value.flex_1())
            .child(copy)
    }
}

/// What one row of the relationship list draws, worked out before the list
/// is drawn so the row closure owns it.
enum RowData {
    Header {
        g: usize,
        title: String,
        count: u64,
        open: bool,
        /// What the group's Expand button reads (issue #33).
        expand: ExpandRequest,
    },
    Neighbour {
        neighbour: Neighbour,
        arrow: &'static str,
        slot: u32,
    },
    More {
        g: usize,
        text: String,
        loading: bool,
    },
    /// Why the last page of group `g` could not be read (issue #248), or,
    /// when `again`, why its out-of-date rows could not be read again (issue
    /// #271).
    MoreError { g: usize, why: String, again: bool },
    /// Group `g`'s rows are out of date (issue #271).
    Stale { g: usize, text: String },
}

/// The words of the line under Show more when a page could not be read.
pub fn more_error_text(why: &str) -> String {
    format!("Could not read more: {why}")
}

/// The words of the line under an out-of-date group's row when its rows
/// could not be read again (issue #271).
pub fn reload_error_text(why: &str) -> String {
    format!("Could not read again: {why}")
}

/// The words of the row under an out-of-date group's heading (issue #271):
/// while its rows are read again, and after a read again failed, when they
/// wait for the next.
pub fn stale_text(reading: bool, failed: bool) -> &'static str {
    match (reading, failed) {
        (true, _) => "Out of date · reading again…",
        (false, true) => "Out of date",
        (false, false) => "Out of date · waiting to read again",
    }
}

fn relationships(
    shell: &Shell,
    db: &OpenDatabase,
    node: &result::Node,
    loaded: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> Div {
    let id = db.id();
    let Some(state) = shell.inspector.get(id) else {
        return div();
    };
    let heading = SectionCaption::new("Relationships");
    if !loaded {
        return div()
            .flex()
            .flex_col()
            .child(heading)
            .child(note("Reading relationships…", theme));
    }
    let groups = state.groups();
    let total: u64 = groups.iter().map(|g| g.group.count).sum();
    if groups.is_empty() {
        return div()
            .flex()
            .flex_col()
            .child(heading.count(0))
            .child(note("No relationships.", theme));
    }
    let failed = state.page_error.as_ref().map(|(g, _)| *g);
    let rows: Vec<RowData> = relationship_rows(groups, failed)
        .into_iter()
        .map(|row| match row {
            RelRow::Header(g) => RowData::Header {
                g,
                title: group_title(&groups[g]),
                count: groups[g].group.count,
                open: groups[g].open,
                expand: ExpandRequest::group(
                    node.id,
                    &groups[g].group.rel_type,
                    groups[g].group.outgoing,
                ),
            },
            RelRow::Neighbour(g, n) => {
                let neighbour = groups[g].loaded[n].clone();
                let slot = chip_slot(db, &neighbour.node.labels);
                RowData::Neighbour {
                    neighbour,
                    arrow: if groups[g].group.outgoing {
                        "→"
                    } else {
                        "←"
                    },
                    slot,
                }
            }
            RelRow::More(g) => {
                let loading = state.loading_group() == Some(g);
                RowData::More {
                    g,
                    text: more_text(&groups[g], loading),
                    loading,
                }
            }
            RelRow::MoreError(g) => RowData::MoreError {
                g,
                why: state
                    .page_error
                    .as_ref()
                    .map(|(_, why)| why.clone())
                    .unwrap_or_default(),
                again: groups[g].stale,
            },
            RelRow::Stale(g) => RowData::Stale {
                g,
                text: stale_text(state.loading_group() == Some(g), failed == Some(g)).to_owned(),
            },
        })
        .collect();
    let height = ROW_HEIGHT * rows.len().min(VISIBLE_ROWS) as f32;
    let rows = Rc::new(rows);
    let row_theme = theme.clone();
    let shell_entity = cx.entity().downgrade();
    let list = VirtualList::new("inspector-relationships", &state.rows, move |ix, _, _| {
        let Some(row) = rows.get(ix) else {
            return div().into_any_element();
        };
        let theme = &row_theme;
        let shell = shell_entity.clone();
        let base = |el: gpui::Stateful<Div>| {
            BODY.apply(el)
                .h(px(ROW_HEIGHT))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .cursor_pointer()
                .hover(|s| s.bg(theme.raised_2))
        };
        match row {
            RowData::Header {
                g,
                title,
                count,
                open,
                expand,
            } => {
                let g = *g;
                let request = expand.clone();
                let expand_shell = shell.clone();
                base(div().id(("inspector-group", g)))
                    .debug_selector(move || format!("inspector-group-{g}"))
                    .text_color(theme.text)
                    .child(
                        icon(if *open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        })
                        .size(px(13.)),
                    )
                    .child(div().flex_1().min_w_0().child(title.clone()))
                    .child(
                        MONO.apply(div())
                            .text_color(theme.muted)
                            .child(group_thousands(*count as usize)),
                    )
                    .child(
                        div()
                            .id(("inspector-group-expand", g))
                            .debug_selector(move || format!("inspector-group-expand-{g}"))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .rounded(px(4.))
                            .text_color(theme.muted)
                            .hover(|s| s.bg(theme.raised).text_color(theme.text))
                            .tooltip(Tooltip::text(format!("Expand {title} in the graph"), None))
                            .child(icon(Icon::Expand).size(px(13.)))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let request = request.clone();
                                expand_shell
                                    .update(cx, |shell, cx| shell.expand_node(id, request, cx))
                                    .ok();
                            }),
                    )
                    .on_click(move |_, _, cx| {
                        shell
                            .update(cx, |shell, cx| shell.inspector_toggle_group(id, g, cx))
                            .ok();
                    })
                    .into_any_element()
            }
            RowData::Neighbour {
                neighbour,
                arrow,
                slot,
            } => {
                let rel = neighbour.relationship.id;
                let label = neighbour.node.labels.first().cloned();
                let caption = caption(&neighbour.node);
                let go = neighbour.clone();
                base(div().id(("inspector-neighbour", rel as u64 as usize)))
                    .debug_selector(move || format!("inspector-neighbour-{rel}"))
                    .pl(px(28.))
                    .child(SMALL.apply(div()).text_color(theme.muted).child(*arrow))
                    .when_some(label, |this, label| {
                        this.child(label_chip(&label, *slot, theme))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(theme.text)
                            .child(caption),
                    )
                    .on_click(move |_, _, cx| {
                        let (node, rel) = (go.node.clone(), go.relationship.clone());
                        shell
                            .update(cx, |shell, cx| {
                                // The node shown is looked up on the click,
                                // not cloned into every row each frame.
                                let from: Vec<result::Node> = shell
                                    .inspector
                                    .get(id)
                                    .and_then(|state| shown_node(state.details()))
                                    .cloned()
                                    .into_iter()
                                    .collect();
                                shell.inspector_go_to(id, &node, &from, &[rel], cx)
                            })
                            .ok();
                    })
                    .into_any_element()
            }
            RowData::More { g, text, loading } => {
                let g = *g;
                let loading = *loading;
                base(div().id(("inspector-more", g)))
                    .debug_selector(move || format!("inspector-more-{g}"))
                    .pl(px(28.))
                    .text_color(theme.accent)
                    .child(text.clone())
                    .when(!loading, |this| {
                        this.on_click(move |_, _, cx| {
                            shell
                                .update(cx, |shell, cx| shell.inspector_show_more(id, g, cx))
                                .ok();
                        })
                    })
                    .into_any_element()
            }
            RowData::Stale { g, text } => {
                let g = *g;
                // Words, not colour alone, say the rows may be old.
                SMALL
                    .apply(div().id(("inspector-stale", g)))
                    .debug_selector(move || format!("inspector-stale-{g}"))
                    .h(px(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .pl(px(28.))
                    .pr(px(12.))
                    .text_color(theme.muted)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(text.clone()),
                    )
                    .into_any_element()
            }
            RowData::MoreError { g, why, again } => {
                let g = *g;
                let text = if *again {
                    reload_error_text(why)
                } else {
                    more_error_text(why)
                };
                // A status colour carries an icon and words (ADR-0016). A
                // long message is cut on the row and shown whole on hover.
                SMALL
                    .apply(div().id(("inspector-more-error", g)))
                    .debug_selector(move || format!("inspector-more-error-{g}"))
                    .h(px(ROW_HEIGHT))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(28.))
                    .pr(px(12.))
                    .text_color(theme.warn)
                    .tooltip(Tooltip::text(text.clone(), None))
                    .child(div().flex_none().child(icon(Icon::Warning).size(px(13.))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(text),
                    )
                    .into_any_element()
            }
        }
    });
    div()
        .flex()
        .flex_col()
        .debug_selector(|| "inspector-relationships".into())
        .child(heading.count(total))
        .child(div().h(px(height)).child(list))
}
