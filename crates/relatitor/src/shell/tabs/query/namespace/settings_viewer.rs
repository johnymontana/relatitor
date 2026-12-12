//! The engine settings viewer: `SHOW SETTINGS`, read-only, with a search
//! field. Each row is a setting's name and value, and its default when the
//! value differs. A preview feature that is on says so with an icon and the
//! words "preview on".

use gpui::{App, Div, div, prelude::*, px};
use relatitor_core::query::show::{EngineSetting, filter_settings};

use super::NamespaceState;
use crate::icons::{Icon, icon};
use crate::theme::Theme;
use crate::typography::{MONO, SMALL};
use crate::ui::section_caption::SectionCaption;

/// How tall the list may grow before it scrolls.
pub const LIST_HEIGHT: f32 = 240.;

/// The words beside a preview feature that is on.
pub const PREVIEW_ON: &str = "preview on";

/// What the viewer says in place of the rows, if anything: while the load
/// runs, when it failed, and when nothing matches the search.
pub fn placeholder(state: &NamespaceState, shown: usize, cx: &App) -> Option<String> {
    if let Some(err) = &state.error {
        return Some(format!("The settings could not be read: {err}"));
    }
    if state.settings.is_empty() {
        return Some(if state.is_loading(cx) {
            "Reading the settings…".to_owned()
        } else {
            "The engine reported no settings.".to_owned()
        });
    }
    (shown == 0).then(|| "No setting matches the search.".to_owned())
}

/// The settings viewer, a section of the namespace popover.
pub fn settings_section(state: &NamespaceState, theme: &Theme, cx: &App) -> Div {
    let shown = filter_settings(&state.settings, state.needle(cx));
    let count = shown.len();
    let rows = shown
        .into_iter()
        .enumerate()
        .map(|(at, setting)| setting_row(at, setting, theme));
    let empty = placeholder(state, count, cx);
    div()
        .debug_selector(|| "engine-settings".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(SectionCaption::new("Engine settings"))
        .child(state.search.clone())
        .child(
            div()
                .id("engine-settings-list")
                .flex()
                .flex_col()
                .max_h(px(LIST_HEIGHT))
                .overflow_y_scroll()
                .children(rows)
                .when_some(empty, |this, text| {
                    this.child(
                        SMALL
                            .apply(div())
                            .debug_selector(|| "engine-settings-empty".into())
                            .py(px(4.))
                            .text_color(theme.muted)
                            .child(text),
                    )
                }),
        )
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Read-only: SHOW SETTINGS, as the engine reports them."),
        )
}

/// One setting: its name, its value, and its default when different.
fn setting_row(at: usize, setting: &EngineSetting, theme: &Theme) -> gpui::AnyElement {
    let value = if setting.value.is_empty() {
        "(empty)".to_owned()
    } else {
        setting.value.clone()
    };
    div()
        .id(("engine-setting", at))
        .debug_selector({
            let name = setting.name.clone();
            move || format!("engine-setting-{name}")
        })
        .flex()
        .flex_col()
        .gap(px(2.))
        .py(px(5.))
        .border_b_1()
        .border_color(theme.line)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    MONO.apply(div())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(setting.name.clone()),
                )
                .child(
                    MONO.apply(div())
                        .flex_none()
                        .max_w(px(140.))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(theme.text)
                        .child(value),
                ),
        )
        .when(setting.preview || setting.is_changed(), |this| {
            this.child(
                SMALL
                    .apply(div())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(theme.muted)
                    .when(setting.preview, |this| {
                        this.child(
                            div()
                                .debug_selector({
                                    let name = setting.name.clone();
                                    move || format!("engine-setting-preview-{name}")
                                })
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(theme.note)
                                .child(icon(Icon::Sparkle).size(px(12.)))
                                .child(PREVIEW_ON),
                        )
                    })
                    .when(setting.is_changed(), |this| {
                        let default = if setting.default_value.is_empty() {
                            "(empty)".to_owned()
                        } else {
                            setting.default_value.clone()
                        };
                        this.child(format!("default {default}"))
                    }),
            )
        })
        .into_any_element()
}
