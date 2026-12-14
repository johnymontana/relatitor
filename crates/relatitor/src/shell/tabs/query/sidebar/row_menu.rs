//! The More menu of a saved or library row in the Query sidebar (issue #385).
//!
//! With every action drawn as a button, a row at the default sidebar width
//! (204) had room for only `MATCH…` of its statement. A saved row now ends in
//! one More button; a library row keeps Run, its main act, and a More button.
//! More opens a [`ContextMenu`] under it with the other actions, each of which
//! calls exactly the method its old button called: what they do is unchanged.
//!
//! - Saved row: Copy to library, Move to library, Rename, then Delete (asks
//!   first).
//! - Library row: Copy to this database, Rename, then Delete (asks first).
//!
//! Shift-F10 on the focused row or Enter or Space on its More button opens
//! the menu and gives it focus (issue #406). Up and Down move, Enter picks,
//! Escape closes (ADR-0010, the `ContextMenu` key context). Focus returns to
//! the original control unless the pick moved it on (Rename gives the name
//! field the focus).
//!
//! One menu is open at a time in a database's sidebar ([`OpenRowMenu`] in its
//! `SidebarState`). It keeps the name the row had when it opened: if the list
//! changes under it, it is no longer drawn, and a pick on a row whose name is
//! not the same does nothing. A change to the library closes it.

use gpui::{
    Anchor, AnyElement, Context, DismissEvent, Div, Entity, FocusHandle, Focusable, Subscription,
    Window, actions, anchored, deferred, div, point, prelude::*, px,
};
use relatitor_core::query::library::Transfer;
use relatitor_core::shell::DatabaseId;

use super::SavedEdit;

use crate::icons::Icon;
use crate::shell::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError, Shell};
use crate::ui::button::Button;
use crate::ui::context_menu::{ContextMenu, MenuItem};

actions!(sidebar, [ShowRowMenu]);

/// The key context of a saved or library row (issue #406).
pub const CONTEXT: &str = "SidebarRow";

pub fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(
        ActionEntry::new::<ShowRowMenu>(
            "sidebar.open_row_menu",
            "Open the More menu",
            ActionScope::Sidebar,
            MapsTo::AppOnly,
        )
        .shortcut("shift-f10", Some(CONTEXT), "Shift+F10"),
    )
}

/// The tooltip and accessible name of a row's More button.
pub const MORE_LABEL: &str = "More actions";

/// Which row a More menu belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowMenu {
    /// Saved statement `n` of the database showing.
    Saved(usize),
    /// Library query `n`.
    Library(usize),
}

impl RowMenu {
    /// All controls in a row use the same list prefix and index.
    pub(super) fn selector(self, control: &str) -> String {
        let (list, at) = match self {
            Self::Saved(at) => ("saved", at),
            Self::Library(at) => ("library", at),
        };
        format!("{list}-{control}-{at}")
    }

    /// The items of the row's menu, in order. Delete is last, after a
    /// separator.
    pub fn actions(self) -> &'static [RowAction] {
        match self {
            Self::Saved(_) => &[
                RowAction::CopyToLibrary,
                RowAction::MoveToLibrary,
                RowAction::Rename,
                RowAction::Delete,
            ],
            Self::Library(_) => &[
                RowAction::CopyToDatabase,
                RowAction::Rename,
                RowAction::Delete,
            ],
        }
    }
}

/// An action in a row's More menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAction {
    /// A saved row's Copy to library.
    CopyToLibrary,
    /// A saved row's Move to library.
    MoveToLibrary,
    /// A library row's Copy to this database.
    CopyToDatabase,
    Rename,
    /// Asks first.
    Delete,
}

impl RowAction {
    /// The item's words, as the old button's tooltip said them.
    pub fn label(self) -> &'static str {
        match self {
            Self::CopyToLibrary => "Copy to library",
            Self::MoveToLibrary => "Move to library",
            Self::CopyToDatabase => "Copy to this database",
            Self::Rename => "Rename",
            Self::Delete => "Delete",
        }
    }

    /// The item's icon, the old button's.
    pub fn icon(self) -> Icon {
        match self {
            Self::CopyToLibrary | Self::CopyToDatabase => Icon::Copy,
            Self::MoveToLibrary => Icon::Send,
            Self::Rename => Icon::Edit,
            Self::Delete => Icon::Trash,
        }
    }

    /// The debug selector of the item in `row`'s menu, the old button's:
    /// `saved-rename-1`.
    pub fn selector(self, row: RowMenu) -> String {
        let what = match self {
            Self::CopyToLibrary => "copy-to-library",
            Self::MoveToLibrary => "move-to-library",
            Self::CopyToDatabase => "copy-to-database",
            Self::Rename => "rename",
            Self::Delete => "delete",
        };
        row.selector(what)
    }
}

