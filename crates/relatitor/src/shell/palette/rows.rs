//! How the palette's panel draws its rows: the ranked entries, then the Nodes
//! group (issue #53) with its heading, notices, label headers, hits, pin rows
//! and cap line.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Div, SharedString, Window, div, prelude::*, px};
use relatitor_core::explore::filter::TextMatch;

use super::{
    NOT_AVAILABLE, NodeRow, PANEL_WIDTH, PaletteState, ROW_HEIGHT, SEARCHING, VISIBLE_ROWS,
};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme, with_alpha};
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::interaction::Interaction;
use crate::ui::list_row::row_look;
use crate::ui::popover::popover_panel;
use crate::ui::virtual_list::VirtualList;

/// What one row shows.
enum RowView {
    /// A ranked entry.
    Entry {
        title: SharedString,
        note: Option<SharedString>,
        kind: Option<&'static str>,
        keys: Option<&'static str>,
        enabled: bool,
    },
    /// The Nodes group's heading.
    Heading { searching: bool },
    /// A notice in the Nodes group, with its icon.
    Notice { warning: bool, text: SharedString },
    /// A label's header, its chip in the label's colour slot.
    Label { label: SharedString, slot: u32 },
    /// A hit: its caption, its snippet, its score when it has one.
    Hit {
        caption: SharedString,
        snippet: SharedString,
        score: Option<SharedString>,
    },
    /// Pins the search as a filter.
    Pin { words: SharedString },
    /// The hits stop at a cap.
    Capped { words: SharedString },
}

impl RowView {
    fn pickable(&self) -> bool {
        match self {
            Self::Entry { enabled, .. } => *enabled,
            Self::Hit { .. } | Self::Pin { .. } => true,
            _ => false,
        }
    }
}

/// What a pick in the Nodes group does, taken before the palette closes.
pub(super) enum NodeChoice {
    /// Select the node with this element id, listed under this label.
    Hit(String, String),
    /// Pin this text match on this label in the Explore tab.
    Pin(String, TextMatch),
}

/// The rows the panel draws: the ranked entries, then the Nodes group.
fn row_views(state: &PaletteState) -> Vec<RowView> {
    let mut rows: Vec<RowView> = state
        .ranked
        .iter()
        .map(|&index| {
            let entry = &state.entries[index];
            RowView::Entry {
                title: entry.candidate.title.clone().into(),
                note: entry.note.clone().map(Into::into),
                kind: entry.candidate.kind.word(),
                keys: entry.keys,
                enabled: entry.enabled,
            }
        })
        .collect();
    for row in state.nodes.rows() {
        rows.push(match row {
            NodeRow::Heading { searching } => RowView::Heading {
                searching: *searching,
            },
            NodeRow::Notice { warning, text } => RowView::Notice {
                warning: *warning,
                text: text.clone().into(),
            },
            NodeRow::Label { label, slot } => RowView::Label {
                label: label.clone().into(),
                slot: *slot,
            },
            NodeRow::Hit { hit } => match state.nodes.hit(*hit) {
                Some(hit) => RowView::Hit {
                    caption: hit.caption.clone().into(),
                    snippet: hit.snippet.clone().into(),
                    score: hit
                        .score
                        .map(|score| relatitor_core::search::score_text(score).into()),
                },
                None => RowView::Capped {
                    words: SharedString::default(),
                },
            },
            NodeRow::Pin { words, .. } => RowView::Pin {
                words: words.clone().into(),
            },
            NodeRow::Capped(words) => RowView::Capped {
                words: words.clone().into(),
            },
        });
    }
    rows
}

/// The panel: the ranked rows and the Nodes group, or a line saying nothing
/// matches.
pub(super) fn panel(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let state = &shell.palette;
    let rows: Rc<Vec<RowView>> = Rc::new(row_views(state));
    let selected = state.selected;
    let weak = cx.entity().downgrade();
    let shown = rows.len().min(VISIBLE_ROWS);
    let body = if rows.is_empty() {
        SMALL
            .apply(div())
            .px(px(10.))
            .py(px(6.))
            .text_color(theme.muted)
            .child("Nothing matches")
            .into_any_element()
    } else {
        let row_theme = theme.clone();
        div()
            .h(px(ROW_HEIGHT * shown as f32))
            .child(VirtualList::new(
                "palette-results",
                &state.list,
                move |ix, _, _| {
                    let Some(row) = rows.get(ix) else {
                        return div().into_any_element();
                    };
                    let weak = weak.clone();
                    render_row(ix, row, ix == selected, &row_theme, move |window, cx| {
                        weak.update(cx, |shell, cx| shell.choose_palette(Some(ix), window, cx))
                            .ok();
                    })
                },
            ))
            .into_any_element()
    };
    popover_panel(&theme)
        .debug_selector(|| "command-palette".into())
        .w(px(PANEL_WIDTH))
        .p(px(4.))
        .gap(px(0.))
        .child(body)
        .into_any_element()
}

