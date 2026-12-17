//! The command palette (issue #36): ⌘K (Ctrl+K on Windows and Linux) opens a
//! list under the title-bar search field, which becomes its input. It searches
//! every action in the registry, the open databases, the recents, and the labels
//! and saved queries of the database showing ([`items`]); the core ranks them
//! (`relatitor_core::shell::palette`).
//!
//! The palette is a native popover (ADR-0011): its trigger is the search field
//! and its panel is the list, drawn by GPUI over everything, the graph page too.
//! A click outside closes it, and a click on the graph page only closes it.
//!
//! Keys. ⌘K is a command shortcut with no key context, so it opens the palette
//! wherever the focus is, the graph page included (ADR-0010). Inside, Up and Down
//! move the selection, Enter picks, Escape closes: component keys bound in the
//! palette's key context only ([`key_bindings`]), as the editor's completion
//! keys are, not registry actions.
//!
//! Focus. Opening notes where the focus was and which actions a handler takes
//! from there, before it moves the focus to the search field. An action no
//! handler takes from there is greyed with "Not available here" and cannot be
//! picked. Picking or closing puts the focus back first, then runs what was
//! picked, so an action reaches the handler it would have reached by its
//! shortcut. Focus that has gone meanwhile, as with a database closed, falls
//! back to the shell.
//!
//! The shell's root also handles the actions whose handler sits deeper, so they
//! work from the palette wherever the focus was: Run on the Query tab, and
//! Reload on the Overview (#198), and the Explore tab's Show Cypher, Clear
//! filter and lens actions (#395).
//!
//! Nodes (issue #53). After the ranked entries comes a Nodes group: the text
//! also searches the nodes of the database showing, debounced, through its
//! fulltext indexes or a slower fallback ([`nodes`]). Its rows that can be
//! picked are the hits and, per label, a row that pins the search as the
//! Explore tab's text filter; headers and notices are skipped by Up and Down.

mod items;
mod nodes;
mod rows;

use std::collections::HashSet;

use gpui::{
    AnyElement, Context, Entity, FocusHandle, Focusable as _, InteractiveElement, KeyBinding,
    MouseButton, ScrollHandle, Window, actions, div, prelude::*, px,
};
use relatitor_core::query::RunKind;
use relatitor_core::settings::{Lens, ThemeChoice};
use relatitor_core::shell::palette::rank;
use relatitor_core::shell::{DatabaseRef, DatabaseTab, OpenState, Route, Scope, Selected};

pub use items::PaletteItem;
#[cfg_attr(not(test), allow(unused_imports))]
pub use nodes::{FALLBACK_NOTICE, NodeRow, SEARCH_DEBOUNCE, SEARCHING};

use super::{Shell, ShowShortcuts, UseAutoTheme, UseDarkTheme, UseLightTheme, registry};
use crate::theme;
use crate::ui::popover::Popover;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::virtual_list::VirtualListState;
use rows::{NodeChoice, panel};

actions!(
    palette,
    [
        /// Open the command palette.
        OpenPalette,
        /// Select the next row of the palette.
        SelectNext,
        /// Select the previous row of the palette.
        SelectPrevious,
        /// Pick the selected row.
        Choose,
        /// Close the palette.
        Close,
    ]
);

/// The key context of the palette, around its search field while it is open.
pub const CONTEXT: &str = "CommandPalette";

/// The search field inside the palette. Enter and Escape are bound here so that
/// they win over the field's own Submit and Clear: a binding at the same depth
/// added later wins, and the shell's bindings are added after the components'.
const IN_FIELD: &str = "CommandPalette > TextInput";

/// The palette's keys, each in its key context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    vec![
        KeyBinding::new("down", SelectNext, Some(CONTEXT)),
        KeyBinding::new("up", SelectPrevious, Some(CONTEXT)),
        KeyBinding::new("enter", Choose, Some(IN_FIELD)),
        KeyBinding::new("escape", Close, Some(IN_FIELD)),
    ]
}

