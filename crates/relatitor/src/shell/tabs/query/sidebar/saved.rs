//! The Saved queries section of the Query sidebar: a Save button, the name
//! field when saving or renaming, and one row per saved statement with Rename
//! and Delete, and Copy to library and Move to library (issue #54). A click
//! on a row loads it; nothing runs.

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use relatitor_core::query::history::first_line;
use relatitor_core::settings::SavedQuery;
use relatitor_core::shell::{DatabaseId, OpenDatabase};

use super::{SavedEdit, SidebarState, saved_list};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::Interaction;
use crate::ui::button::{Button, ButtonKind};
use crate::ui::interaction::Interactive;
use crate::ui::list_row::{format_count, row_look};
use crate::ui::section_caption::SectionCaption;
use crate::ui::switch::Switch;

/// The note under the name field while Keep parameter values is on.
/// Parameter values are saved with the statement, and a value can be a
/// secret (ADR-0034).
pub const VALUES_NOTE: &str = "Parameter values are saved with it. Values can hold secrets.";

/// The label of the switch beside the name field when saving (issue #273).
pub const KEEP_VALUES_LABEL: &str = "Keep parameter values";

/// The note under the name field while Keep parameter values is off.
pub const NAMES_ONLY_NOTE: &str = "Only the parameter names are saved.";

/// What the section says before the saved statements are read.
pub const LOADING: &str = "Loading saved queries…";

/// What the section says when nothing is saved.
pub const EMPTY: &str = "Save the statement in the editor to keep it here.";

/// The words of the Delete confirmation: `Delete People?`.
pub fn confirm_words(name: &str) -> String {
    format!("Delete {name}?")
}

fn muted_line(text: impl Into<SharedString>, theme: &Theme) -> AnyElement {
    SMALL
        .apply(div())
        .px(px(12.))
        .pb(px(4.))
        .text_color(theme.muted)
        .child(text.into())
        .into_any_element()
}

/// The Saved queries section for `db`.
pub fn section(
    db: &OpenDatabase,
    sidebar: Option<&SidebarState>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let id = db.id();
    let list = saved_list(db);
    let ready = list.is_some() && sidebar.is_some();
    let count = list.map_or(0, <[SavedQuery]>::len);
    let end = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(MONO.apply(div()).child(format_count(count as u64)))
        .child(
            div().debug_selector(|| "saved-save".into()).child(
                Button::icon_only("saved-save", Icon::Save, "Save the statement")
                    .disabled(!ready)
                    .on_click(
                        cx.listener(move |shell, _, window, cx| shell.start_saving(id, window, cx)),
                    ),
            ),
        );
    let caption = SectionCaption::new("Saved queries").end(end);
    let mut section = div()
        .debug_selector(|| "saved-section".into())
        .flex()
        .flex_col()
        .child(caption);
    let (Some(list), Some(sidebar)) = (list, sidebar) else {
        return section
            .child(muted_line(LOADING, &theme))
            .into_any_element();
    };
    if let Some(edit) = sidebar
        .editing
        .filter(|edit| !matches!(edit, SavedEdit::RenameLibrary(_)))
    {
        section = section.child(name_field(id, edit, sidebar, &theme, cx));
    }
    if let Some(at) = sidebar.confirm_delete
        && let Some(query) = list.get(at)
    {
        section = section.child(
            div()
                .debug_selector(|| "saved-confirm-delete".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .pb(px(6.))
                .child(
                    SMALL
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(confirm_words(&query.name)),
                )
                .child(
                    div()
                        .debug_selector(|| "saved-delete-confirm".into())
                        .child(
                            Button::new("saved-delete-confirm", "Delete")
                                .kind(ButtonKind::Danger)
                                .on_click(
                                    cx.listener(move |shell, _, _, cx| shell.delete_saved(id, cx)),
                                ),
                        ),
                )
                .child(Button::new("saved-delete-cancel", "Cancel").on_click(
                    cx.listener(move |shell, _, _, cx| shell.cancel_delete_saved(id, cx)),
                )),
        );
    }
    if list.is_empty() {
        return section.child(muted_line(EMPTY, &theme)).into_any_element();
    }
    let rows: Vec<AnyElement> = list
        .iter()
        .enumerate()
        .map(|(at, query)| saved_row(id, at, query, &theme, cx))
        .collect();
    section.children(rows).into_any_element()
}

/// The name field and the description field under it, their Save and
/// Cancel buttons, why a name was refused, and, when saving, the Keep
/// parameter values switch with a note on what is saved. The Library section
/// draws it too, to rename a library query.
pub(super) fn name_field(
    id: DatabaseId,
    edit: SavedEdit,
    sidebar: &SidebarState,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let confirm = match edit {
        SavedEdit::New => "Save",
        SavedEdit::Rename(_) | SavedEdit::RenameLibrary(_) => "Rename",
    };
    div()
        .debug_selector(|| "saved-name-field".into())
        .flex()
        .flex_col()
        .gap(px(4.))
        .px(px(8.))
        .pb(px(8.))
        .child(sidebar.name_input.clone())
        .child(
            div()
                .debug_selector(|| "saved-description-field".into())
                .child(sidebar.description_input.clone()),
        )
        .when_some(sidebar.name_error.clone(), |this, error| {
            this.child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "saved-name-error".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(4.))
                    .text_color(theme.danger)
                    .child(icon(Icon::Warning).size(px(12.)))
                    .child(error),
            )
        })
        .when(edit == SavedEdit::New, |this| {
            let keep = sidebar.keep_values;
            let (note, selector) = if keep {
                (VALUES_NOTE, "saved-values-note")
            } else {
                (NAMES_ONLY_NOTE, "saved-names-only-note")
            };
            this.child(
                div()
                    .debug_selector(|| "saved-keep-values".into())
                    .px(px(2.))
                    .child(
                        Switch::new("saved-keep-values", keep)
                            .label(KEEP_VALUES_LABEL)
                            .on_change(cx.listener(move |shell, on: &bool, _, cx| {
                                shell.set_saved_keep_values(id, *on, cx)
                            })),
                    ),
            )
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(move || selector.into())
                    .px(px(4.))
                    .text_color(theme.muted)
                    .child(note),
            )
        })
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(
                    div().debug_selector(|| "saved-name-submit".into()).child(
                        Button::new("saved-name-submit", confirm)
                            .kind(ButtonKind::Primary)
                            .on_click(
                                cx.listener(move |shell, _, _, cx| shell.submit_saved_name(id, cx)),
                            ),
                    ),
                )
                .child(
                    Button::new("saved-name-cancel", "Cancel").on_click(
                        cx.listener(move |shell, _, _, cx| shell.cancel_saved_edit(id, cx)),
                    ),
                ),
        )
        .into_any_element()
}

