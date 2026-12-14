//! The Schema tab (issue #20): every property of every label and relationship
//! type, with what it holds (`docs/design/screens.md`, "B. Database overview";
//! ADR-0020, ADR-0041).
//!
//! - A row per property, from the catalog the Overview loads: owner, property,
//!   the types seen, mandatory or not, and marks (indexed, constrained, mixed
//!   types; date stored as text once profiled), each an icon and a word.
//! - A Profile button per row runs a bounded profile on demand
//!   ([`relatitor_core::catalog::profile`]): the share of nodes that have it,
//!   distinct values (capped), the range of numbers and dates, the length of
//!   strings, the dimension and sparsity of vectors. One at a time, with Stop.
//! - A filter by label or type, and a search by property name.
//!
//! The table is a [`VirtualTable`](crate::ui::virtual_table::VirtualTable), so
//! only the rows in view are built. [`prepare`] asks the Overview to load the
//! catalog (`ensure_catalog`) when the Schema tab of an open database shows,
//! and rebuilds the rows when it changes. Until it has loaded the tab says
//! "Counting…"; a failure says why.

mod state;
mod table;

use gpui::{AnyElement, Context, Window, div, prelude::*, px};
use relatitor_core::catalog::{CatalogState, Owner, owners};
use relatitor_core::session::SessionError;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, RAIL_WIDTH, Scope};

pub use state::SchemaTabs;

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::list_row::ListRow;
use crate::ui::pill::Pill;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;

/// The words while the catalog loads.
pub const COUNTING: &str = "Counting…";

/// Makes the Schema tab of the database showing, if the Schema tab is
/// showing and the database is open, asks for its catalog, and rebuilds its
/// rows when the catalog changed.
pub fn prepare(shell: &mut Shell, _window: &mut Window, cx: &mut Context<Shell>) {
    if shell.route().scope() != Scope::Database || shell.route().tab() != DatabaseTab::Schema {
        return;
    }
    let Some(db) = shell.route().workspace().active() else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let id = db.id();
    super::overview::ensure_catalog(shell, id, cx);
    state::ensure(shell, id, cx);
    state::sync_rows(shell, id, cx);
}

/// Debug aid for the start word `schema-profile:` (issue #294), so a profile
/// can be checked by eye without a pointer.
impl Shell {
    /// Whether the Schema tab of `id` has listed its rows.
    pub(crate) fn schema_rows_listed(&self, id: DatabaseId) -> bool {
        self.schema
            .get(id)
            .is_some_and(|tab| !tab.rows().is_empty())
    }

    /// Filters the Schema tab of `id` to `label`, so the row is in view, and
    /// profiles its `property` as the row's Profile button does. Returns the
    /// row profiled.
    pub(crate) fn start_schema_profile(
        &mut self,
        id: DatabaseId,
        label: &str,
        property: &str,
        cx: &mut Context<Shell>,
    ) -> Result<usize, &'static str> {
        let tab = self
            .schema
            .get(id)
            .ok_or("the Schema tab has not listed its rows")?;
        let at = tab
            .rows()
            .iter()
            .position(|row| {
                matches!(&row.owner, Owner::Label(name) if name == label)
                    && row.property == property
            })
            .ok_or("the label has no such property in the Schema tab")?;
        state::set_owner_filter(self, id, Some(label.to_owned()), cx);
        state::start_profile(self, id, at, cx);
        let tab = self.schema.get(id).ok_or("the Schema tab is gone")?;
        if tab.profiling == Some(at) {
            Ok(at)
        } else {
            Err("the profile did not start; the Schema tab's notice says why")
        }
    }

    /// Whether no profile runs in the Schema tab of `id`.
    pub(crate) fn schema_profile_ended(&self, id: DatabaseId) -> bool {
        self.schema
            .get(id)
            .is_none_or(|tab| tab.profiling.is_none())
    }

    /// The full profile for row `at`, on the device's clock.
    pub(crate) fn schema_found_words(
        &self,
        id: DatabaseId,
        at: usize,
        cx: &gpui::App,
    ) -> Option<String> {
        let tab = self.schema.get(id)?;
        let profile = tab.profiles.get(&at)?.as_ref().ok()?;
        let row = tab.rows().get(at)?;
        let count = tab
            .rows
            .counts
            .get(at)
            .copied()
            .unwrap_or(relatitor_core::catalog::Count::Unknown);
        Some(table::found_words(
            profile,
            &row.owner,
            count,
            crate::device_zone::zone(cx),
        ))
    }

    /// Shows the Schema tab of `id` filtered to the label or relationship
    /// type named `owner`, with the search cleared so that every property of
    /// it shows: the inspector's Open in Schema (issue #252). A filter set
    /// before the catalog has loaded is kept until it has (`sync_rows`).
    pub(in crate::shell) fn open_schema_at(
        &mut self,
        id: DatabaseId,
        owner: &str,
        cx: &mut Context<Shell>,
    ) {
        self.select_tab(DatabaseTab::Schema, cx);
        state::ensure(self, id, cx);
        if let Some(tab) = self.schema.get_mut(id) {
            tab.owner_filter = Some(owner.to_owned());
            tab.owner_open = false;
            let search = tab.search.clone();
            search.update(cx, |input, cx| input.set_text("", cx));
        }
        state::refilter(self, id, cx);
    }
}

