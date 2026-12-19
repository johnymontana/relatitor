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
//! - The Graph lens ([`graph`]) draws a bounded sample of the filter's nodes
//!   and the relationships among them on the database's one graph surface
//!   (ADR-0047); the Table lens ([`table`]) shows them a page at a time in
//!   the result table, with typed cells (issue #337). Both share the filter
//!   and the database's one selection, which the inspector shows. The other
//!   lenses' bodies are an empty state naming the issue that builds them.
//! - The Time lens's body is [`time`] (issue #43).
//! - The Map lens ([`map`], issue #49) draws the label's places on the
//!   basemap.
//!
//! Every lens follows one rule to know when to read: it keeps the statement
//! it last ran and the session's snapshot time, and when the frame's filter
//! compiles to another statement, or the snapshot changed, it stops a read
//! still running and reads again. So a filter set in one lens is active in
//! the others the next time they draw. Each lens starts its reads from its
//! own `render`, after the frame (`cx.defer_in`).
//!
//! When the tab draws, it asks the Overview for the catalog
//! (`ensure_catalog`), reads the store's checkpoint for the profile key and
//! reads the type profile once per key ([`state`]). The frame lives in the
//! core, on `OpenDatabase::explore`, and is dropped with the database.
//!
//! The tab's actions (Show Cypher, Clear filter, one per lens) are handled on
//! the tab, and also at the shell's root, so the palette reaches them wherever
//! the focus is while the Explore tab shows (#395).

mod conditions;
mod date_counts;
mod dates;
mod filter_bar;
mod graph;
mod job;
mod lens_row;
mod map;
mod state;
mod table;
mod time;
pub(in crate::shell) use time::system_first_weekday;
pub(in crate::shell) mod reader;
mod value_counts;
pub(in crate::shell) mod vectors;

use gpui::{AnyElement, Context, Window, actions, div, prelude::*};
use relatitor_core::catalog::CatalogState;
use std::time::SystemTime;

use relatitor_core::explore::filter::{CompiledFilter, Filter, FilterError, TextMatch};
use relatitor_core::explore::frame::{
    Availability, ChipKind, ExploreFrame, LensChoice, availability_in, filter_error_words,
    show_cypher_for,
};
use relatitor_core::query::RunKind;
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, DatabaseTab, OpenState, Scope, Selected};

pub use lens_row::lens_icon;
pub use map::{on_actions as on_map_actions, register_actions as register_map_actions};
pub use state::{ExplorePopover, ExploreTabs};

use crate::query_runner::RunState;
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
    vectors::ensure(shell, id, cx);
    reader::ensure(shell, id, cx);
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
    // Build the statement only while shown. The Vectors read can have
    // 20,000 ids, and a drag redraws the plot on every mouse move.
    let shown = if tab.popover == Some(ExplorePopover::Cypher) {
        shown_for(shell, id)
    } else {
        None
    };
    let lenses = lens_row::lens_row(id, &row, frame.lens, cx);
    let bar = filter_bar::filter_bar(
        id,
        frame,
        catalog,
        db.label_colours(),
        tab.popover,
        shown,
        dates::date_control(shell, id, window, cx),
        conditions::add_control(shell, id, window, cx),
        cx,
    );
    let mut mapping = reader::mapping_form(id, &tab.reader, cx);
    let body = match frame.lens {
        Lens::Graph => graph::render(shell, id, window, cx),
        Lens::Table => table::render(shell, id, window, cx),
        // In a short window the form and wrapped controls leave no usable
        // calendar. Give the form the lens area until Save or Cancel.
        Lens::Time if window.viewport_size().height < gpui::px(800.) && mapping.is_some() => div()
            .id("explore-mapping-sheet")
            .debug_selector(|| "explore-mapping-sheet".into())
            .size_full()
            .overflow_y_scroll()
            .children(mapping.take())
            .into_any_element(),
        Lens::Time => time::render(shell, id, window, cx),
        Lens::Map => map::render(shell, id, window, cx),
        Lens::Vectors => vectors::render(shell, id, cx),
        Lens::Reader => reader::render(shell, id, cx),
    };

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
        .children(mapping)
        .child(bar)
        .child(
            div()
                .debug_selector(|| "explore-lens-body".into())
                .flex_1()
                .min_h_0()
                .child(body),
        )
        .into_any_element()
}

