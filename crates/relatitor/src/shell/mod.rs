//! The app shell: the frame every screen lives in (`docs/design/screens.md`,
//! "Shell").
//!
//! ```text
//! ┌──────────────────────────────── title bar: icon, name, search ──────┐
//! │rail│ sidebar │ database header: breadcrumb, mode pill  │ inspector  │
//! │    │ (Query) │ tabs: Overview Query Ask Explore ...    │ or Ask     │
//! │    │         │ the tab's content                       │            │
//! ├────┴─────────┴─────────────────────────────────────────┴────────────┤
//! │ status bar: a message                            engine version ... │
//! └─────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! [`Shell`] is the main window's root view. What it shows is one [`Route`] from
//! the core; how big the window and panels are is one [`ShellLayout`], also from
//! the core, saved in the app settings so sizes survive a restart.
//!
//! Keys. Tab and Shift-Tab walk the controls (the root is a focus scope), and
//! Enter or Space presses the focused one, so every tab and rail item is reachable
//! from the keyboard. Command shortcuts switch tabs and toggle panels; they carry a
//! modifier and are global (ADR-0010), so they work while the graph page has the
//! keyboard. The arrow keys move a focused panel edge, bound only in the
//! divider's key context.
//!
//! Actions. Every action the app can run is registered in [`registry`], with its
//! id, title, shortcuts and what it maps to in Relate; [`key_bindings`] is built
//! from it.

mod chrome;
mod pages;
mod panel;
mod registry;
mod status_bar;

use std::time::Duration;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, KeyBinding, Subscription, Task, Window, actions,
    div, prelude::*,
};
use relatitor_core::settings::SettingsStore;
use relatitor_core::shell::{
    DatabaseTab, INSPECTOR, Rect, RightPanel, Route, SIDEBAR, Scope, Selected, ShellLayout,
    WindowPlacement, fit_panels,
};

use crate::graph::GraphSurface;
use crate::graph::bridge::FromPage;
use crate::theme::ActiveTheme;
use crate::typography::BODY;
use crate::ui::{self, search_field::SearchField, text_input::TextInput};

pub use chrome::TRAFFIC_LIGHTS_POSITION;
pub use panel::Side;
#[allow(unused_imports)] // The palette (issue #36) is the first user outside the shell.
pub use registry::{
    ActionEntry, ActionRegistry, ActionScope, MapsTo, Provider, RegistryError, Shortcut, registry,
};
#[allow(unused_imports)] // Issues #88 and #137 are the first users outside the shell.
pub use status_bar::{StatusBar, StatusItem, StatusItemError, StatusMessage};

actions!(
    shell,
    [
        /// Show the Overview tab.
        ShowOverview,
        /// Show the Query tab.
        ShowQuery,
        /// Show the Ask tab.
        ShowAsk,
        /// Show the Explore tab.
        ShowExplore,
        /// Show the Ontology tab.
        ShowOntology,
        /// Show the Schema tab.
        ShowSchema,
        /// Show the Operate tab.
        ShowOperate,
        /// Show the next database tab.
        NextTab,
        /// Show the previous database tab.
        PreviousTab,
        /// Show fleet home.
        ShowFleet,
        /// Show the current database.
        ShowDatabase,
        /// Show the settings page.
        ShowSettings,
        /// Open or close the global Ask panel.
        ToggleAsk,
        /// Collapse or restore the left sidebar.
        ToggleSidebar,
        /// Collapse or restore the inspector.
        ToggleInspector,
    ]
);

/// How long the layout waits after the last change before it is written, so a
/// live resize or a drag writes the file once.
const SAVE_DELAY: Duration = Duration::from_millis(400);

/// How far one arrow key moves a focused panel edge, in logical pixels.
pub const EDGE_STEP: f32 = 16.;

/// A keyboard shortcut as a tooltip shows it on this platform.
pub(crate) const fn keys(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

/// The shell's shortcuts, built from the action registry ([`registry()`]). Each
/// has a modifier, so each is global (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    registry().key_bindings()
}

/// Queues the layout for saving in the app settings, a moment after the last change.
struct Persist {
    store: Option<SettingsStore>,
    pending: Option<Task<()>>,
}

/// The main window's root view. See the module documentation.
pub struct Shell {
    focus_handle: FocusHandle,
    route: Route,
    layout: ShellLayout,
    search: Entity<TextInput>,
    /// The graph surface, shown in the Query tab. None in headless tests.
    graph: Option<Entity<GraphSurface>>,
    persist: Persist,
    _subscriptions: Vec<Subscription>,
    /// The status bar along the bottom (ADR-0049).
    status: status_bar::StatusBar,
}

