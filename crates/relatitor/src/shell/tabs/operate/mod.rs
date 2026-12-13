//! The Operate tab: the rest of the Relate CLI as panels, each naming the
//! command it runs (`docs/design/screens.md`, "H. Operate"; ADR-0040).
//!
//! - **Back up and convert** (issue #56, [`backup`]): built, on the embedded
//!   engine's clone.
//! - **Serve** (#332): not built yet; a card says so.
//!
//! The panels belong to the database showing. Its panel state is made when
//! the tab is first drawn, or when the action `operate.back_up` shows it.

mod backup;

use gpui::{AnyElement, Context, Focusable as _, Window, actions, div, prelude::*, px};
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState};

pub use backup::OperateTabs;

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::section_caption::SectionCaption;

actions!(
    operate,
    [
        /// Show the Back up and convert panel of the database showing.
        BackUp,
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

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell.route().workspace().active() else {
        return super::not_built(DatabaseTab::Operate);
    };
    let id = db.id();
    // The panel is made on the first frame that shows it, outside the draw.
    if shell.operate.get(id).is_none() {
        let entity = cx.entity();
        window.defer(cx, move |_, cx| {
            entity.update(cx, |shell, cx| {
                backup::ensure(shell, id, cx);
                cx.notify();
            });
        });
    }
    let theme = cx.theme().clone();
    let serve = div()
        .debug_selector(|| "operate-serve".into())
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(16.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme.line)
        .child(SectionCaption::new("Serve"))
        .child(
            SMALL
                .apply(div())
                .flex()
                .items_center()
                .gap(px(8.))
                .text_color(theme.muted)
                .child(icon(Icon::Server).size(px(14.)))
                .child(
                    "Not built yet: serving this database over Bolt, HTTP and MCP \
                     (relate serve) arrives with issue #332.",
                ),
        );
    div()
        .id("operate")
        .debug_selector(|| "operate".into())
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .p(px(16.))
                .max_w(px(960.))
                .child(backup::panel(shell, id, cx))
                .child(serve),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
