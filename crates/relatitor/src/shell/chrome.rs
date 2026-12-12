//! The title bar and the rail: the parts of the shell that are always there.

use gpui::{AnyElement, Context, ElementId, MouseButton, SharedString, div, img, prelude::*, px};
use relatitor_core::about::APP_NAME;
use relatitor_core::engine::ENGINE_VERSION;
use relatitor_core::shell::{RAIL_WIDTH, Route, Scope};

use crate::assets::APP_ICON;
use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::ui::button::{HOVER_MIX, PRESSED_MIX};
use crate::ui::interaction::{Interaction, Interactive, Look};
use crate::ui::tooltip::Tooltip;

use super::{Shell, registry};

/// The height of the title bar.
pub const TITLE_BAR_HEIGHT: f32 = 36.;

/// Room left at the start of the title bar for the window buttons that macOS
/// draws over it.
const TRAFFIC_LIGHTS_WIDTH: f32 = 78.;

/// Where macOS draws the window buttons, from the window's top-left corner, so
/// they sit in the middle of the title bar.
pub const TRAFFIC_LIGHTS_POSITION: (f32, f32) = (12., 11.);

/// The words on the engine version item of the status bar, such as
/// `Relate v1.6.0`.
pub fn engine_label() -> String {
    format!("Relate v{ENGINE_VERSION}")
}

/// The title bar: the app icon and name and the search field, which is the
/// command palette's input (`search`, from [`super::palette::search`]). The
/// engine version is on the status bar (ADR-0049).
///
/// On macOS the window's own title bar is hidden and this one takes its place:
/// it moves the window when dragged and zooms it on a double-click, and leaves
/// room for the window buttons. Elsewhere the system title bar stays and this
/// row sits under it.
pub fn title_bar(search: AnyElement, theme: &Theme) -> impl IntoElement {
    let mac = cfg!(target_os = "macos");
    div()
        .id("title-bar")
        .debug_selector(|| "title-bar".into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.))
        .h(px(TITLE_BAR_HEIGHT))
        .px(px(12.))
        .when(mac, |this| {
            this.pl(px(TRAFFIC_LIGHTS_WIDTH)).on_mouse_down(
                MouseButton::Left,
                |event, window, _| {
                    if event.click_count >= 2 {
                        window.titlebar_double_click();
                    } else {
                        window.start_window_move();
                    }
                },
            )
        })
        .bg(theme.chrome)
        .border_b_1()
        .border_color(theme.line)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.))
                .child(img(APP_ICON).size(px(16.)).flex_none())
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(SharedString::new_static(APP_NAME)),
                ),
        )
        .child(
            div().flex().flex_1().min_w_0().justify_center().child(
                // Presses in the field place the caret; they must not move the window.
                div()
                    .w(px(380.))
                    .min_w(px(160.))
                    .flex_shrink(1.)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(search),
            ),
        )
}

/// The colours of a rail item. The item for what is showing sits on a raised
/// fill in the accent colour.
pub fn rail_look(on: bool, state: Interaction, theme: &Theme) -> Look {
    let clear = with_alpha(theme.text, 0.);
    let rest = if on {
        Look::new(theme.raised_2, theme.accent, clear)
    } else {
        Look::new(clear, theme.muted, clear)
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            background: if on {
                mix(theme.raised_2, theme.text, HOVER_MIX)
            } else {
                with_alpha(theme.text, 0.06)
            },
            text: if on { theme.accent } else { theme.text },
            ..rest
        },
        Interaction::Pressed => Look {
            background: if on {
                mix(theme.raised_2, theme.text, PRESSED_MIX)
            } else {
                with_alpha(theme.text, 0.12)
            },
            text: if on { theme.accent } else { theme.text },
            ..rest
        },
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

/// One item of the rail.
struct RailItem {
    /// The element id, also its debug selector for tests.
    id: &'static str,
    icon: Icon,
    /// Its name, shown as a tooltip.
    label: &'static str,
    shortcut: Option<&'static str>,
    /// Whether it stands for what is showing.
    on: bool,
    /// What pressing it does.
    go: fn(&mut Route),
}

impl RailItem {
    fn render(self, theme: &Theme, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
        let (id, on, go) = (self.id, self.on, self.go);
        let element = div()
            .id(ElementId::Name(id.into()))
            .debug_selector(move || id.into())
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.))
            .rounded(px(7.))
            .border_1()
            .child(icon(self.icon).size(px(17.)));
        Interactive::Live
            .apply(element, |state| rail_look(on, state, theme), theme)
            .tooltip(Tooltip::text(self.label, self.shortcut))
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(cx, go)))
    }
}

/// The rail: fleet home, the current database and Ask at the top, settings at the
/// bottom.
pub fn rail(route: &Route, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let scope = route.scope();
    let top = [
        RailItem {
            id: "rail-fleet",
            icon: Icon::Home,
            label: "Fleet home",
            shortcut: None,
            on: scope == Scope::Fleet,
            go: Route::show_fleet,
        },
        RailItem {
            id: "rail-database",
            icon: Icon::Database,
            label: "Current database",
            shortcut: None,
            on: scope == Scope::Database,
            go: Route::show_database,
        },
        RailItem {
            id: "rail-ask",
            icon: Icon::Ask,
            label: "Ask",
            shortcut: None,
            on: route.ask_open(),
            go: Route::toggle_ask,
        },
    ];
    let settings = RailItem {
        id: "rail-settings",
        icon: Icon::Settings,
        label: "Settings",
        shortcut: registry().shortcut_label("shell.show_settings"),
        on: scope == Scope::Settings,
        go: Route::show_settings,
    };
    let top: Vec<_> = top
        .into_iter()
        .map(|item| item.render(&theme, cx).into_any_element())
        .collect();
    div()
        .id("rail")
        .flex()
        .flex_col()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .py(px(10.))
        .w(px(RAIL_WIDTH))
        .bg(theme.chrome)
        .border_r_1()
        .border_color(theme.line)
        .children(top)
        .child(div().flex_1())
        .child(settings.render(&theme, cx))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn every_rail_item_shows_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for on in [false, true] {
                assert_states_differ(&format!("rail item, on {on}"), |state| {
                    rail_look(on, state, &theme)
                });
            }
        }
    }

    #[test]
    fn the_item_for_what_is_showing_is_in_the_accent() {
        for theme in [Theme::dark(), Theme::light()] {
            let on = rail_look(true, Interaction::Rest, &theme);
            let off = rail_look(false, Interaction::Rest, &theme);
            assert_eq!(on.text, theme.accent);
            assert_eq!(on.background, theme.raised_2);
            assert_eq!(off.text, theme.muted);
            assert_eq!(off.background.a, 0.);
        }
    }

    #[test]
    fn the_engine_pill_names_the_engine_version() {
        assert_eq!(engine_label(), format!("Relate v{ENGINE_VERSION}"));
        assert!(engine_label().starts_with("Relate v1."));
    }
}
