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
//! Reload on the Overview (#198).

mod items;

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, InteractiveElement, KeyBinding,
    MouseButton, ScrollHandle, SharedString, Window, actions, div, prelude::*, px,
};
use relatitor_core::query::RunKind;
use relatitor_core::session::Params;
use relatitor_core::settings::ThemeChoice;
use relatitor_core::shell::palette::rank;
use relatitor_core::shell::{DatabaseRef, DatabaseTab, OpenState, Route, Scope, Selected};

pub use items::PaletteItem;

use super::{Shell, ShowShortcuts, UseAutoTheme, UseDarkTheme, UseLightTheme, registry};
use crate::theme::{self, ActiveTheme, with_alpha};
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::interaction::Interaction;
use crate::ui::list_row::row_look;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::virtual_list::{VirtualList, VirtualListState};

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

    /// The selected row, an index into [`listed`](Self::listed).
    pub fn selected(&self) -> usize {
        self.selected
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
        self.list.set_count(self.ranked.len());
        self.list.scroll_to(0);
    }

    fn step(&mut self, delta: isize) {
        if self.ranked.is_empty() {
            return;
        }
        let last = self.ranked.len() - 1;
        self.selected = self.selected.saturating_add_signed(delta).min(last);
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
        let query = shell.search.read(cx).text().to_owned();
        shell.palette.refilter(&query);
        cx.notify();
    } else {
        shell.begin_palette(window, cx);
    }
}

/// The handlers the shell's root adds for the palette and the app actions.
pub fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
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

/// What one row shows.
struct RowView {
    title: SharedString,
    note: Option<SharedString>,
    kind: Option<&'static str>,
    keys: Option<&'static str>,
    enabled: bool,
}

/// The panel: the ranked rows, or a line saying nothing matches.
fn panel(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let state = &shell.palette;
    let rows: Rc<Vec<RowView>> = Rc::new(
        state
            .ranked
            .iter()
            .map(|&index| {
                let entry = &state.entries[index];
                RowView {
                    title: entry.candidate.title.clone().into(),
                    note: entry.note.clone().map(Into::into),
                    kind: entry.candidate.kind.word(),
                    keys: entry.keys,
                    enabled: entry.enabled,
                }
            })
            .collect(),
    );
    let selected = state.selected;
    let weak = cx.entity().downgrade();
    let shown = rows.len().min(VISIBLE_ROWS);
    let body = if rows.is_empty() {
        SMALL
            .apply(div())
            .px(px(10.))
            .py(px(6.))
            .text_color(theme.muted)
            .child("Nothing matches")
            .into_any_element()
    } else {
        let row_theme = theme.clone();
        div()
            .h(px(ROW_HEIGHT * shown as f32))
            .child(VirtualList::new(
                "palette-results",
                &state.list,
                move |ix, _, _| {
                    let Some(row) = rows.get(ix) else {
                        return div().into_any_element();
                    };
                    let weak = weak.clone();
                    render_row(ix, row, ix == selected, &row_theme, move |window, cx| {
                        weak.update(cx, |shell, cx| shell.choose_palette(Some(ix), window, cx))
                            .ok();
                    })
                },
            ))
            .into_any_element()
    };
    popover_panel(&theme)
        .debug_selector(|| "command-palette".into())
        .w(px(PANEL_WIDTH))
        .p(px(4.))
        .gap(px(0.))
        .child(body)
        .into_any_element()
}

fn render_row(
    ix: usize,
    row: &RowView,
    selected: bool,
    theme: &crate::theme::Theme,
    choose: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let look = row_look(selected, Interaction::Rest, theme);
    let hover = row_look(selected, Interaction::Hover, theme).background;
    let muted = theme.muted;
    BODY.apply(div().id(("palette-row", ix)))
        .debug_selector(move || format!("palette-row-{ix}"))
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(ROW_HEIGHT))
        .px(px(10.))
        .rounded(px(4.))
        .bg(look.background)
        .text_color(if row.enabled { theme.text } else { muted })
        .when(row.enabled, |this| {
            this.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(move |_, window, cx| choose(window, cx))
        })
        .child(
            div()
                .flex_none()
                .max_w(px(260.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(row.title.clone()),
        )
        .child(
            SMALL
                .apply(div())
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(muted)
                .when_some(row.note.clone(), |this, note| this.child(note)),
        )
        .when_some(row.kind, |this, kind| {
            this.child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .px(px(5.))
                    .rounded(px(3.))
                    .bg(with_alpha(theme.text, 0.06))
                    .text_color(muted)
                    .child(kind),
            )
        })
        .when(!row.enabled, |this| {
            this.child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .text_color(muted)
                    .child(NOT_AVAILABLE),
            )
        })
        .when_some(row.keys, |this, keys| {
            this.child(MONO.apply(div()).flex_none().text_color(muted).child(keys))
        })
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
        let query = self.search.read(cx).text().to_owned();
        self.palette.refilter(&query);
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
    /// with its parameters, without running it.
    fn load_saved_query(
        &mut self,
        id: relatitor_core::shell::DatabaseId,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(saved) = self
            .route
            .workspace()
            .get(id)
            .and_then(|db| match db.preferences() {
                relatitor_core::shell::PreferencesState::Loaded(prefs) => prefs
                    .saved_queries
                    .iter()
                    .find(|saved| saved.name == name)
                    .cloned(),
                _ => None,
            })
        else {
            return;
        };
        let params: Params = saved
            .parameters
            .iter()
            .map(|param| (param.name.clone(), param.value.clone()))
            .collect();
        self.open_in_query(id, saved.statement, params, cx);
    }

    /// Shows Settings, scrolled to the keyboard shortcuts.
    fn show_shortcuts(&mut self, cx: &mut Context<Self>) {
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