/// The words of a lens with no label chosen (owner decision, provisional).
pub const CHOOSE_A_LABEL: &str = "Choose a label to see its nodes";

/// What a lens shows in place of its contents: an empty state, centred, with
/// a selector for the tests.
fn lens_empty(selector: &'static str, state: EmptyState) -> AnyElement {
    super::placeholder_element(
        div()
            .debug_selector(move || selector.into())
            .child(state)
            .into_any_element(),
    )
}

/// A lens's empty state while no label is chosen, pointing at the label pill.
fn choose_a_label(lens: Lens) -> AnyElement {
    lens_empty(
        "explore-choose-label",
        EmptyState::new(lens_icon(lens), CHOOSE_A_LABEL)
            .message("Pick one from the label pill above. Every lens shares it."),
    )
}

/// A lens's empty state when the filter does not compile.
fn filter_failed(err: &FilterError) -> AnyElement {
    lens_empty(
        "explore-filter-failed",
        EmptyState::new(crate::icons::Icon::Warning, filter_error_words(err))
            .message("Change or remove a condition in the filter bar."),
    )
}

/// Why a lens's read did not finish, in words: `None` while it runs, when it
/// finished, and when a newer read stopped it.
fn read_failure(state: &RunState) -> Option<String> {
    match state {
        RunState::Failed(err) => Some(format!("{err}.")),
        RunState::TimedOut { limit } => Some(format!(
            "The read stopped after {} s, the statement timeout. Narrow the filter, or \
             raise the timeout in Settings.",
            limit.as_secs().max(1)
        )),
        _ => None,
    }
}

/// What a lens reads for, as the database is now: the frame's filter and the
/// session's snapshot time. `None` while the Explore tab of `id` does not
/// show `lens` on an open database.
fn lens_input(shell: &Shell, id: DatabaseId, lens: Lens) -> Option<(Option<Filter>, SystemTime)> {
    if shell.route().scope() != Scope::Database || shell.route().tab() != DatabaseTab::Explore {
        return None;
    }
    let db = shell.route().workspace().get(id)?;
    if db.state() != &OpenState::Open || db.explore().frame.lens != lens {
        return None;
    }
    let session = db.session()?;
    Some((
        db.explore().frame.filter().cloned(),
        session.snapshot_time(),
    ))
}

