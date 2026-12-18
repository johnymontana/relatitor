//! The Operate tab: the rest of the Relate CLI as panels, each naming the
//! command it runs (`docs/design/screens.md`, "H. Operate"; ADR-0040).
//!
//! - **Serve** (issue #332, [`serve`]): built, through the installed `relate`
//!   CLI, read-only and read-write, on 127.0.0.1 only.
//! - **Back up and convert** (issue #56, [`backup`]): built, on the embedded
//!   engine's clone.
//!
//! The panels belong to the database showing. Its panel state is made when
//! the tab is first drawn, or when the action `operate.back_up` or
//! `operate.serve` shows it.

mod backup;
mod engine_settings;
mod extensions;
mod import;
mod navigation;
mod serve;
mod sync;

use std::collections::HashMap;

use gpui::{
    AnyElement, Context, FocusHandle, Focusable as _, Window, actions, div, prelude::*, px,
};
use relatitor_core::operate::navigation::Section;
use relatitor_core::shell::{DatabaseId, DatabaseTab, Mode, OpenDatabase, OpenState, Scope};

pub use navigation::{JumpToSection, register_navigation};
pub use serve::ServePanels;

use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};

/// Operate's per-database panels and scroll state, and its current picker.
#[derive(Default)]
pub struct OperateTabs {
    backups: backup::BackupPanels,
    extensions: HashMap<DatabaseId, extensions::Panel>,
    sync: sync::Tabs,
    imports: HashMap<DatabaseId, import::Panel>,
    pub engine_settings: engine_settings::EngineSettingsPanels,
    navigation: HashMap<DatabaseId, navigation::Navigation>,
    picker: Option<navigation::Picker>,
    // Keep the rendered root available even after drop_for removes its forms.
    visible: Option<(DatabaseId, FocusHandle)>,
}

impl OperateTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&backup::BackupPanel> {
        self.backups.get(id)
    }

    pub fn drop_for(&mut self, id: DatabaseId) {
        self.backups.drop_for(id);
        self.imports.remove(&id);
        self.sync.panels.remove(&id);
        self.extensions.remove(&id);
        self.engine_settings.drop_for(id);
        self.navigation.remove(&id);
    }
}

fn local_operate_available(db: &OpenDatabase) -> bool {
    db.state() == &OpenState::Open && db.mode() != Mode::Remote
}

fn ensure_section(shell: &mut Shell, id: DatabaseId, section: Section, cx: &mut Context<Shell>) {
    match section {
        Section::Serve => serve::ensure(shell, id, cx),
        Section::BackUp => backup::ensure(shell, id, cx),
        Section::Sync => sync::ensure(shell, id, cx),
        Section::Import => import::ensure(shell, id, cx),
        Section::Extensions => extensions::ensure(shell, id, cx),
        Section::Limits => {}
    }
}

actions!(
    operate,
    [
        /// Show the Back up and convert panel of the database showing.
        BackUp,
        Import,
        Neo4jSync,
        Extensions,
        /// Show the Serve panel of the database showing.
        Serve,
    ]
);

/// Registers the Operate tab's actions. Listed in `shell::registry::PROVIDERS`.
/// Back up and convert shows its panel; the copy itself starts only from the
/// panel's Back up button. No shortcut: a plain key would need a key context
/// (ADR-0010), and none is needed.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<BackUp>(
        "operate.back_up",
        "Back up or convert the database",
        ActionScope::Database,
        MapsTo::Relate("relate clone"),
    ))?;
    r.register(ActionEntry::new::<Extensions>(
        "operate.extensions",
        "Run an installed extension…",
        ActionScope::Database,
        MapsTo::Relate("relate run · relate extension"),
    ))?;
    r.register(ActionEntry::new::<Neo4jSync>(
        "operate.sync",
        "Sync with Neo4j or Aura…",
        ActionScope::Database,
        MapsTo::Relate("relate pull · relate push --dry-run"),
    ))?;
    r.register(ActionEntry::new::<Import>(
        "operate.import",
        "Import CSV or Parquet…",
        ActionScope::Database,
        MapsTo::Relate("relate import"),
    ))?;
    // Shows the Serve panel; serving starts only from its Start button.
    r.register(ActionEntry::new::<Serve>(
        "operate.serve",
        "Serve the database",
        ActionScope::Database,
        MapsTo::Relate("relate serve"),
    ))?;
    Ok(())
}