/// A small muted chip with a word in it, as an entry's kind.
fn kind_chip(word: &'static str, theme: &Theme) -> Div {
    SMALL
        .apply(div())
        .flex_none()
        .px(px(5.))
        .rounded(px(3.))
        .bg(with_alpha(theme.text, 0.06))
        .text_color(theme.muted)
        .child(word)
}

/// A one-line cell that ends in an ellipsis when it is cut.
fn one_line(el: Div) -> Div {
    el.overflow_hidden().text_ellipsis().whitespace_nowrap()
}

fn render_row(
    ix: usize,
    row: &RowView,
    selected: bool,
    theme: &Theme,
    choose: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let pickable = row.pickable();
    let look = row_look(selected, Interaction::Rest, theme);
    let hover = row_look(selected, Interaction::Hover, theme).background;
    let muted = theme.muted;
    let base = BODY
        .apply(div())
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(ROW_HEIGHT))
        .px(px(10.))
        .rounded(px(4.))
        .bg(look.background);
    let element = match row {
        RowView::Entry {
            title,
            note,
            kind,
            keys,
            enabled,
        } => base
            .text_color(if *enabled { theme.text } else { muted })
            .child(one_line(div().flex_none().max_w(px(260.))).child(title.clone()))
            .child(
                one_line(SMALL.apply(div()).flex_1().min_w_0())
                    .text_color(muted)
                    .when_some(note.clone(), |this, note| this.child(note)),
            )
            .when_some(*kind, |this, kind| this.child(kind_chip(kind, theme)))
            .when(!enabled, |this| {
                this.child(
                    SMALL
                        .apply(div())
                        .flex_none()
                        .text_color(muted)
                        .child(NOT_AVAILABLE),
                )
            })
            .when_some(*keys, |this, keys| {
                this.child(MONO.apply(div()).flex_none().text_color(muted).child(keys))
            }),
        RowView::Heading { searching } => base
            .text_color(muted)
            .child(SMALL.apply(div()).flex_1().child("Nodes"))
            .when(*searching, |this| {
                this.child(
                    SMALL
                        .apply(div())
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(icon(Icon::Search).size(px(12.)))
                        .child(SEARCHING),
                )
            }),
        RowView::Notice { warning, text } => base
            .text_color(muted)
            .child(
                div()
                    .flex_none()
                    .text_color(if *warning { theme.warn } else { muted })
                    .child(icon(if *warning { Icon::Warning } else { Icon::Info }).size(px(13.))),
            )
            .child(one_line(SMALL.apply(div()).flex_1().min_w_0()).child(text.clone())),
        RowView::Label { label, slot } => {
            let colour = theme.label(*slot as usize);
            base.child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .px(px(6.))
                    .rounded(px(9.))
                    .bg(colour.fill)
                    .text_color(colour.ink)
                    .child(label.clone()),
            )
        }
        RowView::Hit {
            caption,
            snippet,
            score,
        } => base
            .pl(px(18.))
            .text_color(theme.text)
            .child(one_line(div().flex_none().max_w(px(180.))).child(caption.clone()))
            .child(
                one_line(SMALL.apply(div()).flex_1().min_w_0())
                    .text_color(muted)
                    .child(snippet.clone()),
            )
            .when_some(score.clone(), |this, score| {
                this.child(MONO.apply(div()).flex_none().text_color(muted).child(score))
            }),
        RowView::Pin { words } => base
            .pl(px(18.))
            .text_color(theme.text)
            .child(
                div()
                    .flex_none()
                    .text_color(muted)
                    .child(icon(Icon::Filter).size(px(13.))),
            )
            .child(one_line(SMALL.apply(div()).flex_1().min_w_0()).child(words.clone())),
        RowView::Capped { words } => base
            .text_color(muted)
            .child(SMALL.apply(div()).flex_1().child(words.clone())),
    };
    let element = element
        .id(("palette-row", ix))
        .debug_selector(move || format!("palette-row-{ix}"));
    if pickable {
        element
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_click(move |_, window, cx| choose(window, cx))
            .into_any_element()
    } else {
        element.into_any_element()
    }
}