/// Why the catalog could not be read, from the typed error, never its text.
pub fn load_failure(err: &SessionError) -> String {
    let what = match err {
        SessionError::Cancelled => "Counting was stopped.".to_owned(),
        SessionError::TimedOut { limit } => format!(
            "Counting stopped after {} s, the statement timeout.",
            limit.as_secs().max(1)
        ),
        SessionError::Closed => "The database closed before counting finished.".to_owned(),
        other => format!("The catalog could not be read: {other}."),
    };
    format!("{what} Reload it from the Overview to list the properties.")
}

/// The line under the toolbar: how many properties show.
pub fn count_line(shown: usize, total: usize) -> String {
    let noun = if total == 1 { "property" } else { "properties" };
    if shown == total {
        format!("{total} {noun}")
    } else {
        format!("{shown} of {total} {noun}")
    }
}

/// The width of the space between the rail and the panels, where the tab
/// draws, from the shell's own panel widths. The panels' borders are inside
/// their widths. The table is laid out to it (issues #311, #230).
fn centre_width(shell: &Shell, window: &Window) -> f32 {
    let (sidebar, right) = shell.panel_widths(f32::from(window.viewport_size().width));
    let panels = sidebar.unwrap_or(0.) + right.map_or(0., |(_, width)| width);
    (f32::from(window.viewport_size().width) - RAIL_WIDTH - panels).max(0.)
}

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell.route().workspace().active() else {
        return super::not_built(DatabaseTab::Schema);
    };
    let Some(tab) = shell.schema.get(db.id()) else {
        return super::not_built(DatabaseTab::Schema);
    };
    let id = db.id();
    let theme = cx.theme().clone();

    // Before the catalog has loaded: counting, or why it failed.
    let waiting = match db.catalog() {
        CatalogState::Loaded(_) => None,
        CatalogState::Failed { error, .. } => Some(
            div()
                .debug_selector(|| "schema-failed".into())
                .child(
                    EmptyState::new(Icon::Warning, "The properties are not listed")
                        .message(load_failure(error))
                        .action(
                            Button::new("schema-open-overview", "Open Overview").on_click(
                                cx.listener(|shell, _, _, cx| {
                                    shell.select_tab(DatabaseTab::Overview, cx)
                                }),
                            ),
                        ),
                )
                .into_any_element(),
        ),
        _ => Some(
            div()
                .debug_selector(|| "schema-counting".into())
                .child(InlineProgress::new("schema-progress", COUNTING))
                .into_any_element(),
        ),
    };
    if let Some(waiting) = waiting {
        return super::placeholder_element(waiting);
    }

    let total = tab.rows().len();
    let shown = tab.visible().len();
    let choices = owners(tab.rows());
    let current = tab.owner_filter.clone();
    let filter_text = match &current {
        Some(name) => choices
            .iter()
            .find(|o| o.name() == name)
            .map_or_else(|| name.clone(), |o| o.display()),
        None => "All labels and types".to_owned(),
    };
    let entity = cx.entity().downgrade();
    let all = ListRow::new("schema-owner-all", "All labels and types")
        .selected(current.is_none())
        .on_click(cx.listener(move |shell, _, _, cx| state::set_owner_filter(shell, id, None, cx)));
    let rows = choices.into_iter().enumerate().map(|(at, owner)| {
        let name = owner.name().to_owned();
        let selected = current.as_deref() == Some(name.as_str());
        let lead = match owner.entity() {
            relatitor_core::catalog::EntityKind::Node => Icon::Tag,
            relatitor_core::catalog::EntityKind::Relationship => Icon::Route,
        };
        ListRow::new(("schema-owner", at), owner.display())
            .icon(lead)
            .selected(selected)
            .on_click(cx.listener(move |shell, _, _, cx| {
                state::set_owner_filter(shell, id, Some(name.clone()), cx)
            }))
    });
    let filter = div().debug_selector(|| "schema-owner-filter".into()).child(
        Popover::new("schema-owner-filter", tab.owner_open)
            .trigger(
                Pill::new("schema-owner-pill", filter_text)
                    .icon(Icon::Filter)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(tab) = shell.schema.get_mut(id) {
                            tab.owner_open = !tab.owner_open;
                        }
                        cx.notify();
                    })),
            )
            .content(
                popover_panel(&theme)
                    .id("schema-owner-list")
                    .debug_selector(|| "schema-owner-list".into())
                    .w(px(260.))
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .gap(px(4.))
                    .child(SectionCaption::new("Label or relationship type"))
                    .child(all)
                    .children(rows),
            )
            .on_dismiss(move |_, cx| {
                entity
                    .update(cx, |shell, cx| {
                        if let Some(tab) = shell.schema.get_mut(id) {
                            tab.owner_open = false;
                        }
                        cx.notify();
                    })
                    .ok();
            }),
    );

    let notice = tab.notice.map(|words| {
        SMALL
            .apply(div())
            .debug_selector(|| "schema-notice".into())
            .flex()
            .items_center()
            .gap(px(8.))
            // A refusal carries its icon and its words, not colour alone.
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Clock).size(px(14.))),
            )
            .child(words)
    });

    let toolbar = div()
        .debug_selector(|| "schema-toolbar".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(8.))
        .border_b_1()
        .border_color(theme.line)
        .child(filter)
        .child(
            div()
                .debug_selector(|| "schema-search".into())
                .w(px(280.))
                .child(tab.search.clone()),
        )
        .child(
            SMALL
                .apply(div())
                .debug_selector(|| "schema-count".into())
                .text_color(theme.muted)
                .child(count_line(shown, total)),
        )
        .children(notice);

    let body = if total == 0 {
        super::placeholder_element(
            EmptyState::new(Icon::Table, "No properties")
                .message("No label or relationship type in this database has a property.")
                .into_any_element(),
        )
    } else if shown == 0 {
        super::placeholder_element(
            EmptyState::new(Icon::Search, "No property matches")
                .message("Change the filter or the search.")
                .into_any_element(),
        )
    } else {
        table::table(id, tab, centre_width(shell, window), cx)
    };
    // Keep the full result outside the scrolling table. A long range can
    // wrap without changing the height of any virtualized row (#549).
    let details = tab.details.and_then(|at| {
        let row = tab.rows().get(at)?;
        let words = shell.schema_found_words(id, at, cx)?;
        Some(
            div()
                .debug_selector(|| "schema-details".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .px(px(12.))
                .py(px(8.))
                .bg(theme.raised)
                .border_b_1()
                .border_color(theme.line)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            crate::typography::MONO
                                .apply(div())
                                .truncate()
                                .child(format!("{}.{}", row.owner.display(), row.property)),
                        )
                        .child(
                            SMALL
                                .apply(div())
                                .debug_selector(|| "schema-details-text".into())
                                .whitespace_normal()
                                .child(words),
                        ),
                )
                .child(
                    Button::icon_only("schema-details-close", Icon::Close, "Close profile details")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            if let Some(tab) = shell.schema.get_mut(id) {
                                tab.details = None;
                                cx.notify();
                            }
                        })),
                ),
        )
    });

    div()
        .id("schema")
        .debug_selector(|| "schema".into())
        .size_full()
        .flex()
        .flex_col()
        .child(toolbar)
        .children(details)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

#[cfg(test)]
mod tests;
