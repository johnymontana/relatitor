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
//! from it. The command palette (⌘K, [`palette`]) lists the registry's actions
//! with the open databases, the recents, the labels and the saved queries, and
//! Settings ends with the keyboard shortcuts, drawn from the registry too
//! ([`shortcuts`]).

mod about;
mod chrome;
mod database_menu;
mod edit;
#[cfg(test)]
#[path = "../../../relatitor-core/tests/support/fleet.rs"]
mod fleet_test;
mod graph_popup;
mod home;
mod images;
mod inspector;
mod limits;
mod open;
mod pages;
mod palette;
mod panel;
mod preferences;
mod provider_settings;
mod quit;
mod registry;
mod remote;
mod shortcuts;
// Debug aid: the start words of `RELATITOR_SHELL_START` (issue #244).
#[cfg_attr(not(debug_assertions), allow(dead_code))]
mod start;
mod status_bar;
#[cfg(test)]
#[path = "../../../relatitor-core/tests/support/store.rs"]
mod store;
mod style;
mod surfaces;
mod tabs;

use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Entity, ExternalPaths, FocusHandle, Focusable, KeyBinding,
    Subscription, Task, Window, actions, div, prelude::*,
};
use relatitor_core::engine::RelateEngine;
use relatitor_core::graph::GraphModel;
use relatitor_core::session::Session;
use relatitor_core::settings::{Guardrails, SettingsStore};
use relatitor_core::shell::{
    DatabaseId, DatabaseRef, DatabaseTab, INSPECTOR, Mode, OpenDatabase, OpenState, Rect,
    RightPanel, Route, SIDEBAR, Scope, ShellLayout, WindowPlacement, Workspace, fit_panels,
    open_session_with_limits,
};

use crate::theme::ActiveTheme;
use crate::typography::BODY;
use crate::ui::{self, search_field::SearchField, text_input::TextInput};

pub use about::ShowAbout;
pub use chrome::TRAFFIC_LIGHTS_POSITION;
pub use open::{OpenDatabaseDialog, ToggleLive};
pub use panel::Side;
#[allow(unused_imports)] // The palette (issue #36) is the first user outside the shell.
pub use registry::{
    ActionEntry, ActionRegistry, ActionScope, MapsTo, Provider, RegistryError, Shortcut, registry,
};
#[allow(unused_imports)] // Issues #88 and #137 are the first users outside the shell.
pub use status_bar::{StatusBar, StatusItem, StatusItemError, StatusMessage};
pub use surfaces::{CloseDatabase, GraphSurfaces, NextDatabase, PreviousDatabase, SurfacePolicy};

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

actions!(
    app,
    [
        /// Follow the system's light or dark appearance.
        UseAutoTheme,
        /// Use the dark theme.
        UseDarkTheme,
        /// Use the light theme.
        UseLightTheme,
        /// Show the keyboard shortcuts, at the end of Settings.
        ShowShortcuts,
    ]
);

/// How long the layout waits after the last change before it is written, so a
/// live resize or a drag writes the file once.
pub(crate) const SAVE_DELAY: Duration = Duration::from_millis(400);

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

