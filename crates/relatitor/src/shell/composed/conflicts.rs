//! Review the entire snapshot independently of the canvas and query result.
//! Only the visible summaries and the selected dispute need formatting.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, FocusHandle, Role, Window, div, prelude::*, px, relative};
use relatitor_core::fleet::compose::{Composed, Conflict, ConflictKind, FieldState};
use relatitor_core::fleet::context::source_label;
use relatitor_core::shell::DatabaseId;

use super::{Opened, Shell};
use crate::icons::Icon;
use crate::shell::inspector::sources::{field_gap, field_value};
use crate::theme::ActiveTheme;
use crate::typography::{BODY, SMALL};
use crate::ui::button::Button;
use crate::ui::value_view::SHOW_ALL_CHARS;
use crate::ui::virtual_list::{self, VirtualList, VirtualListState, page_rows};

const ROW_HEIGHT: f32 = 44.;

pub(super) struct Review {
    focus: FocusHandle,
    list: VirtualListState,
    selected: usize,
    detail: Detail,
}

impl Opened {
    fn partial(&self) -> bool {
        self.composed.stores.iter().any(|s| s.exclusion().is_some())
            || self.job.plan.sources.iter().any(|s| !s.labels.is_empty())
    }

    pub(super) fn conflicts_button(&self, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
        let count = self.composed.conflicts().len();
        let coverage = if self.partial() {
            " · Partial coverage"
        } else {
            ""
        };
        let title = format!("Conflicts · {count}{coverage}");
        let (verb, icon) = if self.review.is_some() {
            ("Hide", Icon::ChevronDown)
        } else {
            ("Show", Icon::ChevronRight)
        };
        div()
            .debug_selector(|| "compose-conflicts".into())
            .child(
                Button::new("compose-conflicts", title.clone())
                    .icon(icon)
                    .aria_label(format!(
                        "{title} · {verb} conflicts across the whole snapshot"
                    ))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        let Some(opened) = shell.composed.by_database.get_mut(&id) else {
                            return;
                        };
                        if opened.review.take().is_none() {
                            opened.coverage = None;
                            let focus = cx.focus_handle();
                            if count > 0 {
                                window.focus(&focus, cx);
                            }
                            opened.review = Some(Review {
                                focus,
                                list: VirtualListState::fixed(count, px(ROW_HEIGHT)),
                                selected: 0,
                                detail: Detail::new(&opened.composed, 0),
                            });
                        }
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}

fn select(
    shell: &mut Shell,
    id: DatabaseId,
    index: usize,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let Some(opened) = shell.composed.by_database.get_mut(&id) else {
        return;
    };
    let Some(review) = &mut opened.review else {
        return;
    };
    if index >= review.list.count() {
        return;
    }
    if index != review.selected {
        review.selected = index;
        review.detail = Detail::new(&opened.composed, index);
    }
    window.focus(&review.focus, cx);
    review.list.reveal(index);
    cx.notify();
}

fn navigate<A: gpui::Action>(
    id: DatabaseId,
    index: usize,
    cx: &Context<Shell>,
) -> impl Fn(&A, &mut Window, &mut App) + 'static {
    cx.listener(move |shell, _, window, cx| {
        select(shell, id, index, window, cx);
        cx.stop_propagation();
    })
}

fn summary(conflict: &Conflict) -> String {
    match &conflict.kind {
        ConflictKind::Node { id, property } => format!("#{id} · Property · {property}"),
        ConflictKind::Relationship {
            start,
            end,
            kind,
            property,
        } => {
            format!("#{start} → #{end} · {kind}.{property}")
        }
        ConflictKind::Targets {
            anchor,
            kind,
            incoming,
        } => {
            let side = if *incoming { "starts" } else { "targets" };
            format!("#{anchor} · {kind} · Competing {side}")
        }
    }
}

impl Review {
    pub(super) fn panel(
        &self,
        opened: &Opened,
        id: DatabaseId,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let count = self.list.count();
        if count == 0 {
            let message = if opened.partial() {
                "No conflicts found in the data read. Coverage is incomplete."
            } else {
                "No conflicting values or competing single-target relationships in this snapshot."
            };
            return SMALL
                .apply(div())
                .debug_selector(|| "compose-no-conflicts".into())
                .id("compose-no-conflicts")
                .role(Role::Label)
                .aria_label(message)
                .child(message)
                .into_any_element();
        }
        let selected = self.selected;
        let last = count - 1;
        let page = page_rows(self.list.viewport_height(), ROW_HEIGHT);
        let graph = opened.composed.clone();
        let owner = cx.entity().downgrade();
        let list = VirtualList::new("compose-conflict-list", &self.list, move |i, _, cx| {
            let conflict = &graph.conflicts()[i];
            let text = summary(conflict);
            let theme = cx.theme().clone();
            let owner = owner.clone();
            div()
                .id(("compose-dispute", i))
                .debug_selector(move || format!("compose-dispute-{i}"))
                .role(Role::ListBoxOption)
                .aria_label(format!(
                    "{} of {count} · {} · {text}",
                    i + 1,
                    conflict.caption
                ))
                .aria_selected(i == selected)
                .size_full()
                .flex()
                .flex_col()
                .justify_center()
                .px(px(10.))
                .border_l_2()
                .border_color(theme.line)
                .cursor_pointer()
                .hover(move |style| style.bg(theme.raised))
                .when(i == selected, |d| {
                    d.aria_active_descendant()
                        .border_color(theme.accent)
                        .bg(theme.raised_2)
                })
                .child(BODY.apply(div()).truncate().child(conflict.caption.clone()))
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.warn)
                        .truncate()
                        .child(text),
                )
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |shell, cx| select(shell, id, i, window, cx));
                })
                .into_any_element()
        })
        .accessible(Role::ListBox, "Conflicts across the whole snapshot")
        .track_focus(&self.focus);
        let read = opened.composed_stores().count();
        let total = opened.composed.stores.len();
        let scope = if opened.job.plan.sources.iter().any(|s| !s.labels.is_empty()) {
            " · Selected labels"
        } else {
            ""
        };
        let caption = format!(
            "Whole snapshot · {read} of {total} stores read{scope} · Conflict {} of {count} · ↑ ↓ to review",
            selected + 1
        );
        div()
            .debug_selector(|| "compose-conflict-panel".into())
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(4.))
            .child(SMALL.apply(div()).text_color(theme.muted).child(caption))
            .child(
                div()
                    .flex()
                    .h(px(ROW_HEIGHT * 4.))
                    .gap(px(8.))
                    .child(
                        div()
                            .id("compose-disputes")
                            .w(relative(0.38))
                            .h_full()
                            .min_w_0()
                            .capture_action(navigate::<virtual_list::ScrollUp>(
                                id,
                                selected.saturating_sub(1),
                                cx,
                            ))
                            .capture_action(navigate::<virtual_list::ScrollDown>(
                                id,
                                (selected + 1).min(last),
                                cx,
                            ))
                            .capture_action(navigate::<virtual_list::PageUp>(
                                id,
                                selected.saturating_sub(page),
                                cx,
                            ))
                            .capture_action(navigate::<virtual_list::PageDown>(
                                id,
                                (selected + page).min(last),
                                cx,
                            ))
                            .capture_action(navigate::<virtual_list::ScrollToTop>(id, 0, cx))
                            .capture_action(navigate::<virtual_list::ScrollToBottom>(id, last, cx))
                            .child(list),
                    )
                    .child(self.detail.render()),
            )
            .into_any_element()
    }
}