impl Shell {
    /// Show Operate, including its availability message for a remote store.
    fn show_operate_section(
        &mut self,
        section: Section,
        cx: &mut Context<Self>,
    ) -> Option<DatabaseId> {
        self.workspace().active_id()?;
        self.select_tab(DatabaseTab::Operate, cx);
        let id = self
            .workspace()
            .active()
            .filter(|db| local_operate_available(db))?
            .id();
        ensure_section(self, id, section, cx);
        self.operate.jump(id, section, cx);
        Some(id)
    }

    /// Shows the Operate tab of the database showing with the Back up and
    /// convert panel's path field focused. The action `operate.back_up` runs
    /// it, from the palette or anywhere in the window.
    pub(crate) fn show_back_up(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        let Some(id) = self.show_operate_section(Section::BackUp, cx) else {
            return;
        };
        if let Some(panel) = self.operate.get(id) {
            let focus = panel.path.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    /// Debug aid for the start word `backup:` and the tests: sets the target
    /// of database `id`'s panel to `target` and starts the copy as the Back up
    /// button does. Returns whether it started; when it did not, the panel's
    /// notice says why.
    pub(crate) fn start_backup(
        &mut self,
        id: DatabaseId,
        target: &std::path::Path,
        cx: &mut Context<Shell>,
    ) -> bool {
        backup::ensure(self, id, cx);
        backup::set_path(self, id, target, cx);
        backup::start(self, id, cx)
    }

    /// Whether no copy runs for database `id`.
    pub(crate) fn backup_ended(&self, id: DatabaseId) -> bool {
        self.operate.get(id).is_none_or(|panel| !panel.is_running())
    }

    /// What the last copy of database `id` found, in words, for the start
    /// word to print; `None` before one has ended.
    pub(crate) fn backup_outcome_words(&self, id: DatabaseId) -> Option<String> {
        let (_, outcome) = self.operate.get(id)?.outcome.as_ref()?;
        Some(match outcome {
            Ok(report) => format!(
                "{}: database {}, copy {}, copied in {}",
                if report.matches() {
                    "counts match"
                } else {
                    "counts differ"
                },
                report.source,
                report.target,
                relatitor_core::operate::clone::elapsed_words(report.elapsed)
            ),
            Err(err) => backup::failure_words(err),
        })
    }
}

/// The panel names accepted by the start word `scroll:` (issue #392).
fn operate_panel_name(section: Section) -> &'static str {
    match section {
        Section::Serve => "serve-panel",
        Section::BackUp => "backup-panel",
        Section::Sync => "sync-panel",
        Section::Import => "import-panel",
        Section::Extensions => "extensions-panel",
        Section::Limits => "limits-panel",
    }
}

pub(crate) fn operate_panel_index(name: &str) -> Option<usize> {
    Section::ALL
        .into_iter()
        .position(|section| operate_panel_name(section).eq_ignore_ascii_case(name))
}

impl Shell {
    pub(crate) fn request_limits_panel(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        self.operate.jump(id, Section::Limits, cx);
    }

    /// Debug aid for the start word `scroll:` (issue #392): scrolls the
    /// Operate tab so panel `name` is in view on
    /// the next frame. An unknown name, or panels not drawn yet, is an error
    /// in words that lists the panels.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub(crate) fn scroll_operate_to(
        &mut self,
        name: &str,
        cx: &mut Context<Shell>,
    ) -> Result<(), String> {
        let index = operate_panel_index(name).ok_or_else(|| {
            format!(
                "the Operate tab has no panel named {name}; it has: {}",
                Section::ALL.map(operate_panel_name).join(", ")
            )
        })?;
        let Some(id) = self
            .workspace()
            .active_id()
            .filter(|_| self.operate_frames() > 0)
        else {
            return Err("the Operate tab has not drawn its panels".to_owned());
        };
        self.operate.jump(id, Section::ALL[index], cx);
        Ok(())
    }