/// The main window's key bindings: every shortcut in the action registry
/// ([`registry()`]) but the app-wide ones `main.rs` binds
/// ([`registry::APP_WIDE`]), then the command palette's own keys, which are bound
/// only in its key context (ADR-0010). A shortcut with no key context has a
/// command modifier, so it is global.
pub fn key_bindings() -> Vec<KeyBinding> {
    let registry = registry();
    let mut bindings: Vec<KeyBinding> = registry
        .all()
        .iter()
        .filter(|entry| !registry::APP_WIDE.contains(&entry.id))
        .flat_map(|entry| registry.bindings_for(entry.id))
        .collect();
    // After the components' keys (`ui::init`), so the palette's Enter and
    // Escape win over the search field's own at the same depth.
    bindings.extend(palette::key_bindings());
    bindings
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
    // Only initial snapshot reads and retries can be dismissed. Mode changes
    // and writer handoffs have separate lifetimes.
    snapshot_starts: std::collections::HashMap<DatabaseId, std::time::Instant>,
    layout: ShellLayout,
    search: Entity<TextInput>,
    /// One graph surface per open database (ADR-0047).
    surfaces: GraphSurfaces,
    graph_popups: graph_popup::Popups,
    /// The Overview tab of each open database (issue #18).
    overview: tabs::OverviewTabs,
    schema: tabs::SchemaTabs,
    ontology: tabs::ontology::OntologyTabs,
    /// The Explore tab of each open database (issue #42).
    explore: tabs::ExploreTabs,
    /// The Back up and convert panel of each open database (issue #56).
    operate: tabs::OperateTabs,
    /// The Serve panel of each open database, and the serve children (issue #332).
    serve: tabs::ServePanels,
    provider: provider_settings::ProviderSettings,
    limits: limits::Editors,
    remote: Option<remote::Form>,
    images: images::Images,
    ask: tabs::ask::AskTabs,
    edits: edit::EditModes,
    vault_help: Option<DatabaseId>,
    /// A commit outlives the Query result and the writer lease.
    receipts: std::collections::HashMap<DatabaseId, edit::review::committed::Receipt>,
    quit: Option<quit::Dialog>,
    persist: Persist,
    _subscriptions: Vec<Subscription>,
    /// The status bar along the bottom (ADR-0049).
    status: status_bar::StatusBar,
    /// Recently opened stores, most recent first (`open.rs`, ADR-0037).
    recents: Vec<PathBuf>,
    fleet: home::Fleet,
    /// The library of saved queries, kept for every database (issue #54).
    library: tabs::query::sidebar::library::LibraryState,
    /// The Query tab of each open database (issue #23).
    query: tabs::QueryTabs,
    /// The inspector of each open database (issue #31).
    inspector: inspector::InspectorStates,
    /// Find similar in the inspector of each open database (issue #52).
    similar: inspector::SimilarStates,
    /// The command palette, under the title-bar search field (issue #36).
    palette: palette::PaletteState,
    /// The menu of open databases on the header's database name (issue #166).
    database_menu: database_menu::DatabaseMenuState,
}

