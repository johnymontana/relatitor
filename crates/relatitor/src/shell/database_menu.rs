//! The menu of open databases on the header's database name (issue #166).
//!
//! While a database is open, the name in the header is a button with a chevron.
//! A click opens a popover (ADR-0011) listing every open database in the order
//! it was opened: its name, its path in muted text, and a close button. The one
//! showing is marked with a check and the word "Showing", never by colour alone;
//! one still opening, one that failed to open and one closing carry a word too.
//! A click on a row shows that database, on the tab and with the selection it
//! last had, and closes the menu. A close button closes that database through
//! [`Shell::close_database`]; the menu stays open while another database is
//! left, and closes with the last one.
//!
//! The menu adds no action and no shortcut. From the keyboard, the trigger and
//! the rows are tab stops that Enter or Space press, Escape closes the menu and
//! puts the focus back on the name, and
//! the command palette lists the open databases and the `database.next`,
//! `database.previous` and `database.close` actions.
//!
//! [`menu_rows`] is what the menu lists, without UI, and is unit-tested.

use gpui::{AnyElement, Context, FocusHandle, Window, div, prelude::*, px};
use relatitor_core::shell::{DatabaseId, OpenState, Workspace};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme};
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::interaction::{Interaction, Interactive};
use crate::ui::list_row::row_look;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::section_caption::SectionCaption;
use crate::ui::tooltip::Tooltip;

use super::Shell;

/// The menu's width: wider than a popover's default, for the paths.
pub const MENU_WIDTH: f32 = 320.;

/// The trigger's tooltip.
pub const TRIGGER_TIP: &str = "Open databases";

/// The word beside the database showing.
pub const SHOWING_WORD: &str = "Showing";

/// Whether the menu is open, kept by the shell.
#[derive(Debug, Default)]
pub struct DatabaseMenuState {
    open: bool,
}

impl DatabaseMenuState {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// Where a listed database is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    Open,
    Opening,
    Failed,
    Closing,
}

impl RowState {
    fn of(state: &OpenState) -> Self {
        match state {
            OpenState::Opening => Self::Opening,
            OpenState::Open => Self::Open,
            OpenState::Failed(_) => Self::Failed,
            OpenState::Closing => Self::Closing,
        }
    }

    /// The word the row shows for this state; none for an open database.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Open => None,
            Self::Opening => Some("Opening…"),
            Self::Failed => Some("Could not open"),
            Self::Closing => Some("Closing…"),
        }
    }
}

/// One row of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuRow {
    pub id: DatabaseId,
    pub name: String,
    pub path: String,
    /// Whether this is the database showing.
    pub showing: bool,
    pub state: RowState,
}

impl MenuRow {
    /// The words after the name: "Showing", the state's word, or both.
    pub fn words(&self) -> Vec<&'static str> {
        self.showing
            .then_some(SHOWING_WORD)
            .into_iter()
            .chain(self.state.word())
            .collect()
    }

    /// Whether the row can be chosen, and closed: not while it is closing.
    pub fn is_live(&self) -> bool {
        self.state != RowState::Closing
    }
}

/// Every open database, in the order it was opened, the one showing marked.
pub fn menu_rows(workspace: &Workspace) -> Vec<MenuRow> {
    let showing = workspace.active_id();
    workspace
        .iter()
        .map(|db| MenuRow {
            id: db.id(),
            name: db.database().name.clone(),
            path: db.database().path().to_string_lossy().into_owned(),
            showing: Some(db.id()) == showing,
            state: RowState::of(db.state()),
        })
        .collect()
}

impl Shell {
    /// The menu's state.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn database_menu(&self) -> &DatabaseMenuState {
        &self.database_menu
    }

    /// Opens the menu, if a database is open (the `database-menu` start word).
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub(super) fn open_database_menu(&mut self, cx: &mut Context<Self>) -> bool {
        if self.route.workspace().is_empty() {
            return false;
        }
        self.database_menu.open = true;
        cx.notify();
        true
    }

    fn toggle_database_menu(&mut self, cx: &mut Context<Self>) {
        self.database_menu.open = !self.database_menu.open && !self.route.workspace().is_empty();
        cx.notify();
    }

    fn dismiss_database_menu(&mut self, cx: &mut Context<Self>) {
        self.database_menu.open = false;
        cx.notify();
    }

    /// Shows `id` and closes the menu.
    fn choose_from_database_menu(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        self.database_menu.open = false;
        self.activate_database(id, cx);
        cx.notify();
    }

    /// Closes database `id`. The menu stays open while another database is
    /// left that is not closing.
    fn close_from_database_menu(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        self.close_database(id, cx);
        let left = self
            .route
            .workspace()
            .iter()
            .any(|db| db.state() != &OpenState::Closing);
        if !left {
            self.database_menu.open = false;
        }
        cx.notify();
    }
}