/// The More menu open in a database's sidebar.
pub struct OpenRowMenu {
    pub row: RowMenu,
    /// The row's name when the menu opened.
    pub name: String,
    pub menu: Entity<ContextMenu>,
    _subscription: Subscription,
}

impl OpenRowMenu {
    /// The menu, if it belongs to `row` and the row is still `name`.
    pub fn for_row(&self, row: RowMenu, name: &str) -> Option<Entity<ContextMenu>> {
        (self.row == row && self.name == name).then(|| self.menu.clone())
    }
}

/// Finish a saved or library row. Its tab stops share one shortcut. The menu
/// itself is a child, so drop the row context while the menu has focus.
pub(super) fn row_with_menu(
    content: Div,
    id: DatabaseId,
    row: RowMenu,
    menu: Option<Entity<ContextMenu>>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    content
        .flex()
        .items_center()
        .gap(px(2.))
        .mx(px(4.))
        .when(menu.is_none(), |this| {
            this.key_context(CONTEXT).on_action(cx.listener(
                move |shell, _: &ShowRowMenu, window, cx| shell.open_row_menu(id, row, window, cx),
            ))
        })
        .child(more_button(id, row, menu, cx))
        .into_any_element()
}

/// A row's More button, with its menu under it when it is open. The menu
/// drops down from the button, its right edge on the button's, and moves to
/// the other side when it would leave the window.
fn more_button(
    id: DatabaseId,
    row: RowMenu,
    menu: Option<Entity<ContextMenu>>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    div()
        .debug_selector(move || row.selector("more"))
        .child(
            Button::icon_only(row.selector("more"), Icon::More, MORE_LABEL).on_click(
                cx.listener(move |shell, _, window, cx| shell.open_row_menu(id, row, window, cx)),
            ),
        )
        .when_some(menu, |this, menu| {
            this.child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .offset(point(px(26.), px(28.)))
                        .child(menu),
                )
                .with_priority(2),
            )
        })
        .into_any_element()
}

impl Shell {
    /// The row whose More menu is open in database `id`'s sidebar.
    pub(in crate::shell) fn open_row_menu_of(&self, id: DatabaseId) -> Option<RowMenu> {
        self.query
            .get(id)
            .and_then(|tab| tab.sidebar.row_menu.as_ref())
            .map(|open| open.row)
    }

    /// The name of `row` now, if it has one.
    fn row_name(&self, id: DatabaseId, row: RowMenu) -> Option<String> {
        match row {
            RowMenu::Saved(at) => self.saved_name_at(id, at),
            RowMenu::Library(at) => self.library_name_at(at),
        }
    }

    /// Opens `row`'s More menu in database `id`'s sidebar, closing any other,
    /// and gives it the focus. Nothing runs until an item is picked.
    pub(in crate::shell) fn open_row_menu(
        &mut self,
        id: DatabaseId,
        row: RowMenu,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let Some(name) = self.row_name(id, row) else {
            return;
        };
        if self.query.get(id).is_none() {
            return;
        }
        let back: Option<FocusHandle> = window.focused(cx);
        let shell = cx.entity().downgrade();
        let menu = ContextMenu::new(window, cx, |mut menu| {
            for (n, &action) in row.actions().iter().enumerate() {
                if action == RowAction::Delete && n > 0 {
                    menu = menu.separator();
                }
                let shell = shell.clone();
                let name = name.clone();
                let item = MenuItem::new(action.label())
                    .icon(action.icon())
                    .selector(action.selector(row))
                    .on_select(move |window, cx| {
                        shell
                            .update(cx, |shell, cx| {
                                shell.pick_row_action(id, row, &name, action, window, cx)
                            })
                            .ok();
                    });
                menu = menu.item(if action == RowAction::Delete {
                    item.danger()
                } else {
                    item
                });
            }
            menu
        });
        let subscription = cx.subscribe_in(
            &menu,
            window,
            move |shell, menu, _: &DismissEvent, window, cx| {
                // Before the menu is dropped: whether the focus is still in it.
                let in_menu = menu.read(cx).focus_handle(cx).contains_focused(window, cx);
                if let Some(tab) = shell.query.get_mut(id)
                    && tab
                        .sidebar
                        .row_menu
                        .as_ref()
                        .is_some_and(|open| open.menu == *menu)
                {
                    tab.sidebar.row_menu = None;
                }
                // A pick that moved the focus on (Rename) keeps it there.
                if in_menu && let Some(back) = &back {
                    window.focus(back, cx);
                }
                cx.notify();
            },
        );
        if let Some(tab) = self.query.get_mut(id) {
            tab.sidebar.row_menu = Some(OpenRowMenu {
                row,
                name,
                menu,
                _subscription: subscription,
            });
        }
        cx.notify();
    }