/// The height of one row.
const ROW_HEIGHT: f32 = 30.;

/// How many rows show before the list scrolls.
pub const VISIBLE_ROWS: usize = 10;

/// The width of the panel.
const PANEL_WIDTH: f32 = 480.;

/// What a greyed action says.
pub const NOT_AVAILABLE: &str = "Not available here";

/// The palette's state, kept by the shell.
pub struct PaletteState {
    open: bool,
    /// Where the focus was when the palette opened; None for the shell itself.
    previous_focus: Option<FocusHandle>,
    entries: Vec<items::Entry>,
    /// Indices into `entries`, best match first.
    ranked: Vec<usize>,
    /// The selected row, an index into `ranked`.
    selected: usize,
    list: VirtualListState,
    /// The scroll position of the Settings page, so that Show the keyboard
    /// shortcuts can bring its section into view.
    settings_scroll: ScrollHandle,
    /// The Nodes group after the ranked entries (issue #53).
    nodes: nodes::NodeSearch,
}

// The readers are for the tests; the shell reads the fields.
#[cfg_attr(not(test), allow(dead_code))]
impl PaletteState {
    pub fn new() -> Self {
        Self {
            open: false,
            previous_focus: None,
            entries: Vec::new(),
            ranked: Vec::new(),
            selected: 0,
            list: VirtualListState::fixed(0, px(ROW_HEIGHT)),
            settings_scroll: ScrollHandle::new(),
            nodes: nodes::NodeSearch::default(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The items listed, best match first, each with whether it can be picked.
    pub fn listed(&self) -> Vec<(&PaletteItem, bool)> {
        self.ranked
            .iter()
            .map(|&index| (&self.entries[index].item, self.entries[index].enabled))
            .collect()
    }

    /// The selected row: an index into [`listed`](Self::listed), or past its
    /// end into [`node_rows`](Self::node_rows).
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The rows of the Nodes group, after the listed entries.
    pub fn node_rows(&self) -> &[NodeRow] {
        self.nodes.rows()
    }

    /// The search behind the Nodes group.
    pub fn node_search(&self) -> &nodes::NodeSearch {
        &self.nodes
    }

    /// The nodes the Nodes group lists, in order, as items.
    pub fn node_items(&self) -> Vec<PaletteItem> {
        let Some(db) = self.nodes.shown_db() else {
            return Vec::new();
        };
        self.nodes
            .rows()
            .iter()
            .filter_map(|row| match row {
                NodeRow::Hit { hit } => self.nodes.hit(*hit).map(|hit| PaletteItem::Node {
                    db,
                    id: hit.element_id(),
                    label: hit.label.clone(),
                }),
                _ => None,
            })
            .collect()
    }

    /// Every row: the ranked entries, then the Nodes group.
    fn row_count(&self) -> usize {
        self.ranked.len() + self.nodes.rows().len()
    }

    /// Whether row `row` can be selected: any entry (a greyed one says why it
    /// cannot be picked), and the hits and pin rows of the Nodes group.
    fn selectable(&self, row: usize) -> bool {
        row < self.ranked.len()
            || self
                .nodes
                .rows()
                .get(row - self.ranked.len())
                .is_some_and(NodeRow::pickable)
    }

    /// The Nodes group changed: the list's length follows, and the selection
    /// moves off a row that cannot be selected.
    fn rows_changed(&mut self) {
        let count = self.row_count();
        self.list.set_count(count);
        if count == 0 {
            self.selected = 0;
            return;
        }
        if self.selected >= count || !self.selectable(self.selected) {
            let from = self.selected.min(count - 1);
            self.selected = (from..count)
                .chain((0..from).rev())
                .find(|&row| self.selectable(row))
                .unwrap_or(0);
        }
    }

    /// The Settings page's scroll position.
    pub fn settings_scroll(&self) -> &ScrollHandle {
        &self.settings_scroll
    }

    fn refilter(&mut self, query: &str) {
        let candidates: Vec<_> = self
            .entries
            .iter()
            .map(|entry| entry.candidate.clone())
            .collect();
        self.ranked = rank(query, &candidates);
        self.selected = 0;
        self.rows_changed();
        self.list.scroll_to(0);
    }

    fn step(&mut self, delta: isize) {
        let count = self.row_count();
        if count == 0 {
            return;
        }
        let last = count - 1;
        // The next row that can be selected that way; none, stay.
        let mut row = self.selected;
        loop {
            let next = row.saturating_add_signed(delta.signum()).min(last);
            if next == row {
                break;
            }
            row = next;
            if self.selectable(row) {
                self.selected = row;
                break;
            }
        }
        // Keep the selected row in view.
        let first = self.list.first_visible();
        if self.selected < first {
            self.list.scroll_to(self.selected);
        } else if self.selected >= first + VISIBLE_ROWS {
            self.list.scroll_to(self.selected + 1 - VISIBLE_ROWS);
        }
    }
}

impl Default for PaletteState {
    fn default() -> Self {
        Self::new()
    }
}

/// The search field changed: re-rank, or open the palette if it is closed, as
/// typing into the field does.
pub fn on_search_event(
    shell: &mut Shell,
    _: &Entity<TextInput>,
    event: &InputEvent,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    if *event != InputEvent::Changed {
        return;
    }
    if shell.palette.open {
        shell.palette_query_changed(cx);
    } else {
        shell.begin_palette(window, cx);
    }
}

/// The handlers the shell's root adds for the palette and the app actions.
pub fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    // The Map lens's search tools from anywhere (#50).
    let this = super::tabs::on_map_actions(this, cx);
    let this = super::tabs::reader::on_actions(this, cx);
    let this = super::tabs::vectors::on_actions(this, cx);
    let this = super::inspector::on_schema_link_actions(this, cx);
    let this = super::inspector::fields::on_actions(this, cx);
    this.on_action(cx.listener(|shell, _: &OpenPalette, window, cx| shell.open_palette(window, cx)))
        .on_action(|_: &UseAutoTheme, _, cx| theme::set_choice(ThemeChoice::Auto, cx))
        .on_action(|_: &UseDarkTheme, _, cx| theme::set_choice(ThemeChoice::Dark, cx))
        .on_action(|_: &UseLightTheme, _, cx| theme::set_choice(ThemeChoice::Light, cx))
        .on_action(cx.listener(|shell, _: &ShowShortcuts, _, cx| shell.show_shortcuts(cx)))
        // Run's own handler is the editor's, which wins while the editor has the
        // focus; from anywhere else on the Query tab this one runs it.
        .on_action(
            cx.listener(|shell, _: &crate::ui::code_editor::RunStatement, _, cx| {
                if let Some(id) = shell.showing_tab(DatabaseTab::Query) {
                    shell.run_query(id, RunKind::Run, cx);
                }
            }),
        )
        // Keep the editor controls available from the sidebar and inspector too.
        .on_action(
            cx.listener(|shell, _: &super::tabs::query::ToggleEditorWrap, _, cx| {
                if let Some(id) = shell.showing_tab(DatabaseTab::Query) {
                    shell.toggle_query_wrap(id, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|shell, _: &super::tabs::query::ToggleEditorSize, _, cx| {
                if let Some(id) = shell.showing_tab(DatabaseTab::Query) {
                    shell.toggle_editor_size(id, cx);
                }
            }),
        )
        // The Overview's own handler wins inside it; this one reloads it from
        // anywhere while a database shows (#198).
        .on_action(
            cx.listener(|shell, _: &super::tabs::OverviewReload, _, cx| {
                if shell.route.scope() == Scope::Database
                    && let Some(id) = shell.route.workspace().active_id()
                {
                    super::tabs::reload_overview(shell, id, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|shell, _: &super::tabs::RestoreFindings, _, cx| {
                if shell.route.scope() == Scope::Database
                    && let Some(id) = shell.route.workspace().active_id()
                {
                    shell.change_preferences(id, |prefs| prefs.dismissed_findings.clear(), cx);
                    shell.select_tab(DatabaseTab::Overview, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|shell, _: &super::tabs::JumpToSection, window, cx| {
                shell.pick_operate_section(window, cx)
            }),
        )
        // Shows the Operate tab's Back up and convert panel from anywhere (#56).
        .on_action(
            cx.listener(|shell, _: &super::tabs::OperateBackUp, window, cx| {
                shell.show_back_up(window, cx)
            }),
        )
        .on_action(
            cx.listener(|shell, _: &super::tabs::OperateImport, _, cx| shell.show_import(cx)),
        )
        .on_action(cx.listener(|shell, _: &super::tabs::OperateSync, _, cx| shell.show_sync(cx)))
        .on_action(
            cx.listener(|shell, _: &super::tabs::OperateExtensions, _, cx| {
                shell.show_extensions(cx)
            }),
        )
        // Shows the Operate tab's Serve panel from anywhere (#332).
        .on_action(
            cx.listener(|shell, _: &super::tabs::OperateServe, window, cx| {
                shell.show_serve(window, cx)
            }),
        )
        // The Explore tab's own handlers win while the focus is in it; these
        // act from anywhere else while the Explore tab shows (#395).
        .on_action(
            cx.listener(|shell, _: &super::tabs::ExploreShowCypher, _, cx| {
                if let Some(id) = shell.showing_tab(DatabaseTab::Explore) {
                    shell.open_show_cypher(id, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|shell, _: &super::tabs::ExploreClearFilter, _, cx| {
                if let Some(id) = shell.showing_tab(DatabaseTab::Explore) {
                    shell.clear_explore_filter(id, cx);
                }
            }),
        )
        .on_action(
            cx.listener(|s, _: &super::tabs::LensGraph, _, cx| s.explore_lens(Lens::Graph, cx)),
        )
        .on_action(
            cx.listener(|s, _: &super::tabs::LensTable, _, cx| s.explore_lens(Lens::Table, cx)),
        )
        .on_action(cx.listener(|s, _: &super::tabs::LensMap, _, cx| s.explore_lens(Lens::Map, cx)))
        .on_action(
            cx.listener(|s, _: &super::tabs::LensTime, _, cx| s.explore_lens(Lens::Time, cx)),
        )
        .on_action(
            cx.listener(|s, _: &super::tabs::LensVectors, _, cx| s.explore_lens(Lens::Vectors, cx)),
        )
        .on_action(
            cx.listener(|s, _: &super::tabs::LensReader, _, cx| s.explore_lens(Lens::Reader, cx)),
        )
}

/// The search field in the title bar, and under it, while open, the palette.
pub fn search(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let open = shell.palette.open;
    let trigger = div()
        .w_full()
        // Before the field takes the focus, so the palette knows where it was.
        .capture_any_mouse_down(
            cx.listener(|shell, event: &gpui::MouseDownEvent, window, cx| {
                if event.button == MouseButton::Left && !shell.palette.open {
                    shell.begin_palette(window, cx);
                }
            }),
        )
        .child(shell.search.clone());
    let weak = cx.entity().downgrade();
    let popover = Popover::new("command-palette", open)
        .focus_on_open(false)
        .trigger(trigger)
        .on_dismiss(move |window, cx| {
            weak.update(cx, |shell, cx| shell.close_palette(window, cx))
                .ok();
        })
        .when(open, |this| this.content(panel(shell, cx)));
    div()
        .w_full()
        .when(open, |this| {
            this.key_context(CONTEXT)
                .on_action(cx.listener(|shell, _: &SelectNext, _, cx| {
                    shell.palette.step(1);
                    cx.notify();
                }))
                .on_action(cx.listener(|shell, _: &SelectPrevious, _, cx| {
                    shell.palette.step(-1);
                    cx.notify();
                }))
                .on_action(cx.listener(|shell, _: &Choose, window, cx| {
                    shell.choose_palette(None, window, cx)
                }))
                .on_action(
                    cx.listener(|shell, _: &Close, window, cx| shell.close_palette(window, cx)),
                )
        })
        .child(popover)
        .into_any_element()
}

impl Shell {
    /// Opens the palette with an empty query, or empties the query of one open.
    pub(in crate::shell) fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.set_text("", cx));
        self.begin_palette(window, cx);
    }

    /// Opens the palette on what the search field holds, and gives the field the
    /// focus.
    fn begin_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.search.focus_handle(cx);
        if !self.palette.open {
            // Before the focus moves: where it was, and what reaches a handler
            // from there.
            self.palette.previous_focus = window.focused(cx).filter(|focus| *focus != field);
            let available: HashSet<&'static str> = window
                .available_actions(cx)
                .iter()
                .map(|action| action.name())
                .collect();
            self.palette.entries = items::build(self, &available);
            self.palette.open = true;
        }
        window.focus(&field, cx);
        self.palette_query_changed(cx);
    }

    /// The text of the open palette changed: re-ranks its entries at once and
    /// (re)arms the Nodes search's timer, so typing never waits on a search.
    pub(in crate::shell) fn palette_query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text().to_owned();
        self.palette.refilter(&query);
        self.arm_node_search(cx);
        self.refresh_node_rows(cx);
        cx.notify();
    }

    /// Closes the palette and puts the focus back where it was, or on the shell
    /// if that is no longer drawn.
    pub(in crate::shell) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.palette.open {
            return;
        }
        let previous = self.palette.previous_focus.take();
        self.palette.open = false;
        // Drops the timer and the runner, which cancels a running search.
        self.stop_node_search(cx);
        self.palette.nodes.reset();
        self.palette.entries.clear();
        self.palette.ranked.clear();
        self.palette.selected = 0;
        self.palette.list.set_count(0);
        self.search.update(cx, |search, cx| search.set_text("", cx));
        // Every element the shell draws reaches its root, which handles
        // OpenPalette: a handle for which it is not available is not drawn.
        let target = previous
            .filter(|focus| window.is_action_available_in(&OpenPalette, focus, cx))
            .unwrap_or_else(|| self.focus_handle.clone());
        window.focus(&target, cx);
        cx.notify();
    }

    /// Picks row `row` of the palette, or the selected row: closes the palette,
    /// puts the focus back, then does what the row stands for. A greyed row does
    /// nothing.
    fn choose_palette(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let row = row.unwrap_or(self.palette.selected);
        if row >= self.palette.ranked.len() {
            self.choose_node_row(row - self.palette.ranked.len(), window, cx);
            return;
        }
        let Some(entry) = self
            .palette
            .ranked
            .get(row)
            .and_then(|&index| self.palette.entries.get(index))
        else {
            return;
        };
        if !entry.enabled {
            return;
        }
        let item = entry.item.clone();
        self.close_palette(window, cx);
        match item {
            // After the focus is back: the action goes where its shortcut would.
            PaletteItem::Action(id) => {
                if let Some(entry) = registry().get(id) {
                    window.dispatch_action(entry.action(), cx);
                }
            }
            PaletteItem::Database(id) => self.activate_database(id, cx),
            PaletteItem::Recent(path) => {
                self.open_database(DatabaseRef::from_path(path), cx);
            }
            PaletteItem::Label(id, label) => self.show_label(id, label, cx),
            PaletteItem::SavedQuery(id, name) => self.load_saved_query(id, &name, cx),
            PaletteItem::Node { db, id, label } => self.open_search_hit(db, &id, &label, cx),
        }
    }

    /// Picks row `at` of the Nodes group: a hit selects its node, a pin row
    /// pins the search in the Explore tab. Headers and notices do nothing.
    fn choose_node_row(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let nodes = &self.palette.nodes;
        let Some(db) = nodes.shown_db() else {
            return;
        };
        let chosen = match nodes.rows().get(at) {
            Some(NodeRow::Hit { hit }) => nodes
                .hit(*hit)
                .map(|hit| NodeChoice::Hit(hit.element_id(), hit.label.clone())),
            Some(NodeRow::Pin { label, filter, .. }) => {
                Some(NodeChoice::Pin(label.clone(), filter.clone()))
            }
            _ => None,
        };
        let Some(chosen) = chosen else {
            return;
        };
        self.close_palette(window, cx);
        match chosen {
            NodeChoice::Hit(node, label) => self.open_search_hit(db, &node, &label, cx),
            NodeChoice::Pin(label, filter) => self.pin_search_filter(db, &label, filter, cx),
        }
    }

    /// Database `id` showing, with `label` in the inspector.
    fn show_label(
        &mut self,
        id: relatitor_core::shell::DatabaseId,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.activate_database(id, cx);
        self.navigate(cx, |route| {
            route.show_database();
            route.select(Some(Selected::Label(label)));
        });
    }

    /// Loads the query saved as `name` for database `id` into its Query tab,
    /// with its parameters, without running it: the Query sidebar's own seam
    /// (issue #34).
    fn load_saved_query(
        &mut self,
        id: relatitor_core::shell::DatabaseId,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        self.open_saved_query(id, name, cx);
    }

    /// Shows Settings, scrolled to the keyboard shortcuts.
    pub(in crate::shell) fn show_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.navigate(cx, Route::show_settings);
        self.palette
            .settings_scroll
            .scroll_to_top_of_item(super::pages::SHORTCUTS_ITEM);
    }

    /// The open database showing `tab`, if one is.
    fn showing_tab(&self, tab: DatabaseTab) -> Option<relatitor_core::shell::DatabaseId> {
        if self.route.scope() != Scope::Database {
            return None;
        }
        let db = self.route.workspace().active()?;
        (db.state() == &OpenState::Open && db.tab() == tab).then(|| db.id())
    }

    /// Shows `lens` from the shell's root, while the Explore tab shows (#395).
    /// A lens not offered is refused, as on the tab.
    fn explore_lens(&mut self, lens: Lens, cx: &mut Context<Self>) {
        if let Some(id) = self.showing_tab(DatabaseTab::Explore) {
            self.select_lens(id, lens, cx);
        }
    }

    /// Whether the palette is open.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn palette(&self) -> &PaletteState {
        &self.palette
    }

    /// Debug aid for the start word `palette`: a few seconds after start, gives
    /// the graph page of the database showing the keyboard and sends the
    /// palette's keys in-process, as a person pressing them would, then prints
    /// whether the page had the keyboard and whether the palette opened. Real
    /// keys on the page need a person (#119).
    #[cfg(debug_assertions)]
    pub fn check_palette_over_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            let page = this
                .update_in(cx, |shell, window, cx| {
                    let id = shell.route.workspace().active_id()?;
                    let page = shell.surfaces.get(id)?.read(cx).page_focus(cx)?;
                    window.focus(&page, cx);
                    Some(page)
                })
                .ok()
                .flatten();
            let keys = registry()
                .get(items::OPEN_ID)
                .and_then(|entry| entry.primary_shortcut())
                .map_or("", |shortcut| shortcut.keys);
            let had = cx
                .update(|window, cx| {
                    let had = page.as_ref().is_some_and(|page| page.is_focused(window));
                    if let Ok(keystroke) = gpui::Keystroke::parse(keys) {
                        window.dispatch_keystroke(keystroke, cx);
                    }
                    had
                })
                .unwrap_or(false);
            let open = this
                .update(cx, |shell, _| shell.palette.open)
                .unwrap_or(false);
            eprintln!(
                "relatitor: palette check: page had the keyboard: {had}; {keys} opened the palette: {open}"
            );
        })
        .detach();
    }
}

#[cfg(test)]
mod tests;