/// The node ids among what database `id` has selected, in order.
fn selected_node_ids(shell: &Shell, id: DatabaseId) -> Vec<String> {
    shell
        .route()
        .workspace()
        .get(id)
        .map(|db| {
            db.selected_elements()
                .items()
                .iter()
                .filter_map(|item| match item {
                    Selected::Node(node) => Some(node.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Show Cypher uses the active Map, Vectors or Time lens's choices when available.
/// The core builds the statement from them and the shared filter.
fn lens_choice(shell: &Shell, id: DatabaseId) -> LensChoice {
    let Some(lens) = shell.explore_frame(id).map(|frame| frame.lens) else {
        return LensChoice::Nodes;
    };
    match lens {
        Lens::Vectors => shell
            .explore
            .get(id)
            .and_then(|tab| tab.vectors.choice())
            .unwrap_or(LensChoice::Nodes),
        Lens::Map => shell
            .map_choice(id)
            .map(LensChoice::Map)
            .unwrap_or(LensChoice::Nodes),
        Lens::Time => shell
            .time_lens(id)
            .and_then(|time| {
                let state = &time.state;
                Some(LensChoice::Time {
                    property: state.property().cloned()?,
                    grain: state.grain,
                    year: state.year_shown(),
                    point: state::date_point(shell, id),
                })
            })
            .unwrap_or(LensChoice::Nodes),
        _ => LensChoice::Nodes,
    }
}

/// A completed read can supply a match count only for its own snapshot.
fn ready_snapshot(
    read_at: std::time::SystemTime,
    snapshot: std::time::SystemTime,
    state: &crate::query_runner::RunState,
) -> bool {
    read_at == snapshot && matches!(state, crate::query_runner::RunState::Finished { .. })
}

/// The statement and its Open in Query action come from the same lens
/// choice, even if that choice changes before the click is handled.
struct ShownQuery {
    compiled: CompiledFilter,
    run: bool,
}

fn shown_for(shell: &Shell, id: DatabaseId) -> Option<Result<ShownQuery, FilterError>> {
    let frame = shell.explore_frame(id)?;
    if frame.lens == Lens::Reader
        && let Some(compiled) = shell.explore.get(id)?.reader.shown()
    {
        return Some(Ok(ShownQuery {
            compiled,
            run: false,
        }));
    }
    shown_query(frame, lens_choice(shell, id))
}

fn shown_query(
    frame: &ExploreFrame,
    choice: LensChoice,
) -> Option<Result<ShownQuery, FilterError>> {
    let run = match choice {
        LensChoice::Nodes | LensChoice::Vectors { .. } => false,
        LensChoice::Map(_) | LensChoice::Time { .. } => true,
    };
    Some(show_cypher_for(frame, &choice)?.map(|compiled| ShownQuery { compiled, run }))
}

impl ShownQuery {
    fn open(&self, shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
        shell.close_explore_popover(id, cx);
        shell.open_in_query(
            id,
            self.compiled.statement.clone(),
            self.compiled.params.clone(),
            cx,
        );
        if self.run {
            shell.run_query(id, RunKind::Run, cx);
        }
    }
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
        self.sync_explore_label(id, cx);
    }

    /// Keep the UI in sync after a label or date-property choice (#437).
    fn sync_explore_label(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        if let Some(filter) = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| db.explore().frame.filter())
            && let Some(tab) = self.explore.get_mut(id)
        {
            tab.graph.forget_include_unless(&filter.label);
        }
        self.close_explore_popover(id, cx);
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
        self.explore_frame_mut(id)
            .ok_or("no label is chosen in the Explore filter")?
            .add_text(TextMatch {
                text: text.to_owned(),
                property: Some(property.to_owned()),
                index: None,
            })
            .map_err(|_| "no label is chosen in the Explore filter")?;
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

    /// Whether the Graph or Table lens showing for `id` has read for the
    /// filter as it is: it started a read and none is running. True for the
    /// other lenses, and with no label chosen.
    pub(crate) fn explore_lens_settled(&self, id: DatabaseId, cx: &gpui::App) -> bool {
        let (Some(frame), Some(tab)) = (self.explore_frame(id), self.explore.get(id)) else {
            return false;
        };
        if frame.lens == Lens::Reader {
            return tab.reader.settled();
        }
        let Some(filter) = frame.filter() else {
            return true;
        };
        match frame.lens {
            Lens::Graph => {
                tab.graph.query_for(filter).ok().as_ref() == tab.graph.ran_for()
                    && !tab.graph.is_busy(cx)
            }
            Lens::Table => tab.table.read_for(filter) && !tab.table.is_busy(cx),
            Lens::Vectors => tab.vectors.settled(),
            _ => true,
        }
    }

    /// A count for the inactive bulk scope, without reading all matching ids.
    pub(in crate::shell) fn explore_match_count(
        &self,
        id: DatabaseId,
        cx: &gpui::App,
    ) -> Option<u64> {
        let tab = self.explore.get(id)?;
        let db = self.route.workspace().get(id)?;
        let snapshot = db.session()?.snapshot_time();
        if !self.explore_lens_settled(id, cx) {
            return None;
        }
        match db.explore().frame.lens {
            Lens::Graph => tab.graph.match_count(snapshot, cx),
            Lens::Table => tab.table.match_count(snapshot, cx),
            _ => None,
        }
    }

    /// Selects the `n`-th node, from 0, of the Graph lens's sample or the
    /// Table lens's page showing for `id`, as a click on it does.
    pub(crate) fn select_lens_node(
        &mut self,
        id: DatabaseId,
        n: usize,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let lens = self.explore_frame(id).ok_or("no database is open")?.lens;
        let node = match lens {
            Lens::Graph => self
                .route
                .workspace()
                .get(id)
                .and_then(|db| db.graph(DatabaseTab::Explore))
                .and_then(|model| model.nodes().get(n))
                .map(|node| node.id.clone()),
            Lens::Table => self
                .explore
                .get(id)
                .and_then(|tab| tab.table.table())
                .and_then(|table| table.read(cx).node_id_at(n)),
            _ => return Err("the Graph or Table lens is not showing"),
        }
        .ok_or("the lens has no node at that index")?;
        self.select_result_element(id, Some(Selected::Node(node.into())), cx);
        Ok(())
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
        Some(shown_for(self, id)?.map(|q| q.compiled))
    }
}

#[cfg(test)]
mod tests;