/// Render long lists of competing values incrementally. A new selection
/// always starts at the top, regardless of how far the old one scrolled.
struct Detail {
    lines: Rc<Vec<Line>>,
    scroll: VirtualListState,
}

enum Line {
    Rule(String),
    Assertion(gpui::SharedString, String),
    Note(String),
}

impl Detail {
    fn new(graph: &Composed, index: usize) -> Self {
        let mut lines = Vec::new();
        if let Some(field) = graph.conflict_evidence(index) {
            let conflict = &graph.conflicts()[index];
            let subject = &conflict.caption;
            let (rule, nodes) = match &conflict.kind {
                ConflictKind::Node { id, property } => (
                    format!("{subject} (#{id}) · {property} differs"),
                    vec![("Record", id)],
                ),
                ConflictKind::Relationship {
                    start,
                    kind,
                    end,
                    property,
                } => (
                    format!("{subject} (#{start} → #{end}) · {kind}.{property} differs"),
                    vec![("Start", start), ("End", end)],
                ),
                ConflictKind::Targets {
                    anchor,
                    kind,
                    incoming,
                } => {
                    let side = if *incoming { "start" } else { "target" };
                    (
                        format!(
                            "{subject} (#{anchor}) · {kind} allows only one {side} · Endpoint names and IDs come from the composed graph"
                        ),
                        vec![("Record", anchor)],
                    )
                }
            };
            lines.push(Line::Rule(rule));
            for (i, state) in field.sources.into_iter().enumerate() {
                let source = &graph.stores[i];
                let name = gpui::SharedString::from(source_label(i, &source.store().name));
                if let FieldState::Supplied(values) = state {
                    lines.extend(
                        values
                            .into_iter()
                            .map(|value| Line::Assertion(name.clone(), value)),
                    );
                } else if state == FieldState::Omitted
                    && matches!(conflict.kind, ConflictKind::Targets { .. })
                {
                    lines.push(Line::Note(format!(
                        "{name} · No such relationship in the selection"
                    )));
                } else if let Some(reason) = field_gap(&state, source) {
                    lines.push(Line::Note(format!("{name} · {reason}")));
                }
            }
            for (label, id) in nodes {
                for reason in graph.matches_for(*id) {
                    lines.push(Line::Note(format!(
                        "{label} match · {} ↔ {} · {}",
                        reason.left, reason.right, reason.reason
                    )));
                }
            }
        }
        Self {
            scroll: VirtualListState::measured(lines.len()),
            lines: Rc::new(lines),
        }
    }

    fn render(&self) -> AnyElement {
        let lines = self.lines.clone();
        div()
            .debug_selector(|| "compose-dispute-detail".into())
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                VirtualList::new("compose-detail", &self.scroll, move |i, _, cx| {
                    let theme = cx.theme();
                    let row = div()
                        .py(px(3.))
                        .px(px(8.))
                        .id(("compose-detail-row", i))
                        .role(Role::Label);
                    match &lines[i] {
                        Line::Rule(text) => row
                            .aria_label(text.clone())
                            .text_color(theme.warn)
                            .child(BODY.text(text.clone())),
                        Line::Assertion(name, value) => {
                            let value = field_value(value.clone(), SHOW_ALL_CHARS);
                            row.aria_label(format!("{name} = {value}"))
                                .flex()
                                .items_start()
                                .flex_wrap()
                                .gap_x(px(12.))
                                .child(
                                    SMALL
                                        .apply(div())
                                        .text_color(theme.accent)
                                        .child(name.clone()),
                                )
                                .child(BODY.text(format!("= {value}")))
                        }
                        Line::Note(text) => row
                            .aria_label(text.clone())
                            .text_color(theme.muted)
                            .child(SMALL.text(text.clone())),
                    }
                    .into_any_element()
                })
                .accessible(Role::List, "Evidence for the selected conflict"),
            )
            .into_any_element()
    }
}