/// The database name in the header. With a database open it is the menu's
/// trigger; with none open it is plain text (issue #270).
pub(super) fn name_and_menu(
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let route = shell.route();
    let [_, name] = route.breadcrumb();
    let name = name.to_owned();
    if route.workspace().is_empty() {
        return name_text(&theme, name).into_any_element();
    }
    let open = shell.database_menu.open;
    let rows = menu_rows(route.workspace());
    let entity = cx.entity().downgrade();
    // The focus goes back to the trigger when the menu closes, so Tab goes on
    // from there.
    let focus = window
        .use_keyed_state("database-menu-trigger-focus", cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();

    let look = {
        let theme = theme.clone();
        move |state| row_look(false, state, &theme)
    };
    let trigger = Interactive::Live
        .apply(
            div()
                .id("database-menu-trigger")
                .debug_selector(|| "database-menu-trigger".into())
                .flex()
                .items_center()
                .min_w_0()
                .gap(px(4.))
                .px(px(4.))
                .rounded(px(4.))
                .border_1(),
            look,
            &theme,
        )
        .track_focus(&focus)
        .tooltip(Tooltip::text(format!("{TRIGGER_TIP} · {name}"), None))
        .child(name_text(&theme, name))
        .child(
            div()
                .flex_none()
                .text_color(theme.muted)
                .child(icon(Icon::ChevronDown).size(px(14.))),
        )
        .on_click(cx.listener(|this, _, _, cx| this.toggle_database_menu(cx)));

    let count = rows.len() as u64;
    let rows = rows
        .into_iter()
        .enumerate()
        .map(|(n, row)| menu_row(n, row, &theme, &focus, cx));
    let panel = popover_panel(&theme)
        .id("database-menu-list")
        .debug_selector(|| "database-menu".into())
        .w(px(MENU_WIDTH))
        .max_h(px(420.))
        .overflow_y_scroll()
        .gap(px(2.))
        .child(SectionCaption::new("Open databases").count(count))
        .children(rows);

    Popover::new("database-menu", open)
        .shrink_trigger()
        .trigger(trigger)
        .content(panel)
        .on_dismiss(move |window, cx| {
            entity
                .update(cx, |shell, cx| shell.dismiss_database_menu(cx))
                .ok();
            window.focus(&focus, cx);
        })
        .into_any_element()
}

fn name_text(theme: &Theme, name: String) -> gpui::Div {
    div()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(theme.text)
        .min_w_0()
        .max_w(px(360.))
        .text_ellipsis_middle()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(name)
}

/// One database in the menu: a check for the one showing, the name and its
/// words, the path, and a close button.
fn menu_row(
    n: usize,
    row: MenuRow,
    theme: &Theme,
    trigger: &FocusHandle,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let trigger = trigger.clone();
    let id = row.id;
    let showing = row.showing;
    let live = row.is_live();
    let words = row.words().join(" · ");
    let failed = row.state == RowState::Failed;
    let mark = div()
        .flex_none()
        .w(px(14.))
        .text_color(if failed { theme.warn } else { theme.accent })
        .when(showing && !failed, |this| {
            this.child(icon(Icon::Check).size(px(14.)))
        })
        .when(failed, |this| this.child(icon(Icon::Warning).size(px(14.))));
    let first_line = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .when(showing, |this| this.font_weight(gpui::FontWeight::SEMIBOLD))
                .child(row.name.clone()),
        )
        .when(!words.is_empty(), |this| {
            this.child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .text_color(theme.muted)
                    .child(words),
            )
        });
    let path = SMALL
        .apply(div())
        .text_color(theme.muted)
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(row.path.clone());
    let text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .child(first_line)
        .child(path);
    let close = live.then(|| {
        div()
            .flex_none()
            .debug_selector(move || format!("database-menu-close-{n}"))
            .child(
                Button::icon_only(
                    ("database-menu-close", n),
                    Icon::Close,
                    format!("Close {}", row.name),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_from_database_menu(id, cx);
                })),
            )
    });
    let element = div()
        .id(("database-menu-row", n))
        .debug_selector(move || format!("database-menu-row-{n}"))
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(4.))
        .border_1()
        .child(mark)
        .child(text)
        .children(close);
    let mode = Interactive::new(false, (!live).then_some(Interaction::Rest));
    let look_theme = theme.clone();
    mode.apply(
        element,
        move |state| row_look(showing, state, &look_theme),
        theme,
    )
    .when(live, |this| {
        this.on_click(cx.listener(move |this, _, window, cx| {
            this.choose_from_database_menu(id, cx);
            window.focus(&trigger, cx);
        }))
    })
    .into_any_element()
}

#[cfg(test)]
mod tests;