    /// How many frames have drawn the Operate tab's panels, so a debug run
    /// can wait for the next one.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub(crate) fn operate_frames(&self) -> u64 {
        self.workspace()
            .active_id()
            .and_then(|id| self.operate.navigation.get(&id))
            .map_or(0, |navigation| navigation.frames.get())
    }

    /// Whether the Operate panels of database `id` that can change height
    /// above the last one have their content: the Back up panel is made and
    /// the Serve panel's look for the CLI is over. Makes them if not yet.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub(crate) fn operate_panels_settled(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Shell>,
    ) -> bool {
        backup::ensure(self, id, cx);
        let serve = self.serve_cli_settled(id, cx);
        serve && self.operate.get(id).is_some()
    }
}

/// Keep the forms and scroll handle until the database closes. The picker
/// itself belongs only to the current view.
pub fn prepare(shell: &mut Shell, window: &Window, cx: &mut Context<Shell>) {
    let active = shell
        .workspace()
        .active()
        .filter(|db| {
            shell.route().scope() == Scope::Database
                && db.tab() == DatabaseTab::Operate
                && local_operate_available(db)
        })
        .map(|db| db.id());

    // A review can replace a button, and switching stores can unmount a
    // whole form. Check the old Operate tree now and the new one after
    // rendering. Any explicit focus change in the meantime wins.
    if let Some((previous, root)) = &shell.operate.visible
        && (active.is_some()
            || shell.workspace().active_id() != Some(*previous)
            || !shell.operate.navigation.contains_key(previous))
        && let Some(focused) = window.focused(cx)
        && root.contains(&focused, window)
    {
        let fallback = shell.focus_handle(cx);
        window.defer(cx, move |window, cx| {
            if focused.is_focused(window) && !focused.is_rendered(window) {
                window.focus(&fallback, cx);
            }
        });
    }
    if shell
        .operate
        .picker
        .as_ref()
        .is_some_and(|picker| Some(picker.id) != active)
    {
        shell.operate.picker = None;
    }
    shell.operate.visible = active.map(|id| {
        for section in Section::ALL {
            ensure_section(shell, id, section, cx);
        }
        (id, shell.operate.navigation(id, cx).root.clone())
    });
}

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell.route().workspace().active() else {
        return super::not_built(DatabaseTab::Operate);
    };
    let id = db.id();
    if db.mode() == relatitor_core::shell::Mode::Remote {
        return div().debug_selector(||"remote-operate".into()).p(px(18.))
            .child("Operate needs a local database. Close the remote connection and reopen locally after the writer exits.")
            .into_any_element();
    }
    let navigation = &shell.operate.navigation[&id];
    let sections = navigation.bar(shell, id, window, cx);
    // Direct children let GPUI align the selected heading using this
    // frame's bounds, even as a panel above it changes height.
    let panels = Section::ALL.map(|section| match section {
        Section::Serve => serve::panel(shell, id, cx),
        Section::BackUp => backup::panel(shell, id, cx),
        Section::Sync => sync::panel(shell, id, cx),
        Section::Import => import::panel(shell, id, cx),
        Section::Extensions => extensions::panel(shell, id, cx),
        Section::Limits => engine_settings::panel(shell, id, window, cx),
    });
    div()
        .track_focus(&navigation.root)
        .size_full()
        .flex()
        .flex_col()
        .child(sections)
        .child(
            navigation.viewport().children(
                panels
                    .into_iter()
                    .map(|panel| div().flex_none().max_w(px(928.)).child(panel)),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
