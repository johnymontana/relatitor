//! The Explore tab's frame (issue #42, ADR-0020; `docs/design/screens.md`,
//! "Shell"): the lens row, the shared filter bar and Show Cypher.
//!
//! - The lens row ([`lens_row`]) has a tab per lens: Graph, Table, Map, Time,
//!   Vectors and Reader. Which are offered comes from the type profile
//!   through the core's one rule
//!   ([`relatitor_core::explore::frame::lens_availability`]); a lens not
//!   offered is drawn disabled, with its reason on hover. Picking a lens saves
//!   it as the database's last lens, and the saved lens is shown again when
//!   it is offered.
//! - The filter bar ([`filter_bar`]) holds the label pill, a chip for each
//!   condition with an × to remove it, Clear, and Show Cypher, which shows the
//!   statement the filter compiler made for the lens showing.
//! - Each lens's body is an empty state naming the issue that builds it.
//!
//! When the tab draws, it asks the Overview for the catalog
//! (`ensure_catalog`), reads the store's checkpoint for the profile key and
//! reads the type profile once per key ([`state`]). The frame lives in the
//! core, on `OpenDatabase::explore`, and is dropped with the database.
//!
//! The tab's actions (Show Cypher, Clear filter, one per lens) are handled on
//! the tab, so they are reached from the palette while the focus is in it.

mod filter_bar;
mod lens_row;
mod state;

use gpui::{AnyElement, Context, Window, actions, div, prelude::*};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::filter::{CompiledFilter, FilterError, TextMatch};
use relatitor_core::explore::frame::{
    Availability, ChipKind, ExploreFrame, availability_in, lens_builder, lens_title, show_cypher,
};
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, Scope};

pub use lens_row::lens_icon;
pub use state::{ExplorePopover, ExploreTabs};

use crate::shell::Shell;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::ui::empty_state::EmptyState;
use crate::ui::progress::InlineProgress;

actions!(
    explore,
    [
        /// Show the Explore filter as Cypher.
        ShowCypher,
        /// Remove every condition of the Explore filter.
        ClearFilter,
        /// Show the Graph lens.
        LensGraph,
        /// Show the Table lens.
        LensTable,
        /// Show the Map lens.
        LensMap,
        /// Show the Time lens.
        LensTime,
        /// Show the Vectors lens.
        LensVectors,
        /// Show the Reader lens.
        LensReader,
    ]
);

