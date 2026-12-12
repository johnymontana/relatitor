//! What fills the shell: the database scope with its header and tabs, fleet home,
//! settings, and the panels' contents. Until the milestones that build them, each
//! is an empty state that says what is coming and when.

use gpui::{App, Context, SharedString, div, prelude::*, px};
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::{DatabaseTab, Milestone, Mode, Route, ShellLayout};

use crate::icons::Icon;
use crate::theme::{self, ActiveTheme, Theme, ThemeState};
use crate::typography::{HEADING, SMALL};
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::key_value::KeyValueRow;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::section_caption::SectionCaption;
use crate::ui::segmented::{Segment, SegmentedControl};
use crate::ui::tab_bar::{Tab, TabBar, TabBarKind};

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
pub fn mode_look(mode: Mode) -> (Icon, PillTone) {
    match mode {
        Mode::ReadOnlySnapshot => (Icon::Lock, PillTone::Neutral),
        Mode::ReadOnlyLive => (Icon::Eye, PillTone::Neutral),
        Mode::Editing => (Icon::Edit, PillTone::Warning),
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

/// The database header: the breadcrumb, the mode pill and the panel switches.
fn database_header(
    route: &Route,
    layout: &ShellLayout,
    cx: &mut Context<Shell>,
) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let [fleet, name] = route.breadcrumb();
    let (mode_icon, tone) = mode_look(route.mode());
    let sidebar_open = !layout.sidebar.collapsed;
    let inspector_open = !layout.inspector.collapsed;
    page_head(&theme)
        .child(
            div()
                .flex()
                .min_w_0()
                .gap(px(4.))
                .whitespace_nowrap()
                .text_color(theme.muted)
                .child(format!("{fleet} /"))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .text_ellipsis()
                        .overflow_hidden()
                        .child(name.to_owned()),
                ),
        )
        // Always visible: whether the store can change (ADR-0006).
        .child(
            Pill::new("mode", route.mode().label())
                .icon(mode_icon)
                .tone(tone),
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

/// The database scope: header, tabs and the selected tab's content.
pub fn database(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let route = shell.route();
    let tab = route.tab();
    let header = database_header(route, shell.layout(), cx);
    let tabs = DatabaseTab::ALL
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
    let content = match (tab, &shell.graph) {
        (DatabaseTab::Query, Some(graph)) => div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .px(px(16.))
                    .py(px(6.))
                    .text_color(theme.muted)
                    .border_b_1()
                    .border_color(theme.line)
                    .child(format!(
                        "{}. The graph below is a sample.",
                        arrives("The query workspace", tab.milestone())
                    )),
            )
            .child(div().flex_1().min_h_0().child(graph.clone()))
            .into_any_element(),
        _ => placeholder(
            EmptyState::new(tab_icon(tab), arrives(tab.title(), tab.milestone()))
                .message(tab.summary()),
        ),
    };
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(header)
        .child(tabs)
        .child(div().flex_1().min_h_0().child(content))
}

/// An empty state in the middle of the space it is given.
fn placeholder(state: EmptyState) -> gpui::AnyElement {
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(state)
        .into_any_element()
}

/// Fleet home, until M5 builds it.
pub fn fleet(theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .size_full()
        .child(page_head(theme).child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("Fleet")))
        .child(div().flex_1().min_h_0().child(placeholder(
            EmptyState::new(Icon::Home, arrives("Fleet home", Milestone::M5)).message(
                "Every Relate database on this device, found through watched folders and recents.",
            ),
        )))
}

/// The theme choices in the order the switch shows them.
pub const THEME_CHOICES: [(ThemeChoice, &str); 3] = [
    (ThemeChoice::Auto, "Auto"),
    (ThemeChoice::Dark, "Dark"),
    (ThemeChoice::Light, "Light"),
];

/// The settings page: for now, the theme switch.
pub fn settings(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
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
                ),
        )
}

/// The sidebar inside Query, until M1 fills it.
pub fn sidebar(theme: &Theme) -> impl IntoElement + use<> {
    let muted = theme.muted;
    let section = |title: &'static str, what: &'static str| {
        div()
            .flex()
            .flex_col()
            .child(SectionCaption::new(title))
            .child(
                SMALL
                    .apply(div())
                    .px(px(12.))
                    .pb(px(4.))
                    .text_color(muted)
                    .child(SharedString::from(arrives(what, Milestone::M1))),
            )
    };
    div()
        .flex()
        .flex_col()
        .child(section("Labels", "Labels with counts"))
        .child(section("Relationship types", "Types with counts"))
        .child(section("Saved queries", "Saved queries"))
        .child(section("History", "Query history"))
}

/// The inspector: the selected element, or what selecting one will show.
pub fn inspector(route: &Route) -> impl IntoElement {
    let body = match route.selection() {
        Some(selected) => div()
            .flex()
            .flex_col()
            .child(SectionCaption::new(format!(
                "Selected {}",
                selected.kind().to_lowercase()
            )))
            .child(KeyValueRow::new("id", selected.key().to_owned()).mono())
            .child(
                SMALL
                    .apply(div())
                    .px(px(12.))
                    .pt(px(8.))
                    .child(arrives("Properties and actions", Milestone::M1)),
            )
            .into_any_element(),
        None => div()
            .pt(px(24.))
            .child(
                EmptyState::new(Icon::Info, "Nothing selected").message(format!(
                    "Select a node, relationship or type to see it here. {}.",
                    arrives("The inspector", Milestone::M1)
                )),
            )
            .into_any_element(),
    };
    div()
        .flex()
        .flex_col()
        .child(SectionCaption::new("Inspector").rule())
        .child(body)
}

/// The global Ask panel, until M3 builds it.
pub fn ask_panel(cx: &mut Context<Shell>) -> impl IntoElement + use<> {
    div()
        .flex()
        .flex_col()
        .child(
            SectionCaption::new("Ask").rule().end(
                Button::icon_only("close-ask", Icon::Close, "Close Ask")
                    .on_click(cx.listener(|this, _, _, cx| this.navigate(cx, Route::toggle_ask))),
            ),
        )
        .child(
            div().pt(px(24.)).child(
                EmptyState::new(Icon::Ask, arrives("The Ask panel", Milestone::M3))
                    .message("Ask a question about your databases in words, from any screen."),
            ),
        )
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
        assert_eq!(mode_look(Mode::ReadOnlySnapshot).0, Icon::Lock);
    }

    #[test]
    fn the_theme_switch_offers_auto_dark_and_light() {
        let labels: Vec<&str> = THEME_CHOICES.iter().map(|(_, l)| *l).collect();
        assert_eq!(labels, ["Auto", "Dark", "Light"]);
    }
}
