//! The simple home screen (issue #17), until fleet home (M5) and Overview's own
//! empty state (issue #18) replace it: how to open a database, and the recently
//! opened ones. It shows in the database scope while nothing is open, and at the
//! top of the fleet scope.
//!
//! Listing the recents never opens a store (ADR-0037): each row shows the path
//! as it was recorded, and a click opens it read-only.

use std::path::Path;

use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};

use super::Shell;
use crate::icons::{Icon, icon};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::interaction::Interactive;
use crate::ui::list_row::row_look;
use crate::ui::section_caption::SectionCaption;

/// The line under the Open button.
pub const DROP_HINT: &str = "or drop a folder or a .rl file on the window";

/// What the recents list says while it is empty.
pub const NO_RECENTS: &str = "The databases you open are listed here.";

/// The name a recent row shows: the store's file or folder name.
pub fn recent_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The home screen. See the module documentation.
pub fn home(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let theme = cx.theme().clone();
    let recents = shell.recents().to_vec();
    let rows = recents.into_iter().enumerate().map(|(index, path)| {
        let name = recent_name(&path);
        let shown = SharedString::from(path.display().to_string());
        let element = div()
            .id(("recent", index))
            .debug_selector(move || format!("recent-{index}"))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(4.))
            .rounded(px(4.))
            .border_1()
            .child(
                div()
                    .flex_none()
                    .text_color(theme.muted)
                    .child(icon(Icon::Database).size(px(14.))),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(div().whitespace_nowrap().child(name))
                    .child(
                        SMALL
                            .apply(div())
                            .text_color(theme.muted)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(shown),
                    ),
            );
        Interactive::Live
            .apply(element, |state| row_look(false, state, &theme), &theme)
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.open_recent(&path, cx);
            }))
    });
    let list = div().flex().flex_col().gap(px(2.)).children(rows).when(
        shell.recents().is_empty(),
        |this| {
            this.child(
                SMALL
                    .apply(div())
                    .px(px(12.))
                    .text_color(theme.muted)
                    .child(NO_RECENTS),
            )
        },
    );
    div()
        .id("home")
        .debug_selector(|| "home".into())
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(px(560.))
                .p(px(24.))
                .gap(px(12.))
                .child(HEADING.text("Open a database"))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(
                            Button::new("open-database", "Open…")
                                .kind(ButtonKind::Primary)
                                .icon(Icon::Database)
                                .on_click(cx.listener(|shell, _, _, cx| shell.open_dialog(cx))),
                        )
                        .child(SMALL.apply(div()).text_color(theme.muted).child(DROP_HINT)),
                )
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Every database opens read-only, as a snapshot."),
                )
                .child(
                    div()
                        .pt(px(12.))
                        .child(SectionCaption::new("Recent").rule()),
                )
                .child(list),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recent_is_named_after_its_file_or_folder() {
        assert_eq!(recent_name(Path::new("/data/movies.rl")), "movies.rl");
        assert_eq!(recent_name(Path::new("/data/movies")), "movies");
        assert_eq!(recent_name(Path::new("/")), "/");
    }
}