impl Shell {
    /// A shell showing the default route with `layout`. The layout is saved to
    /// `store` when it changes; with no store, nothing is saved.
    pub fn new(
        layout: ShellLayout,
        store: Option<SettingsStore>,
        graph: Option<Entity<GraphSurface>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let search = SearchField::build("Search this database", Some(keys("⌘K", "Ctrl+K")), cx);

        let mut subscriptions = vec![
            cx.observe_window_bounds(window, |this, window, cx| {
                this.layout.window = Some(placement_of(window));
                this.schedule_save(cx);
            }),
            cx.on_app_quit(|this, _| {
                this.save_now();
                // Saves run on the settings store's thread; wait for them so the
                // last layout is on disk before the process ends.
                if let Some(store) = &this.persist.store
                    && let Err(err) = store.flush()
                {
                    log::warn!("shell: settings were not saved on quit: {err}");
                }
                async {}
            }),
        ];
        if let Some(graph) = &graph {
            subscriptions.push(cx.subscribe(graph, |this, _, event: &FromPage, cx| {
                if let FromPage::SelectionChanged { selection, .. } = event {
                    this.route.select(Selected::from_graph(selection));
                    cx.notify();
                }
            }));
        }

        Self {
            focus_handle,
            route: Route::new(),
            layout: layout.sanitized(),
            search,
            graph,
            persist: Persist {
                store,
                pending: None,
            },
            _subscriptions: subscriptions,
            status: status_bar::StatusBar::new(),
        }
    }

    /// Keeps `subscription` for as long as the shell lives.
    pub fn hold(&mut self, subscription: Subscription) {
        self._subscriptions.push(subscription);
    }

    /// Debug aid: moves the route as `start` says, a comma-separated list of tab
    /// titles (any case) and the words `fleet`, `settings` and `ask-panel`, applied in
    /// order. Unknown words are ignored. Nothing is saved.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub fn start_at(&mut self, start: &str) {
        for word in start.split(',').map(|w| w.trim().to_lowercase()) {
            match word.as_str() {
                "fleet" => self.route.show_fleet(),
                "settings" => self.route.show_settings(),
                "ask-panel" => self.route.toggle_ask(),
                other => {
                    if let Some(tab) = DatabaseTab::ALL
                        .into_iter()
                        .find(|tab| tab.title().eq_ignore_ascii_case(other))
                    {
                        self.route.select_tab(tab);
                    }
                }
            }
        }
    }

    pub fn route(&self) -> &Route {
        &self.route
    }

    pub fn layout(&self) -> &ShellLayout {
        &self.layout
    }

    /// What the status bar shows.
    #[cfg_attr(not(test), allow(dead_code))] // Issue #88 is the first user.
    pub fn status_bar(&self) -> &StatusBar {
        &self.status
    }

    /// Changes the status bar, such as adding or removing an item, and redraws.
    #[cfg_attr(not(test), allow(dead_code))] // Issue #88 is the first user.
    pub fn update_status_bar(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut StatusBar),
    ) {
        change(&mut self.status);
        cx.notify();
    }

    fn navigate(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Route)) {
        change(&mut self.route);
        cx.notify();
    }

    /// Shows `tab` of the current database.
    pub fn select_tab(&mut self, tab: DatabaseTab, cx: &mut Context<Self>) {
        self.navigate(cx, |route| route.select_tab(tab));
    }

    /// Collapses or restores a side panel. The sidebar only toggles where it lives,
    /// in Query, so a shortcut pressed elsewhere does not change it unseen.
    pub fn toggle_panel(&mut self, side: Side, cx: &mut Context<Self>) {
        let panel = match side {
            Side::Left if self.route.has_sidebar() => &mut self.layout.sidebar,
            Side::Right if self.route.has_inspector() => &mut self.layout.inspector,
            _ => return,
        };
        panel.collapsed = !panel.collapsed;
        self.schedule_save(cx);
        cx.notify();
    }

    /// Sets a panel's width, kept inside its limits.
    pub fn set_panel_width(&mut self, side: Side, width: f32, cx: &mut Context<Self>) {
        match side {
            Side::Left => self.layout.sidebar.width = SIDEBAR.resolve(width.max(SIDEBAR.min)),
            Side::Right => {
                self.layout.inspector.width = INSPECTOR.resolve(width.max(INSPECTOR.min))
            }
        }
        self.schedule_save(cx);
        cx.notify();
    }

    fn panel_width(&self, side: Side) -> f32 {
        match side {
            Side::Left => self.layout.sidebar.width,
            Side::Right => self.layout.inspector.width,
        }
    }

    /// Moves a panel's edge by `delta` pixels toward the window's centre (positive
    /// widens the panel).
    pub fn nudge_panel(&mut self, side: Side, delta: f32, cx: &mut Context<Self>) {
        let width = self.panel_width(side) + delta;
        self.set_panel_width(side, width, cx);
    }

    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.persist.store.is_none() {
            return;
        }
        self.persist.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, _| this.save_now()).ok();
        }));
    }

    /// Puts the layout into the app settings now, keeping every other setting. The
    /// store writes it on its own thread, so this never waits on the disk.
    fn save_now(&mut self) {
        self.persist.pending = None;
        let Some(store) = &self.persist.store else {
            return;
        };
        let layout = self.layout;
        store.update_app(|settings| settings.shell = layout);
    }

    /// The panels to draw and their widths in a window `window_width` wide.
    fn panel_widths(&self, window_width: f32) -> (Option<f32>, Option<(RightPanel, f32)>) {
        let panels = self.route.panels(&self.layout);
        let (sidebar, right) = fit_panels(
            window_width,
            panels.sidebar.then_some(self.layout.sidebar.width),
            panels.right.map(|_| self.layout.inspector.width),
        );
        (sidebar, panels.right.zip(right))
    }
}

