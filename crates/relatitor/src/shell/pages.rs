//! What fills the shell: the database scope with its header and tab bar, fleet
//! home, settings, and the panels' contents. Each tab's content is in
//! [`super::tabs`]. Until the milestones that build them, each is an empty state
//! that says what is coming and when.

use gpui::{App, Context, Window, div, prelude::*, px};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseTab, Milestone, Mode, Route};

use crate::icons::Icon;
use crate::theme::{self, ActiveTheme, Theme, ThemeState};
use crate::typography::{HEADING, SMALL};
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::switch::Switch;
use crate::ui::tab_bar::{Tab, TabBar, TabBarKind};
use crate::ui::tooltip::Tooltip;

use super::{Shell, Side};

/// The icon of a tab's empty state.
pub fn tab_icon(tab: DatabaseTab) -> Icon {
    match tab {
        DatabaseTab::Overview => Icon::Gauge,
        DatabaseTab::Query => Icon::Code,
        DatabaseTab::Ask => Icon::Ask,
        DatabaseTab::Explore => Icon::Map,
        DatabaseTab::Ontology => Icon::Tag,
        DatabaseTab::Schema => Icon::Table,
        DatabaseTab::Operate => Icon::Server,
    }
}

/// The icon and tone of the mode pill. Editing is a warning: the store can change.
/// Live has the accent, so it is not mistaken for a frozen snapshot (ADR-0006).
pub fn mode_look(mode: Mode) -> (Icon, PillTone) {
    match mode {
        Mode::ReadOnlySnapshot => (Icon::Lock, PillTone::Neutral),
        Mode::ReadOnlyLive => (Icon::Eye, PillTone::Accent),
        Mode::Remote => (Icon::Server, PillTone::Accent),
        Mode::Editing => (Icon::Edit, PillTone::Warning),
    }
}

/// The second pill beside the mode pill while the database is served
/// read-write (ADR-0054).
pub const SERVED_READ_WRITE: &str = "Served read-write";

/// The mode pill's tooltip when a click switches the mode: only a directory
/// store can follow its writer live.
pub fn mode_toggle_tip(mode: Mode) -> &'static str {
    match mode {
        Mode::ReadOnlyLive => "Return to a snapshot",
        _ => "Follow the writer live",
    }
}

/// The title of a placeholder: `Overview arrives in M1 · One database, read-only`.
pub fn arrives(what: &str, milestone: Milestone) -> String {
    format!("{what} arrives in {}", milestone.label())
}

