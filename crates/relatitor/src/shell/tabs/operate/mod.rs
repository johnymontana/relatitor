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
mod serve;
mod sync;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, Focusable as _, Pixels, ScrollHandle, Window, actions, div, point,
    prelude::*, px,
};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState};

pub use backup::OperateTabs;
pub use serve::ServePanels;

use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};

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
    /// Shows the Operate tab of the database showing with the Back up and
    /// convert panel's path field focused. The action `operate.back_up` runs
    /// it, from the palette or anywhere in the window.
    pub(crate) fn show_back_up(&mut self, window: &mut Window, cx: &mut Context<Shell>) {
        let Some(id) = self.route().workspace().active_id() else {
            return;
        };
        self.select_tab(DatabaseTab::Operate, cx);
        if !self
            .route()
            .workspace()
            .get(id)
            .is_some_and(|db| db.state() == &OpenState::Open)
        {
            return;
        }
        backup::ensure(self, id, cx);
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

/// The root debug selectors of the Operate tab's panels, top to bottom: the
/// names the start word `scroll:` takes on this tab (issue #392).
pub(crate) const OPERATE_PANELS: [&str; 6] = [
    "serve-panel",
    "backup-panel",
    "sync-panel",
    "import-panel",
    "extensions-panel",
    "limits-panel",
];

/// Where panel `name` is in [`OPERATE_PANELS`], in any case.
pub(crate) fn operate_panel_index(name: &str) -> Option<usize> {
    OPERATE_PANELS
        .iter()
        .position(|panel| panel.eq_ignore_ascii_case(name))
}

/// The Operate tab's scroll position, and where its panels were last drawn,
/// so a debug run can scroll to one (issue #392). One for the tab, as the
/// scroll position was before: it is not kept per database.
#[derive(Default)]
pub struct OperateScroll {
    handle: ScrollHandle,
    /// The panels' bounds on the last frame, top to bottom, as drawn there
    /// (moved by the scroll position).
    panels: Rc<RefCell<Vec<Bounds<Pixels>>>>,
    requested_panel: Rc<Cell<Option<&'static str>>>,
    /// How many frames have drawn the panels.
    frames: Rc<Cell<u64>>,
}

impl OperateScroll {
    /// Sets the scroll position so panel `index` is at the top, where the
    /// first panel is when the tab is not scrolled; the end of the content
    /// limits it, so a short last panel ends at the bottom. False if the
    /// panels have not been drawn.
    fn scroll_to(&self, index: usize) -> bool {
        let panels = self.panels.borrow();
        let (Some(first), Some(panel)) = (panels.first(), panels.get(index)) else {
            return false;
        };
        // Both are moved by the same scroll position, so their distance
        // does not depend on it.
        let x = self.handle.offset().x;
        self.handle.set_offset(point(x, first.top() - panel.top()));
        true
    }
}

impl Shell {
    pub(crate) fn request_limits_panel(&self) {
        self.operate
            .scroll
            .requested_panel
            .set(Some("limits-panel"));
    }

    /// Debug aid for the start word `scroll:` (issue #392): scrolls the
    /// Operate tab so panel `name`, one of [`OPERATE_PANELS`], is in view on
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
                OPERATE_PANELS.join(", ")
            )
        })?;
        if !self.operate.scroll.scroll_to(index) {
            return Err("the Operate tab has not drawn its panels".to_owned());
        }
        cx.notify();
        Ok(())
    }

    /// How many frames have drawn the Operate tab's panels, so a debug run
    /// can wait for the next one.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub(crate) fn operate_frames(&self) -> u64 {
        self.operate.scroll.frames.get()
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
    // The panel is made on the first frame that shows it, outside the draw.
    if shell.operate.get(id).is_none()
        || shell.serve.get(id).is_none()
        || !shell.operate.imports.contains_key(&id)
        || !shell.operate.sync.panels.contains_key(&id)
        || !shell.operate.extensions.contains_key(&id)
    {
        let entity = cx.entity();
        window.defer(cx, move |_, cx| {
            entity.update(cx, |shell, cx| {
                backup::ensure(shell, id, cx);
                serve::ensure(shell, id, cx);
                import::ensure(shell, id, cx);
                sync::ensure(shell, id, cx);
                extensions::ensure(shell, id, cx);
                cx.notify();
            });
        });
    }
    let scroll = &shell.operate.scroll;
    let requested_panel = scroll.requested_panel.clone();
    let entity = cx.weak_entity();
    let (panels, frames) = (scroll.panels.clone(), scroll.frames.clone());
    div()
        .id("operate")
        .debug_selector(|| "operate".into())
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&scroll.handle)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .p(px(16.))
                .max_w(px(960.))
                // Where each panel is, for the start word `scroll:`.
                .on_children_prepainted(move |bounds, window, cx| {
                    *panels.borrow_mut() = bounds;
                    if let Some(name) = requested_panel.take() {
                        let entity = entity.clone();
                        window.defer(cx, move |_, cx| {
                            entity
                                .update(cx, |shell, cx| {
                                    let _ = shell.scroll_operate_to(name, cx);
                                })
                                .ok();
                        });
                    }
                    frames.set(frames.get().wrapping_add(1));
                })
                .child(serve::panel(shell, id, cx))
                .child(backup::panel(shell, id, cx))
                .child(sync::panel(shell, id, cx))
                .child(import::panel(shell, id, cx))
                .child(extensions::panel(shell, id, cx))
                .child(engine_settings::panel(shell, id, window, cx)),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