/// Where `window` is now, as the settings keep it.
fn placement_of(window: &Window) -> WindowPlacement {
    let bounds = window.window_bounds();
    let maximized = matches!(bounds, gpui::WindowBounds::Maximized(_));
    let b = bounds.get_bounds();
    WindowPlacement {
        bounds: Rect::new(
            f32::from(b.origin.x),
            f32::from(b.origin.y),
            f32::from(b.size.width),
            f32::from(b.size.height),
        ),
        maximized,
    }
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let (sidebar, right) = self.panel_widths(f32::from(window.viewport_size().width));

        let centre = match self.route.scope() {
            Scope::Database => pages::database(self, cx).into_any_element(),
            Scope::Fleet => pages::fleet(&theme).into_any_element(),
            Scope::Settings => pages::settings(cx).into_any_element(),
        };

        let body = div()
            .id("shell-body")
            .flex()
            .flex_1()
            .min_h_0()
            .child(chrome::rail(&self.route, cx))
            .when_some(sidebar, |this, width| {
                this.child(panel::side_panel(
                    Side::Left,
                    width,
                    pages::sidebar(&theme).into_any_element(),
                    cx,
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(centre),
            )
            .when_some(right, |this, (which, width)| {
                let content = match which {
                    RightPanel::Inspector => pages::inspector(&self.route).into_any_element(),
                    RightPanel::Ask => pages::ask_panel(cx).into_any_element(),
                };
                this.child(panel::side_panel(Side::Right, width, content, cx))
            });
        let body = panel::track_edge_drags(body, cx);

        ui::focus_scope(
            BODY.apply(div())
                .id("shell")
                .track_focus(&self.focus_handle),
        )
        .on_action(
            cx.listener(|this, _: &ShowOverview, _, cx| this.select_tab(DatabaseTab::Overview, cx)),
        )
        .on_action(
            cx.listener(|this, _: &ShowQuery, _, cx| this.select_tab(DatabaseTab::Query, cx)),
        )
        .on_action(cx.listener(|this, _: &ShowAsk, _, cx| this.select_tab(DatabaseTab::Ask, cx)))
        .on_action(
            cx.listener(|this, _: &ShowExplore, _, cx| this.select_tab(DatabaseTab::Explore, cx)),
        )
        .on_action(
            cx.listener(|this, _: &ShowOntology, _, cx| this.select_tab(DatabaseTab::Ontology, cx)),
        )
        .on_action(
            cx.listener(|this, _: &ShowSchema, _, cx| this.select_tab(DatabaseTab::Schema, cx)),
        )
        .on_action(
            cx.listener(|this, _: &ShowOperate, _, cx| this.select_tab(DatabaseTab::Operate, cx)),
        )
        .on_action(cx.listener(|this, _: &NextTab, _, cx| this.navigate(cx, Route::next_tab)))
        .on_action(
            cx.listener(|this, _: &PreviousTab, _, cx| this.navigate(cx, Route::previous_tab)),
        )
        .on_action(cx.listener(|this, _: &ShowFleet, _, cx| this.navigate(cx, Route::show_fleet)))
        .on_action(
            cx.listener(|this, _: &ShowDatabase, _, cx| this.navigate(cx, Route::show_database)),
        )
        .on_action(
            cx.listener(|this, _: &ShowSettings, _, cx| this.navigate(cx, Route::show_settings)),
        )
        .on_action(cx.listener(|this, _: &ToggleAsk, _, cx| this.navigate(cx, Route::toggle_ask)))
        .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_panel(Side::Left, cx)))
        .on_action(
            cx.listener(|this, _: &ToggleInspector, _, cx| this.toggle_panel(Side::Right, cx)),
        )
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.deep)
        .text_color(theme.text)
        .child(chrome::title_bar(&self.search, &theme))
        .child(body)
        .child(self.status.render(cx))
    }
}

#[cfg(test)]
mod tests;