/// A page heading row, as the database header draws its breadcrumb.
fn page_head(theme: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .min_h(px(46.))
        .px(px(16.))
        .py(px(8.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
}

/// The database header: the breadcrumb, whose database name opens the menu of
/// open databases, the mode pill and the panel switches.
fn database_header(
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let route = shell.route();
    let layout = shell.layout();
    let [fleet, _] = route.breadcrumb();
    let (mode_icon, tone) = mode_look(route.mode());
    let sidebar_open = !layout.sidebar.collapsed;
    let inspector_open = !layout.inspector.collapsed;
    // With nothing open there is no store whose mode to show (issue #270).
    let nothing_open = route.workspace().is_empty();
    page_head(&theme)
        .child(
            div()
                .flex()
                .min_w_0()
                .gap(px(4.))
                .whitespace_nowrap()
                .text_color(theme.muted)
                .items_center()
                .child(div().flex_none().child(format!("{fleet} /")))
                // With a database open, the name opens the menu of open
                // databases (issue #166).
                .child(super::database_menu::name_and_menu(shell, window, cx)),
        )
        // Always visible while a database is open: whether the store can
        // change (ADR-0006). A click switches a directory store between a
        // snapshot and following live.
        .when(!nothing_open, |this| {
            let mode = route.mode();
            // A composed graph is a temporary snapshot of several stores.
            let composed = super::home::compose::mode_label(shell);
            let pill = Pill::new(
                "mode",
                composed.clone().unwrap_or_else(|| mode.label().into()),
            )
            .icon(mode_icon)
            .tone(tone);
            let pill = if composed.is_none() && super::open::can_follow_live(route) {
                div()
                    .id("mode-toggle")
                    .debug_selector(|| "mode-toggle".into())
                    .tooltip(Tooltip::text(mode_toggle_tip(mode), None))
                    .child(pill.on_click(cx.listener(|this, _, _, cx| this.toggle_live(cx))))
                    .into_any_element()
            } else {
                pill.into_any_element()
            };
            this.child(
                div()
                    .flex_none()
                    .debug_selector(|| "mode-pill".into())
                    .child(pill),
            )
        })
        .children(super::home::investigation::back_to_results(shell, cx))
        .children(super::edit::control(shell, cx))
        .children(super::edit::bulk::control(shell, cx))
        // A database served read-write by a child the app started: that child
        // holds the writer lease while the app follows it live (ADR-0054).
        .when(
            route
                .workspace()
                .active_id()
                .is_some_and(|id| shell.serve.served_read_write(id)),
            |this| {
                this.child(
                    div().debug_selector(|| "served-read-write".into()).child(
                        Pill::new("served-read-write", SERVED_READ_WRITE)
                            .icon(Icon::Server)
                            .tone(PillTone::Warning),
                    ),
                )
            },
        )
        .child(div().flex_1())
        .when(route.has_sidebar(), |this| {
            this.child(
                Button::icon_only(
                    "toggle-sidebar",
                    Icon::Columns,
                    if sidebar_open {
                        "Hide sidebar"
                    } else {
                        "Show sidebar"
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Side::Left, cx))),
            )
        })
        .child(
            Button::icon_only(
                "toggle-inspector",
                Icon::Info,
                if inspector_open {
                    "Hide inspector"
                } else {
                    "Show inspector"
                },
            )
            .on_click(cx.listener(|this, _, _, cx| this.toggle_panel(Side::Right, cx))),
        )
}

/// The database scope: header, tabs and the selected tab's content
/// ([`super::tabs::content`]).
pub fn database(
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let route = shell.route();
    let tab = route.tab();
    let header = database_header(shell, window, cx);
    // With nothing open the home screen shows, and no tab is active (issue #270).
    let tabs = (!route.workspace().is_empty()).then(|| {
        let bar = DatabaseTab::ALL
            .iter()
            .fold(
                TabBar::new("database-tabs", TabBarKind::Primary),
                |bar, each| bar.tab(Tab::new(each.title())),
            )
            .selected(tab.index())
            .on_select(cx.listener(|this, index: &usize, _, cx| {
                if let Some(tab) = DatabaseTab::from_index(*index) {
                    this.select_tab(tab, cx);
                }
            }));
        div().debug_selector(|| "database-tabs".into()).child(bar)
    });
    let content = super::tabs::content(tab, shell, window, cx);
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(header)
        .children(super::home::compose::bar(shell, cx))
        .children(super::edit::idle_offer(shell, cx))
        .children(super::edit::validation::bar(shell, cx))
        .children(super::edit::review::panel(shell, cx))
        .children(super::edit::bulk::panel(shell, cx))
        .children(super::edit::convert::panel(shell, cx))
        .children(tabs)
        .child(div().flex_1().min_h_0().child(content))
}

/// An empty state in the middle of the space it is given.
pub(super) fn placeholder(state: EmptyState) -> gpui::AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(state)
        .into_any_element()
}

/// The same home as an empty workspace, with any open databases kept.
pub fn fleet(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    super::home::home(shell, cx)
}

/// The theme choices in the order the switch shows them.
pub const THEME_CHOICES: [(ThemeChoice, &str); 3] = [
    (ThemeChoice::Auto, "Auto"),
    (ThemeChoice::Dark, "Dark"),
    (ThemeChoice::Light, "Light"),
];

/// The words under the history switch in Settings.
pub const HISTORY_VALUES_NOTE: &str = "Values can hold secrets; names are always kept.";

/// The Query history section of Settings (issue #29): whether parameter values
/// are kept with each statement. Off by default (#156).
fn history_settings(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let on = shell.history_stores_values();
    let shell_entity = cx.entity().downgrade();
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .pt(px(16.))
        .child(HEADING.text("Query history"))
        .child(
            div()
                .debug_selector(|| "history-values-switch".into())
                .self_start()
                .child(
                    Switch::new("history-values", on)
                        .label("Keep parameter values in history")
                        .disabled(!shell.has_settings_store())
                        .on_change(move |on: &bool, _, cx| {
                            let on = *on;
                            shell_entity
                                .update(cx, |shell, cx| shell.set_history_stores_values(on, cx))
                                .ok();
                        }),
                ),
        )
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child(HISTORY_VALUES_NOTE),
        )
}

