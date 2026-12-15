//! Per-result controls for Fleet context search. The owner keeps the results
//! alive, subscribes to the panel's events and drops it on close or completion.

pub(super) mod mapping;
pub(super) mod meaning;

use crate::{
    theme::ActiveTheme,
    typography::{HEADING, SMALL},
    ui::button::{Button, ButtonKind},
};
use gpui::{App, Context, Div, EventEmitter, Window, div, prelude::*, px};
use relatitor_core::{
    fleet::{Row, evidence::Mapping},
    settings::StoreIdentity,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Event {
    Cancel,
    /// None uses generic browsing for this search. It leaves saved roles intact.
    Confirmed(StoreIdentity, Option<Mapping>),
    /// Ask the search screen for a new review, never permission to send text.
    Rerun(StoreIdentity),
}

pub(super) fn row() -> Div {
    div().flex().items_center().flex_wrap().gap_2()
}

fn panel<T: EventEmitter<Event> + 'static>(
    title: &'static str,
    target: &Row,
    busy: bool,
    cx: &mut Context<T>,
) -> Div {
    let theme = cx.theme().clone();
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .gap_2()
        .text_color(theme.text)
        .child(
            row()
                .child(HEADING.text(title))
                .child(target.context_name())
                .child(div().flex_1())
                .child(
                    div().debug_selector(|| "fleet-setup-close".into()).child(
                        Button::new("fleet-setup-close", "Back to results")
                            .disabled(busy)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Event::Cancel))),
                    ),
                ),
        )
        .child(
            SMALL
                .apply(div().id("fleet-setup-path"))
                .flex_none()
                .whitespace_nowrap()
                .overflow_x_scroll()
                .text_color(theme.muted)
                .child(target.path.display().to_string()),
        )
}

fn body(cx: &App) -> gpui::Stateful<Div> {
    div()
        .id("fleet-setup-scroll")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .bg(cx.theme().raised)
        .border_1()
        .border_color(cx.theme().line)
        .rounded(px(6.))
        .p_3()
}

pub(super) fn column() -> Div {
    div().flex().flex_col().min_w_0().gap_2()
}
