//! The engine settings viewer: `SHOW SETTINGS`, read-only, with a search
//! field. Each row is a setting's name and value, and its default when the
//! value differs. A preview feature that is on says so with an icon and the
//! words "preview on".
//!
//! Drawn in the namespace popover (issue #35) and in the Operate tab's
//! "Limits and durability" panel (issue #232). Each keeps its own settings,
//! load and search field, and hands them over as a [`SettingsViewer`].

use gpui::{Div, Entity, div, prelude::*, px};
use relatitor_core::query::show::{EngineSetting, filter_settings};
use relatitor_core::session::SessionError;

use crate::icons::{Icon, icon};
use crate::theme::Theme;
use crate::typography::{MONO, SMALL};
use crate::ui::section_caption::SectionCaption;
use crate::ui::text_input::TextInput;

/// How tall the list may grow in the namespace popover before it scrolls.
pub const LIST_HEIGHT: f32 = 240.;

/// The words beside a preview feature that is on.
pub const PREVIEW_ON: &str = "preview on";

/// What the viewer draws: the settings read, why the read failed, whether it
/// still runs, the search field and its text, and how tall the list may grow.
pub struct SettingsViewer<'a> {
    pub settings: &'a [EngineSetting],
    pub error: Option<&'a SessionError>,
    pub loading: bool,
    pub search: &'a Entity<TextInput>,
    pub needle: &'a str,
    pub max_height: f32,
}

/// What the viewer says in place of the rows, if anything: while the load
/// runs, when it failed, and when nothing matches the search.
pub fn placeholder(viewer: &SettingsViewer<'_>, shown: usize) -> Option<String> {
    if let Some(err) = viewer.error {
        return Some(format!("The settings could not be read: {err}"));
    }
    if viewer.settings.is_empty() {
        return Some(if viewer.loading {
            "Reading the settings…".to_owned()
        } else {
            "The engine reported no settings.".to_owned()
        });
    }
    (shown == 0).then(|| "No setting matches the search.".to_owned())
}

/// The settings viewer: a caption, the search field, the rows and a note.
pub fn settings_section(viewer: SettingsViewer<'_>, theme: &Theme) -> Div {
    let shown = filter_settings(viewer.settings, viewer.needle);
    let count = shown.len();
    let rows = shown
        .into_iter()
        .enumerate()
        .map(|(at, setting)| setting_row(at, setting, theme));
    let empty = placeholder(&viewer, count);
    div()
        .debug_selector(|| "engine-settings".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(SectionCaption::new("Engine settings"))
        .child(viewer.search.clone())
        .child(
            div()
                .id("engine-settings-list")
                .flex()
                .flex_col()
                .max_h(px(viewer.max_height))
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