/// The settings page: the theme switch, the query history switch and About.
pub fn settings(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let history = history_settings(shell, cx);
    let choice = cx.global::<ThemeState>().choice();
    let selected = THEME_CHOICES
        .iter()
        .position(|(each, _)| *each == choice)
        .unwrap_or(0);
    let switch = THEME_CHOICES
        .iter()
        .fold(
            SegmentedControl::new("theme-switch"),
            |control, (_, label)| control.option(Segment::new(*label)),
        )
        .selected(selected)
        .on_select(|index: &usize, _, cx: &mut App| {
            if let Some((choice, _)) = THEME_CHOICES.get(*index) {
                theme::set_choice(*choice, cx);
            }
        });
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(
            page_head(&theme).child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Settings"),
            ),
        )
        .child(
            div()
                .id("settings-body")
                .track_scroll(shell.palette.settings_scroll())
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(16.))
                .gap(px(8.))
                .child(HEADING.text("Appearance"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .child(div().w(px(80.)).child("Theme"))
                        .child(switch),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Auto follows the system's light or dark appearance."),
                )
                .child(history)
                .child(super::images::settings(shell, cx))
                .child(super::provider_settings::section(shell, cx))
                .child(super::limits::defaults(shell, cx))
                .child(super::about::section())
                // Child SHORTCUTS_ITEM of the body, for Show the keyboard shortcuts.
                .child(super::shortcuts::section(cx)),
        )
}

/// Child indices in the settings scroll handle, after Appearance and history.
pub const IMAGES_ITEM: usize = 4;
pub const MODEL_ITEM: usize = IMAGES_ITEM + 1;
pub const LIMITS_ITEM: usize = MODEL_ITEM + 1;
pub const ABOUT_ITEM: usize = LIMITS_ITEM + 1;
pub const SHORTCUTS_ITEM: usize = ABOUT_ITEM + 1;

/// The sidebar inside Query: the labels, relationship types and saved
/// statements of the database showing (issue #34), then its history (issue
/// #29).
pub fn sidebar(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_col()
        .child(super::tabs::query::sidebar::sections(shell, cx))
        .child(super::tabs::query::history::sidebar_section(shell, cx))
}

/// The global Ask panel shares its conversation with the database tab.
pub fn ask_panel(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_col()
        .child(
            SectionCaption::new("Ask").rule().end(
                Button::icon_only("close-ask", Icon::Close, "Close Ask")
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(cx, Route::toggle_ask))),
            ),
        )
        .min_h_0()
        .size_full()
        .child(super::tabs::ask::panel(shell, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_its_own_icon() {
        let icons: std::collections::HashSet<_> =
            DatabaseTab::ALL.iter().map(|t| tab_icon(*t)).collect();
        assert_eq!(icons.len(), DatabaseTab::ALL.len());
    }

    #[test]
    fn placeholders_name_the_milestone() {
        assert_eq!(
            arrives("Overview", DatabaseTab::Overview.milestone()),
            "Overview arrives in M1 · One database, read-only"
        );
    }

    #[test]
    fn the_mode_pill_carries_an_icon_and_a_word() {
        // Status colours never stand alone (docs/design/tokens.md).
        for mode in Mode::ALL {
            let (_, tone) = mode_look(mode);
            assert!(!mode.label().is_empty());
            assert_eq!(tone == PillTone::Warning, mode == Mode::Editing);
        }
        // Each mode has its own icon and tone (ADR-0006).
        assert_eq!(
            mode_look(Mode::ReadOnlySnapshot),
            (Icon::Lock, PillTone::Neutral)
        );
        assert_eq!(mode_look(Mode::ReadOnlyLive), (Icon::Eye, PillTone::Accent));
        assert_eq!(mode_look(Mode::Editing), (Icon::Edit, PillTone::Warning));
        assert_eq!(
            mode_toggle_tip(Mode::ReadOnlySnapshot),
            "Follow the writer live"
        );
        assert_eq!(mode_toggle_tip(Mode::ReadOnlyLive), "Return to a snapshot");
    }

    #[test]
    fn the_theme_switch_offers_auto_dark_and_light() {
        let labels: Vec<&str> = THEME_CHOICES.iter().map(|(_, l)| *l).collect();
        assert_eq!(labels, ["Auto", "Dark", "Light"]);
    }
}