    /// A Library edit changes indices in every tab. A new-query draft
    /// and database-local controls have no Library index.
    pub(super) fn library_rows_changed(&mut self) {
        self.library.confirm_delete = None;
        for db in self.route.workspace().iter() {
            let Some(tab) = self.query.get_mut(db.id()) else {
                continue;
            };
            let sidebar = &mut tab.sidebar;
            if matches!(sidebar.editing, Some(SavedEdit::RenameLibrary(_))) {
                sidebar.editing = None;
            }
            if matches!(
                sidebar.row_menu.as_ref().map(|m| m.row),
                Some(RowMenu::Library(_))
            ) {
                sidebar.row_menu = None;
            }
        }
    }

    /// Only this database's saved rows were replaced.
    pub(super) fn saved_rows_changed(&mut self, id: DatabaseId) {
        let Some(tab) = self.query.get_mut(id) else {
            return;
        };
        let sidebar = &mut tab.sidebar;
        sidebar.confirm_delete = None;
        if matches!(sidebar.editing, Some(SavedEdit::Rename(_))) {
            sidebar.editing = None;
        }
        if matches!(
            sidebar.row_menu.as_ref().map(|m| m.row),
            Some(RowMenu::Saved(_))
        ) {
            sidebar.row_menu = None;
        }
    }

    /// An item of `row`'s menu was picked: calls what the row's button used
    /// to. A row whose name is no longer `name` is left alone.
    fn pick_row_action(
        &mut self,
        id: DatabaseId,
        row: RowMenu,
        name: &str,
        action: RowAction,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        if self.row_name(id, row).as_deref() != Some(name) {
            return;
        }
        match (row, action) {
            (RowMenu::Saved(_), RowAction::CopyToLibrary) => {
                self.copy_saved_to_library(id, name, Transfer::Copy, cx)
            }
            (RowMenu::Saved(_), RowAction::MoveToLibrary) => {
                self.copy_saved_to_library(id, name, Transfer::Move, cx)
            }
            (RowMenu::Saved(at), RowAction::Rename) => self.start_renaming(id, at, window, cx),
            (RowMenu::Saved(at), RowAction::Delete) => self.ask_to_delete_saved(id, at, cx),
            (RowMenu::Library(_), RowAction::CopyToDatabase) => {
                self.copy_library_to_database(id, name, cx)
            }
            (RowMenu::Library(at), RowAction::Rename) => {
                self.start_renaming_library(id, at, window, cx)
            }
            (RowMenu::Library(at), RowAction::Delete) => self.ask_to_delete_library(id, at, cx),
            // Not in that row's menu.
            (RowMenu::Saved(_), RowAction::CopyToDatabase)
            | (RowMenu::Library(_), RowAction::CopyToLibrary | RowAction::MoveToLibrary) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_row_lists_its_old_buttons_with_delete_last() {
        assert_eq!(
            RowMenu::Saved(0).actions(),
            [
                RowAction::CopyToLibrary,
                RowAction::MoveToLibrary,
                RowAction::Rename,
                RowAction::Delete
            ]
        );
        assert_eq!(
            RowMenu::Library(0).actions(),
            [
                RowAction::CopyToDatabase,
                RowAction::Rename,
                RowAction::Delete
            ]
        );
    }

    #[test]
    fn items_keep_the_old_buttons_words_and_selectors() {
        let words: Vec<_> = RowMenu::Saved(1)
            .actions()
            .iter()
            .map(|a| (a.label(), a.selector(RowMenu::Saved(1))))
            .collect();
        assert_eq!(
            words,
            [
                ("Copy to library", "saved-copy-to-library-1".to_owned()),
                ("Move to library", "saved-move-to-library-1".to_owned()),
                ("Rename", "saved-rename-1".to_owned()),
                ("Delete", "saved-delete-1".to_owned()),
            ]
        );
        assert_eq!(
            RowAction::CopyToDatabase.selector(RowMenu::Library(0)),
            "library-copy-to-database-0"
        );
        assert_eq!(RowMenu::Library(2).selector("more"), "library-more-2");
        assert_eq!(RowMenu::Saved(0).selector("more"), "saved-more-0");
    }
}
