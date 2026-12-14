//! The headline tiles, the loading strip, and the words they use.

use gpui::{AnyElement, App, Context, SharedString, div, prelude::*, px};
use relatitor_core::catalog::{Count, Headline, format_size};
use relatitor_core::session::{SessionError, SnapshotFormat, StoreForm};
use relatitor_core::shell::DatabaseId;

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{CAPTION, HEADING, SMALL};
use crate::ui::button::Button;
use crate::ui::list_row::format_count;
use crate::ui::progress::InlineProgress;
use crate::ui::tooltip::Tooltip;

/// What an unknown count says when the pointer rests on it.
pub const UNKNOWN_TOOLTIP: &str = "Known once the store is opened";

/// The words of the loading strip.
pub const COUNTING: &str = "Counting…";

/// A count as a tile shows it: `12,408`, or `unknown`.
pub fn count_text(count: Count) -> String {
    match count {
        Count::Known(n) => format_count(n),
        Count::Unknown => "unknown".to_owned(),
    }
}

/// The store's form and snapshot format: `Folder · Parquet`, `.rl file · JSON`.
pub fn form_text(form: StoreForm, format: Option<&SnapshotFormat>) -> String {
    let form = match form {
        StoreForm::Directory => "Folder",
        StoreForm::Bundle => ".rl file",
        StoreForm::Memory => "In memory",
        StoreForm::Remote => "Remote · read-only",
        StoreForm::MarkdownVault => {
            return if format.is_some() {
                "Markdown vault · bootstrapped".into()
            } else {
                "Markdown vault · read-only in memory".into()
            };
        }
    };
    match format {
        Some(format) => format!("{form} · {format}"),
        None => form.to_owned(),
    }
}

/// Why counting did not finish, from the typed error (never its text), and
/// what the numbers shown are.
pub fn load_notice(err: &SessionError, has_cold: bool) -> String {
    let what = match err {
        SessionError::Cancelled => "Counting was stopped.".to_owned(),
        SessionError::TimedOut { limit } => format!(
            "Counting stopped after {} s, the statement timeout.",
            limit.as_secs().max(1)
        ),
        SessionError::Closed => "The database closed before counting finished.".to_owned(),
        other => format!("The catalog could not be read: {other}."),
    };
    let then = if has_cold {
        "The numbers shown come from the store's metadata. Reload to count again."
    } else {
        "Reload to count again."
    };
    format!("{what} {then}")
}

/// One tile: a caption and a value. An unknown value is muted, says
/// "unknown" and explains itself in a tooltip.
fn tile(theme: &Theme, caption: &'static str, value: String, unknown: bool) -> AnyElement {
    let value = HEADING
        .apply(div())
        .when(unknown, |this| this.text_color(theme.muted))
        .child(value);
    let tile = div()
        .id(SharedString::new_static(caption))
        .debug_selector(move || format!("overview-tile-{caption}"))
        .flex()
        .flex_col()
        .gap(px(4.))
        .min_w(px(132.))
        .px(px(12.))
        .py(px(10.))
        .rounded(px(6.))
        .bg(theme.raised)
        .border_1()
        .border_color(theme.line)
        .child(CAPTION.apply(div()).text_color(theme.muted).child(caption))
        .child(value);
    if unknown {
        tile.tooltip(Tooltip::text(UNKNOWN_TOOLTIP, None))
            .into_any_element()
    } else {
        tile.into_any_element()
    }
}

fn count_tile(theme: &Theme, caption: &'static str, count: Count) -> AnyElement {
    tile(theme, caption, count_text(count), count == Count::Unknown)
}

/// The headline tiles.
pub fn tiles(headline: &Headline, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let size = headline.size_on_disk.map(format_size);
    div()
        .debug_selector(|| "overview-headline".into())
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .child(count_tile(theme, "Nodes", headline.nodes))
        .child(count_tile(theme, "Relationships", headline.relationships))
        .child(count_tile(theme, "Labels", headline.labels))
        .child(count_tile(
            theme,
            "Relationship types",
            headline.relationship_types,
        ))
        .child(count_tile(theme, "Indexes", headline.indexes))
        .child(count_tile(theme, "Constraints", headline.constraints))
        .child(tile(
            theme,
            "Size",
            size.clone().unwrap_or_else(|| "unknown".into()),
            size.is_none(),
        ))
        .child(tile(
            theme,
            "Form and format",
            form_text(headline.form, headline.snapshot_format.as_ref()),
            false,
        ))
        .into_any_element()
}

/// The strip above the tiles: counting with Stop, or why counting did not
/// finish with Reload, or nothing.
pub fn strip(
    id: DatabaseId,
    busy: bool,
    notice: Option<String>,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    if busy {
        let stop = Button::new("overview-stop", "Stop")
            .icon(Icon::Stop)
            .on_click(cx.listener(move |shell, _, _, cx| super::stop(shell, id, cx)));
        return Some(
            div()
                .debug_selector(|| "overview-loading".into())
                .flex()
                .items_center()
                .gap(px(12.))
                .child(InlineProgress::new("overview-progress", COUNTING))
                .child(div().debug_selector(|| "overview-stop".into()).child(stop))
                .into_any_element(),
        );
    }
    let notice = notice?;
    let reload = Button::new("overview-reload-notice", "Reload")
        .on_click(cx.listener(move |shell, _, _, cx| super::reload(shell, id, cx)));
    Some(
        SMALL
            .apply(div())
            .debug_selector(|| "overview-notice".into())
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.raised)
            // A warning carries its icon and its words, not colour alone.
            .child(
                div()
                    .flex_none()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(div().flex_1().min_w_0().child(notice))
            .child(reload)
            .into_any_element(),
    )
}