/// Registers the Explore tab's actions. Listed in `shell::registry::PROVIDERS`.
/// They change only the app's view: each is in the app-only table of
/// `docs/design/cli-map.md`. None has a shortcut.
pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    let db = ActionScope::Database;
    r.register(ActionEntry::new::<ShowCypher>(
        "explore.show_cypher",
        "Show the Explore filter as Cypher",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<ClearFilter>(
        "explore.clear_filter",
        "Clear the Explore filter",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<LensGraph>(
        "explore.lens_graph",
        "Show the Graph lens",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<LensTable>(
        "explore.lens_table",
        "Show the Table lens",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<LensMap>(
        "explore.lens_map",
        "Show the Map lens",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<LensTime>(
        "explore.lens_time",
        "Show the Time lens",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<LensVectors>(
        "explore.lens_vectors",
        "Show the Vectors lens",
        db,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<LensReader>(
        "explore.lens_reader",
        "Show the Reader lens",
        db,
        MapsTo::AppOnly,
    ))?;
    Ok(())
}

/// Before the next frame while the Explore tab of an open database shows:
/// asks for the catalog, checks the profile key, starts the profile when one
/// is needed, and settles the lens showing.
fn prepare(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.route().scope() != Scope::Database || shell.route().tab() != DatabaseTab::Explore {
        return;
    }
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    super::overview::ensure_catalog(shell, id, cx);
    state::ensure(shell, id, cx);
    state::check_key(shell, id, cx);
    state::ensure_profile(shell, id, cx);
    state::settle_lens(shell, id, cx);
}

/// The title of a lens's empty state until its issue builds it.
pub fn lens_arrives(lens: Lens) -> String {
    let (issue, milestone) = lens_builder(lens);
    format!(
        "The {} lens arrives with issue {issue} ({milestone})",
        lens_title(lens)
    )
}

pub fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let Some(db) = shell.route().workspace().active() else {
        return super::not_built(DatabaseTab::Explore);
    };
    let id = db.id();
    // The tab draws from a shared shell; what it starts, it starts after the
    // frame.
    cx.defer_in(window, move |shell, _, cx| prepare(shell, id, cx));
    let Some(tab) = shell.explore.get(id) else {
        return super::placeholder_element(
            InlineProgress::new("explore-progress", "Checking the data…").into_any_element(),
        );
    };
    let frame = &db.explore().frame;
    let row = state::lens_row(shell, id);
    let catalog = match db.catalog() {
        CatalogState::Loaded(catalog) => Some(catalog.as_ref()),
        _ => None,
    };
    let shown = show_cypher(frame);
    let lenses = lens_row::lens_row(id, &row, frame.lens, cx);
    let bar = filter_bar::filter_bar(
        id,
        frame,
        catalog,
        db.label_colours(),
        tab.popover,
        shown.as_ref(),
        cx,
    );
    let body = super::placeholder_element(
        div()
            .debug_selector(|| "explore-lens-body".into())
            .child(
                EmptyState::new(lens_icon(frame.lens), lens_arrives(frame.lens)).message(
                    "Every lens shares the filter above. Show Cypher shows the statement \
                     it will run.",
                ),
            )
            .into_any_element(),
    );

    div()
        .id("explore")
        .debug_selector(|| "explore".into())
        .track_focus(&tab.focus)
        .on_action(cx.listener(move |shell, _: &ShowCypher, _, cx| {
            shell.open_show_cypher(id, cx);
        }))
        .on_action(cx.listener(move |shell, _: &ClearFilter, _, cx| {
            shell.clear_explore_filter(id, cx);
        }))
        .on_action(cx.listener(move |shell, _: &LensGraph, _, cx| {
            shell.select_lens(id, Lens::Graph, cx);
        }))
        .on_action(cx.listener(move |shell, _: &LensTable, _, cx| {
            shell.select_lens(id, Lens::Table, cx);
        }))
        .on_action(cx.listener(move |shell, _: &LensMap, _, cx| {
            shell.select_lens(id, Lens::Map, cx);
        }))
        .on_action(cx.listener(move |shell, _: &LensTime, _, cx| {
            shell.select_lens(id, Lens::Time, cx);
        }))
        .on_action(cx.listener(move |shell, _: &LensVectors, _, cx| {
            shell.select_lens(id, Lens::Vectors, cx);
        }))
        .on_action(cx.listener(move |shell, _: &LensReader, _, cx| {
            shell.select_lens(id, Lens::Reader, cx);
        }))
        .size_full()
        .flex()
        .flex_col()
        .child(lenses)
        .child(bar)
        .child(div().flex_1().min_h_0().child(body))
        .into_any_element()
}

/// What the Explore tab of a database does, for its controls, its actions,
/// the start words and the tests.
impl Shell {
    fn explore_frame_mut(&mut self, id: DatabaseId) -> Option<&mut ExploreFrame> {
        self.route
            .workspace_mut()
            .get_mut(id)
            .map(|db| &mut db.explore_mut().frame)
    }

    /// The Explore frame of `id`: the lens showing and the shared filter.
    pub(crate) fn explore_frame(&self, id: DatabaseId) -> Option<&ExploreFrame> {
        self.route.workspace().get(id).map(|db| &db.explore().frame)
    }

    /// Which lenses `id` offers now, and why the others are not.
    pub(crate) fn explore_lenses(&self, id: DatabaseId) -> [(Lens, Availability); 6] {
        state::lens_row(self, id)
    }

    /// Whether the type profile of `id` has been read, or failed, for the
    /// store as last checked.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn explore_profile_settled(&self, id: DatabaseId) -> bool {
        self.explore_lenses(id)
            .iter()
            .all(|(_, a)| *a != Availability::Checking)
    }

    /// Shows `lens` in the Explore tab of `id` and saves it as the last lens.
    /// Refused, returning false, when the lens is not offered.
    pub(crate) fn select_lens(
        &mut self,
        id: DatabaseId,
        lens: Lens,
        cx: &mut Context<Self>,
    ) -> bool {
        let row = state::lens_row(self, id);
        if !availability_in(&row, lens).is_offered() {
            return false;
        }
        if let Some(frame) = self.explore_frame_mut(id) {
            frame.lens = lens;
        }
        if let Some(tab) = self.explore.get_mut(id) {
            tab.restored = true;
        }
        self.change_preferences(id, |p| p.lenses.last_lens = Some(lens), cx);
        cx.notify();
        true
    }

    /// Filters `label`'s nodes, as the label pill's list does.
    pub(crate) fn set_explore_label(
        &mut self,
        id: DatabaseId,
        label: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(frame) = self.explore_frame_mut(id) {
            frame.set_label(label);
        }
        self.close_explore_popover(id, cx);
        cx.notify();
    }

    /// Keeps the nodes whose `property` contains `text`, ignoring case.
    /// Refused when no label is chosen.
    pub(crate) fn set_explore_text(
        &mut self,
        id: DatabaseId,
        property: &str,
        text: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let filter = self
            .explore_frame_mut(id)
            .and_then(|frame| frame.filter.as_mut())
            .ok_or("no label is chosen in the Explore filter")?;
        filter.text = Some(TextMatch {
            text: text.to_owned(),
            property: Some(property.to_owned()),
            index: None,
        });
        cx.notify();
        Ok(())
    }

    /// Removes the condition a chip stands for.
    pub(crate) fn remove_explore_chip(
        &mut self,
        id: DatabaseId,
        kind: ChipKind,
        cx: &mut Context<Self>,
    ) {
        if let Some(frame) = self.explore_frame_mut(id) {
            frame.remove(kind);
        }
        cx.notify();
    }

    /// Removes every condition; the label stays.
    pub(crate) fn clear_explore_filter(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(frame) = self.explore_frame_mut(id) {
            frame.clear();
        }
        cx.notify();
    }

    /// Opens `which` popover of the filter bar, or closes it when open.
    pub(crate) fn toggle_explore_popover(
        &mut self,
        id: DatabaseId,
        which: ExplorePopover,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.popover = if tab.popover == Some(which) {
                None
            } else {
                Some(which)
            };
        }
        cx.notify();
    }

    pub(crate) fn close_explore_popover(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(tab) = self.explore.get_mut(id) {
            tab.popover = None;
        }
        cx.notify();
    }

    /// Opens Show Cypher for `id`, showing the Explore tab first. Returns
    /// what it shows, when a label is chosen.
    pub(crate) fn open_show_cypher(
        &mut self,
        id: DatabaseId,
        cx: &mut Context<Self>,
    ) -> Option<Result<CompiledFilter, FilterError>> {
        if self.route.tab() != DatabaseTab::Explore {
            self.select_tab(DatabaseTab::Explore, cx);
        }
        if self.explore.get(id).is_none() {
            state::ensure(self, id, cx);
        }
        if let Some(tab) = self.explore.get_mut(id) {
            tab.popover = Some(ExplorePopover::Cypher);
        }
        cx.notify();
        self.explore_frame(id).and_then(show_cypher)
    }
}

#[cfg(test)]
mod tests;