impl Shell {
    /// A shell showing the default route with `layout`. The layout is saved to
    /// `store` when it changes; with no store, nothing is saved. `surfaces` says
    /// whether open databases get a graph surface: never in headless tests.
    pub fn new(
        layout: ShellLayout,
        store: Option<SettingsStore>,
        surfaces: SurfacePolicy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        // The field is the command palette's input; its hint is the palette's keys.
        let search = SearchField::build(
            "Search this database",
            registry().shortcut_label("palette.open"),
            cx,
        );

        // Veto native destruction so the shell and its leases remain alive
        // through the decision, including the normal on_app_quit cleanup.
        let shell = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            shell
                .update(cx, |s, cx| s.request_quit(window, cx))
                .is_err()
        });
        let owner = window.window_handle();
        let subscriptions = vec![
            // GPUI routes bound keys to their action before key-down listeners.
            cx.observe_keystrokes(move |this, _, window, cx| {
                if window.window_handle() == owner {
                    this.edit_activity(cx);
                }
            }),
            cx.subscribe_in(&search, window, palette::on_search_event),
            // A review can replace the focused button, as can a switch
            // between databases. Keep Operate's shortcuts reachable.
            cx.on_focus_lost(window, |this, window, cx| {
                if this.route.scope() == Scope::Database
                    && this.route.tab() == DatabaseTab::Operate
                    && this.quit.is_none()
                {
                    window.focus(&this.focus_handle, cx);
                }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                this.layout.window = Some(placement_of(window));
                this.schedule_save(cx);
            }),
            cx.on_app_quit(|this, cx| {
                // Every serve child the app started ends with it (ADR-0040).
                this.serve.stop_all();
                this.release_editors();
                this.save_now();
                // Saves run on the settings store's thread; wait for them so the
                // last layout is on disk before the process ends.
                if let Some(store) = &this.persist.store
                    && !crate::settings_dir::flush_on_quit(store)
                {
                    this.refresh_settings_notice(cx);
                }
                async {}
            }),
        ];

        let mut shell = Self {
            focus_handle,
            route: Route::new(),
            snapshot_starts: Default::default(),
            layout: layout.sanitized(),
            search,
            surfaces: GraphSurfaces::new(surfaces),
            graph_popups: graph_popup::Popups::default(),
            overview: tabs::OverviewTabs::new(),
            schema: tabs::SchemaTabs::new(),
            ontology: Default::default(),
            explore: tabs::ExploreTabs::new(),
            operate: tabs::OperateTabs::new(),
            serve: tabs::ServePanels::new(),
            provider: provider_settings::ProviderSettings::new(store.as_ref(), cx),
            limits: limits::Editors::default(),
            remote: None,
            images: images::Images::new(store.as_ref()),
            ask: Default::default(),
            edits: edit::EditModes::default(),
            vault_help: None,
            receipts: Default::default(),
            quit: None,
            persist: Persist {
                store,
                pending: None,
            },
            _subscriptions: subscriptions,
            status: status_bar::StatusBar::new(),
            recents: Vec::new(),
            fleet: home::Fleet::new(window, cx),
            library: tabs::query::sidebar::library::LibraryState::default(),
            query: tabs::QueryTabs::new(),
            inspector: inspector::InspectorStates::new(),
            similar: inspector::SimilarStates::new(),
            palette: palette::PaletteState::new(),
            database_menu: database_menu::DatabaseMenuState::default(),
        };
        // The store was read before the window opened: a notice from that read
        // shows from the first frame (issue #164).
        shell.read_settings_notice();
        shell.start_cli_check(cx);
        shell
    }

    /// Keeps `subscription` for as long as the shell lives.
    pub fn hold(&mut self, subscription: Subscription) {
        self._subscriptions.push(subscription);
    }

    pub fn route(&self) -> &Route {
        &self.route
    }

    /// Every open database. The open dialog and recents (issue #17) and the query
    /// workspace (issue #131) read it; until then only the tests do.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn workspace(&self) -> &Workspace {
        self.route.workspace()
    }

    /// Opens the store `database` names, read-only (ADR-0006), and shows it. It
    /// shows as opening at once; the session opens off the UI thread. A store
    /// that is already open is shown, not opened again; one that failed to open
    /// is opened again in place, under the same id. This is how Retry, the open
    /// dialog, a drop and the recents try a failed path again.
    pub fn open_database(&mut self, database: DatabaseRef, cx: &mut Context<Self>) -> DatabaseId {
        self.route.show_database();
        cx.notify();
        // A store that failed to open falls through: begin_open opens it again
        // in place, under the same id.
        if let Some(id) = self.route.workspace().find(database.path())
            && !self
                .route
                .workspace()
                .get(id)
                .is_some_and(|db| db.state().is_failed())
        {
            self.route.workspace_mut().activate(id);
            return id;
        }
        let id = self.route.workspace_mut().begin_open(database.clone());
        let started = std::time::Instant::now();
        self.snapshot_starts.insert(id, started);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let active = this.update(cx, |shell, cx| {
                    let active = shell.snapshot_starts.get(&id) == Some(&started);
                    if active {
                        cx.notify();
                    }
                    active
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        let path = database.path().to_path_buf();
        let settings = self.persist.store.clone();
        let opening =
            cx.background_spawn(async move { Self::read_snapshot(&database, settings.as_ref()) });
        cx.spawn(async move |this, cx| {
            let (session, remembered) = opening.await;
            let mut result = Some(session);
            let unwanted = this
                .update(cx, |this, cx| {
                    cx.notify();
                    let result = result.take().expect("taken once");
                    this.snapshot_starts.remove(&id);
                    let unwanted = this.route.workspace_mut().finish_open(id, result);
                    let opened = this.route.workspace().get(id).map(|db| db.state());
                    if opened == Some(&OpenState::Open) {
                        this.record_recent(path);
                        if let Some(remembered) = remembered {
                            this.query.remember(id, remembered);
                        }
                    }
                    unwanted
                })
                .ok()
                .flatten()
                // The shell is gone: nobody wants the session.
                .or_else(|| result.take().and_then(Result::ok));
            if let Some(session) = unwanted {
                // Dropping a session waits for its thread: not on the UI thread.
                cx.background_spawn(async move { drop::<Session>(session) })
                    .detach();
            }
        })
        .detach();
        id
    }

    /// Open on a worker. Fleet also uses this path so it can verify a
    /// record against the actual snapshot before showing the database.
    fn read_snapshot(
        database: &DatabaseRef,
        settings: Option<&SettingsStore>,
    ) -> (
        Result<Session, relatitor_core::session::SessionError>,
        Option<relatitor_core::settings::DatabaseGuardrails>,
    ) {
        let defaults = settings.map(|s| s.load_app()).unwrap_or_default();
        let default_safe_mode = defaults.default_guardrails.safe_mode;
        let limits = defaults.default_limits;
        // The pills chosen for this database (issues #276, #321), safe
        // mode included; one not changed there follows the defaults.
        let remembered = settings.and_then(|store| {
            let identity = relatitor_core::query::history::store_identity(database);
            store
                .load_guardrails(&identity)
                .inspect_err(|_| crate::log_file::notice("settings: saved guardrails not read"))
                .ok()
                .flatten()
        });
        let safe_mode = remembered
            .and_then(|g| g.safe_mode)
            .unwrap_or(default_safe_mode);
        let session = open_session_with_limits(
            &RelateEngine,
            database,
            Mode::ReadOnlySnapshot,
            safe_mode,
            limits,
        );
        (session, remembered)
    }

    /// The guardrails a new Query tab starts with: the saved defaults, or the
    /// built-in ones when there is no settings store.
    pub(crate) fn default_guardrails(&self) -> Guardrails {
        self.persist
            .store
            .as_ref()
            .map(|store| store.load_app().default_guardrails)
            .unwrap_or_default()
    }

    /// Closes database `id`: drops its graph surface, shows it as closing, and
    /// drops its session off the UI thread, which cancels a running statement and
    /// releases the store; then removes it. If it was showing, the next open
    /// database shows, or none.
    pub fn close_database(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if self.route.workspace().get(id).is_none() {
            return;
        }
        if !self.can_leave_edit(id, cx) {
            return;
        }
        self.snapshot_starts.remove(&id);
        self.status.drop_for(id);
        self.edits.drop_for(id);
        self.receipts.remove(&id);
        self.query.drop_for(id);
        self.ask.drop_for(id);
        self.surfaces.drop_for(id);
        cx.notify();
        self.overview.drop_for(id);
        self.schema.drop_for(id);
        self.explore.drop_for(id);
        self.operate.drop_for(id);
        self.limits.drop_for(id);
        self.serve.drop_for(id);
        self.inspector.drop_for(id);
        self.similar.drop_for(id);
        let session = self.route.workspace_mut().begin_close(id);
        self.close_ontology_panel(id, cx);
        self.close_clarification_destination(id);
        let Some(session) = session else {
            // Opening or failed: nothing to release. A session still opening is
            // handed back by `finish_open` and dropped then.
            self.route.workspace_mut().finish_close(id);
            return;
        };
        let dropped = cx.background_spawn(async move { drop(session) });
        cx.spawn(async move |this, cx| {
            dropped.await;
            this.update(cx, |this, cx| {
                this.route.workspace_mut().finish_close(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Shows open database `id`, on the tab it last showed. The menu of open
    /// databases (issue #166) and the command palette use it.
    pub fn activate_database(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if self.route.workspace_mut().activate(id) {
            self.invalidate_correction();
            self.route.show_database();
            cx.notify();
        }
    }

    /// Replaces the graph `tab` of database `id` draws, and reloads its surface
    /// if that tab's graph is on it.
    pub fn set_graph(
        &mut self,
        id: DatabaseId,
        tab: DatabaseTab,
        model: GraphModel,
        cx: &mut Context<Self>,
    ) {
        let Some(db) = self.route.workspace_mut().get_mut(id) else {
            return;
        };
        if db.set_graph(tab, model) {
            if let Some(model) = db.graph(tab) {
                self.surfaces.reload(id, tab, model, cx);
            }
            cx.notify();
        }
    }

    fn close_active_database(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = self.route.workspace().active_id() {
            self.close_database(id, cx);
        }
    }

    fn step_database(&mut self, forward: bool, cx: &mut Context<Self>) {
        let workspace = self.route.workspace_mut();
        let moved = if forward {
            workspace.next_database()
        } else {
            workspace.previous_database()
        };
        if moved.is_some() {
            self.route.show_database();
            cx.notify();
        }
    }

    /// The model this tab can put on the shared surface, both when
    /// preparing the page and when mounting it in the current frame.
    fn eligible_graph<'a>(&self, db: &'a OpenDatabase) -> Option<&'a GraphModel> {
        if self.route.scope() != Scope::Database
            || db.state() != &OpenState::Open
            || !db.draws_graph()
        {
            return None;
        }
        let model = db.graph(db.tab())?;
        let eligible = match db.tab() {
            DatabaseTab::Query => tabs::query::views::graph::eligible(self, db.id(), model),
            DatabaseTab::Ask => self.ask.showing_graph(db.id()) && !model.nodes().is_empty(),
            _ => !model.nodes().is_empty(),
        };
        eligible.then_some(model)
    }

    fn prepare_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(db) = self.route.workspace().active() else {
            return;
        };
        let Some(model) = self.eligible_graph(db) else {
            return;
        };
        let tab = db.tab();
        let layout = if tab == DatabaseTab::Query {
            self.graph_layout(db.id())
        } else {
            Default::default()
        };
        self.surfaces
            .get_or_create(db.id(), tab, model, layout, window, cx);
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
        let was_settings = self.route.scope() == Scope::Settings;
        change(&mut self.route);
        if was_settings && self.route.scope() != Scope::Settings {
            self.prepare_provider(cx);
        }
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
            this.update(cx, |this, cx| {
                this.save_now();
                this.refresh_settings_notice_after_save(cx);
            })
            .ok();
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
        // Fleet has its own preview and filter, including on an empty
        // workspace reached by a database-tab shortcut. Ask stays global.
        let home = home::showing(&self.route);
        let right_panel = panels
            .right
            .filter(|panel| !home || *panel == RightPanel::Ask);
        let (sidebar, right) = fit_panels(
            window_width,
            (panels.sidebar && !home).then_some(self.layout.sidebar.width),
            right_panel.map(|_| self.layout.inspector.width),
        );
        (sidebar, right_panel.zip(right))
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
        // Which graph surfaces this frame draws; the rest are told after the
        // frame is built (`end_frame` below).
        self.surfaces.begin_frame();
        tabs::prepare_overview(self, window, cx);
        tabs::prepare_schema(self, window, cx);
        tabs::prepare_operate(self, cx);
        preferences::prepare(self, cx);
        tabs::ask::prepare(self, cx);
        self.prepare_provider(cx);
        self.prepare_remote();
        self.prepare_images(cx);
        edit::validation::prepare(self, cx);
        edit::prepare(self, cx);
        style::prepare(self, cx);
        let (sidebar, right) = self.panel_widths(f32::from(window.viewport_size().width));

        tabs::ontology::prepare(self, cx);
        self.prepare_surface(window, cx);
        tabs::prepare_query(self, window, cx);
        inspector::prepare(self, window, cx);
        home::prepare(self, cx);
        let centre = if let Some(image) = images::preview(self, cx) {
            image
        } else {
            match self.route.scope() {
                Scope::Database if self.route.workspace().is_empty() => home::home(self, cx),
                Scope::Database => pages::database(self, window, cx).into_any_element(),
                Scope::Fleet => pages::fleet(self, cx).into_any_element(),
                Scope::Settings => pages::settings(self, cx).into_any_element(),
            }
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
                    pages::sidebar(self, cx).into_any_element(),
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
                    RightPanel::Inspector if self.route.tab() == DatabaseTab::Ontology => {
                        tabs::ontology::inspector(self, cx)
                    }
                    RightPanel::Inspector => inspector::render(self, window, cx),
                    RightPanel::Ask => pages::ask_panel(self, cx).into_any_element(),
                };
                this.child(panel::side_panel(Side::Right, width, content, cx))
            });
        let body = panel::track_edge_drags(body, cx);
        self.surfaces.end_frame(cx);
        let graph_popup = self.popup_layer(cx);

        let workspace = ui::focus_scope(
            BODY.apply(div())
                .id("shell")
                .track_focus(&self.focus_handle),
        )
        .capture_any_mouse_down(cx.listener(|shell, _, _, cx| shell.edit_activity(cx)))
        .on_scroll(cx.listener(|shell, _, _, cx| shell.edit_activity(cx)))
        .on_action(
            cx.listener(|shell, _: &edit::NextEditProblem, _, cx| shell.move_edit_problem(1, cx)),
        )
        .on_action(cx.listener(|shell, _: &edit::PreviousEditProblem, _, cx| {
            shell.move_edit_problem(-1, cx)
        }))
        .on_action(
            cx.listener(|shell, _: &edit::convert::ConvertDates, _, cx| {
                shell.convert_time_dates(cx)
            }),
        )
        .on_action(cx.listener(|shell, _: &edit::ToggleEdit, _, cx| shell.toggle_edit(cx)))
        .on_action(
            cx.listener(|shell, _: &edit::bulk::BulkSelection, _, cx| shell.open_bulk(false, cx)),
        )
        .on_action(
            cx.listener(|shell, _: &edit::bulk::BulkFilter, _, cx| shell.open_bulk(true, cx)),
        )
        .on_action(
            cx.listener(|this, _: &ShowOverview, _, cx| this.select_tab(DatabaseTab::Overview, cx)),
        )
        .on_action(
            cx.listener(|this, _: &ShowQuery, _, cx| this.select_tab(DatabaseTab::Query, cx)),
        )
        .on_action(
            cx.listener(|this, _: &tabs::ask::ExplainFailure, window, cx| {
                this.explain_failure(window, cx)
            }),
        )
        .on_action(
            cx.listener(|this, _: &tabs::ask::CancelCorrection, window, cx| {
                this.cancel_correction(window, cx)
            }),
        )
        .on_action(
            cx.listener(|this, _: &tabs::ask::ReplaceInEditor, window, cx| {
                this.replace_in_editor(window, cx)
            }),
        )
        .on_action(cx.listener(|this, _: &tabs::ask::NewQuestion, _, cx| this.new_question(cx)))
        .on_action(cx.listener(|this, _: &tabs::ask::StopAsk, _, cx| this.stop_ask(cx)))
        .on_action(cx.listener(|this, _: &tabs::ask::SendQuestion, _, cx| this.send_question(cx)))
        .on_action(
            cx.listener(|this, _: &tabs::ask::ReviewContext, _, cx| this.review_ask_context(cx)),
        )
        .on_action(cx.listener(|this, _: &tabs::ask::ReviewWrite, _, cx| this.review_ask_write(cx)))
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
        .on_action(cx.listener(Self::on_validate_ontology))
        .on_action(cx.listener(Self::on_save_ontology))
        .on_action(cx.listener(Self::on_ontology_history))
        .on_action(cx.listener(Self::on_ontology_schema))
        .on_action(cx.listener(Self::on_ontology_data))
        .on_action(cx.listener(Self::on_check_drift))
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
        .on_action(cx.listener(|this, _: &CloseDatabase, _, cx| this.close_active_database(cx)))
        .on_action(cx.listener(|this, _: &NextDatabase, _, cx| this.step_database(true, cx)))
        .on_action(cx.listener(|this, _: &PreviousDatabase, _, cx| this.step_database(false, cx)))
        .on_action(cx.listener(|this, _: &OpenDatabaseDialog, _, cx| this.open_dialog(cx)))
        .on_action(cx.listener(|this, _: &ToggleLive, _, cx| this.toggle_live(cx)))
        .on_action(cx.listener(|this, _: &remote::ConnectServed, _, cx| this.show_remote(cx)))
        .on_action(
            cx.listener(|this, _: &images::ShowImageSettings, _, cx| this.show_image_settings(cx)),
        )
        .on_action(
            cx.listener(|this, _: &images::ClearImageCache, _, cx| this.clear_image_cache(cx)),
        )
        .on_action(cx.listener(|this, _: &limits::SessionLimits, window, cx| {
            this.show_session_limits(window, cx)
        }))
        .on_action(cx.listener(|this, _: &limits::DefaultLimits, window, cx| {
            this.show_default_limits(window, cx)
        }))
        .on_action(cx.listener(|this, _: &ShowAbout, _, cx| {
            this.navigate(cx, Route::show_settings);
            this.palette
                .settings_scroll()
                .scroll_to_top_of_item(pages::ABOUT_ITEM);
        }))
        .on_action(
            cx.listener(|this, _: &provider_settings::ShowModelSettings, _, cx| {
                this.show_model_settings(cx)
            }),
        )
        .map(|this| home::on_actions(this, cx))
        .map(|this| edit::review::on_actions(this, cx))
        .map(|this| edit::review::committed::on_actions(this, self, cx))
        .map(|this| edit::review::recovery::on_actions(this, self, cx))
        .on_action(cx.listener(|s, _: &edit::canvas::CreateGraphNode, w, cx| {
            s.canvas_action(edit::canvas::Command::Create, w, cx)
        }))
        .on_action(cx.listener(|s, _: &edit::canvas::DrawRelationship, w, cx| {
            s.canvas_action(edit::canvas::Command::Draw, w, cx)
        }))
        .on_action(cx.listener(|s, _: &edit::canvas::ConnectNodes, w, cx| {
            s.canvas_action(edit::canvas::Command::Connect, w, cx)
        }))
        .on_action(cx.listener(|s, _: &edit::canvas::EditGraphElement, w, cx| {
            s.canvas_action(edit::canvas::Command::Edit, w, cx)
        }))
        .on_action(
            cx.listener(|s, _: &edit::canvas::DeleteGraphElements, w, cx| {
                s.canvas_action(edit::canvas::Command::Delete, w, cx)
            }),
        )
        .map(|this| palette::on_actions(this, cx))
        .child(chrome::title_bar(palette::search(self, cx), &theme))
        // Folders and `.rl` files dropped anywhere on the window open (issue #17).
        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.open_paths(paths.paths().to_vec(), cx);
        }))
        .drag_over::<ExternalPaths>(|style, _, _, cx| {
            style.bg(crate::theme::mix(cx.theme().deep, cx.theme().accent, 0.12))
        })
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.deep)
        .text_color(theme.text)
        .child(body)
        .on_action(
            cx.listener(|this, _: &graph_popup::InspectGraphSelection, _, cx| {
                this.inspect_graph_selection(cx)
            }),
        )
        .children(graph_popup)
        .child(self.status.render(&self.route, cx));

        // The dialog is a sibling, outside the workspace's action handlers.
        div()
            .size_full()
            .child(workspace)
            .children(self.quit_dialog(cx))
    }
}

#[cfg(test)]
mod tests;