/// One saved statement: its name, its description when it has one, muted,
/// then its first line in Fira Code, muted; Copy to library, Move to library,
/// Rename and Delete at the end.
fn saved_row(
    id: DatabaseId,
    at: usize,
    query: &SavedQuery,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let text = div()
        .id(("saved-row", at))
        .debug_selector(move || format!("saved-row-{at}"))
        .flex()
        .flex_col()
        .justify_center()
        .flex_1()
        .min_w_0()
        .min_h(px(40.))
        .py(px(3.))
        .px(px(8.))
        .rounded(px(4.))
        .border_1()
        .child(
            BODY.apply(div())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(query.name.clone()),
        )
        .when(!query.description.trim().is_empty(), |this| {
            this.child(description_line(&query.description, theme))
        })
        .child(
            MONO.apply(div())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(theme.muted)
                .child(first_line(&query.statement)),
        );
    let text = Interactive::Live
        .apply(
            text,
            |state: Interaction| row_look(false, state, theme),
            theme,
        )
        .on_click(cx.listener(move |shell, _, _, cx| shell.open_saved_at(id, at, cx)));
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .mx(px(4.))
        .child(text)
        .child(
            div()
                .debug_selector(move || format!("saved-copy-to-library-{at}"))
                .child(
                    Button::icon_only(("saved-copy-to-library", at), Icon::Copy, "Copy to library")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.copy_saved_to_library_at(id, at, cx)
                        })),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("saved-move-to-library-{at}"))
                .child(
                    Button::icon_only(("saved-move-to-library", at), Icon::Send, "Move to library")
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.move_saved_to_library_at(id, at, cx)
                        })),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("saved-rename-{at}"))
                .child(
                    Button::icon_only(("saved-rename", at), Icon::Edit, "Rename").on_click(
                        cx.listener(move |shell, _, window, cx| {
                            shell.start_renaming(id, at, window, cx)
                        }),
                    ),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("saved-delete-{at}"))
                .child(
                    Button::icon_only(("saved-delete", at), Icon::Trash, "Delete").on_click(
                        cx.listener(move |shell, _, _, cx| shell.ask_to_delete_saved(id, at, cx)),
                    ),
                ),
        )
        .into_any_element()
}

/// A query's description, on one line, muted.
pub(super) fn description_line(description: &str, theme: &Theme) -> AnyElement {
    let line: String = description
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    SMALL
        .apply(div())
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_color(theme.muted)
        .child(line)
        .into_any_element()
}
