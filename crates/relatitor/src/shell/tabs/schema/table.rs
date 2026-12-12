//! The Schema tab's table: one row per property, on the shared virtualized
//! table, so only the rows in view are built.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, App, Context, SharedString, div, prelude::*, px};
use relatitor_core::catalog::{
    Count, Mark, Owner, Profile, marks_with, profile_details, share_text,
};
use relatitor_core::result::Tz;
use relatitor_core::session::SessionError;
use relatitor_core::shell::DatabaseId;

use super::state::{self, SchemaTab};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::progress::InlineProgress;
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_table::{Column, VirtualTable};

/// The columns, in order.
pub const COLUMNS: [(&str, f32); 6] = [
    ("Label or type", 140.),
    ("Property", 150.),
    ("Types", 190.),
    ("Mandatory", 100.),
    ("Marks", 200.),
    ("Profile", 460.),
];

/// The icon of a mark. Every mark is drawn with its words too.
pub fn mark_icon(mark: Mark) -> Icon {
    match mark {
        Mark::Indexed => Icon::Search,
        Mark::Constrained => Icon::Check,
        Mark::MixedTypes => Icon::Warning,
        Mark::DateAsText => Icon::Calendar,
    }
}

/// Whether a mark is a warning, drawn in the warning colour (with its icon
/// and words, never by colour alone).
pub fn mark_is_warning(mark: Mark) -> bool {
    matches!(mark, Mark::MixedTypes | Mark::DateAsText)
}

/// Why a profile did not finish, from the typed error, never its text.
pub fn profile_failure(err: &SessionError) -> String {
    match err {
        SessionError::Cancelled => "Stopped.".to_owned(),
        SessionError::TimedOut { limit } => format!(
            "Stopped after {} s, the statement timeout.",
            limit.as_secs().max(1)
        ),
        SessionError::Closed => "The database closed before the profile ran.".to_owned(),
        other => format!("The profile failed: {other}"),
    }
}

/// What a finished profile shows in its row: the share, then the details,
/// with zoned date-times on `zone`'s clock (issue #294).
pub fn found_words(profile: &Profile, owner: &Owner, count: Count, zone: Option<Tz>) -> String {
    let share = share_text(profile, owner, count);
    let details = profile_details(profile, zone);
    if details.is_empty() {
        share
    } else {
        format!("{share} · {details}")
    }
}

/// Mandatory as the table says it.
pub fn mandatory_text(mandatory: Option<bool>) -> &'static str {
    match mandatory {
        Some(true) => "yes",
        Some(false) => "no",
        None => "not known",
    }
}

fn text(content: impl Into<SharedString>) -> gpui::Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .child(content.into())
}

fn marks_cell(marks: &[Mark], theme: &Theme) -> AnyElement {
    SMALL
        .apply(div())
        .flex()
        .items_center()
        .gap(px(10.))
        .overflow_hidden()
        .children(marks.iter().map(|&mark| {
            let colour = if mark_is_warning(mark) {
                theme.warn
            } else {
                theme.muted
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .text_color(colour)
                        .child(icon(mark_icon(mark)).size(px(14.))),
                )
                .child(mark.words())
        }))
        .into_any_element()
}

/// What the table needs of the tab, copied once per frame.
struct Snapshot {
    rows: Rc<state::Rows>,
    visible: Rc<Vec<usize>>,
    profiles: HashMap<usize, Result<Profile, SessionError>>,
    profiling: Option<usize>,
    stopping: bool,
}

pub fn table(id: DatabaseId, tab: &SchemaTab, cx: &mut Context<Shell>) -> AnyElement {
    let runner = tab.runner.read(cx);
    let snapshot = Rc::new(Snapshot {
        rows: tab.rows.clone(),
        visible: tab.visible.clone(),
        profiles: tab.profiles.clone(),
        profiling: tab.profiling,
        stopping: matches!(
            runner.state(),
            crate::query_runner::RunState::Stopping { .. }
        ),
    });
    // Zoned date-times in a profile read on the device's clock (issue #294).
    let zone = crate::device_zone::zone(cx);
    let columns: Vec<Column> = COLUMNS
        .iter()
        .map(|(title, width)| Column::new(*title, px(*width)))
        .collect();
    let entity = cx.entity().downgrade();
    div()
        .debug_selector(|| "schema-table".into())
        .size_full()
        .child(VirtualTable::new(
            "schema-table",
            &tab.list,
            columns,
            move |ix, col, _window, cx: &mut App| {
                let s = &snapshot;
                let Some(&at) = s.visible.get(ix) else {
                    return div().into_any_element();
                };
                let Some(row) = s.rows.rows.get(at) else {
                    return div().into_any_element();
                };
                let theme = cx.theme().clone();
                match col {
                    0 => text(row.owner.display())
                        .debug_selector(move || format!("schema-row-{at}"))
                        .into_any_element(),
                    1 => MONO.apply(text(row.property.clone())).into_any_element(),
                    2 => SMALL
                        .apply(text(row.types.join(", ")))
                        .text_color(theme.muted)
                        .into_any_element(),
                    3 => SMALL
                        .apply(text(mandatory_text(row.mandatory)))
                        .into_any_element(),
                    4 => {
                        let profile = s.profiles.get(&at).and_then(|p| p.as_ref().ok());
                        marks_cell(&marks_with(row, profile), &theme)
                    }
                    _ => {
                        let entity = entity.clone();
                        if s.profiling == Some(at) {
                            let label = if s.stopping {
                                "Stopping…"
                            } else {
                                "Profiling…"
                            };
                            let stop = Button::new(("schema-stop", at), "Stop")
                                .icon(Icon::Stop)
                                .disabled(s.stopping)
                                .on_click(move |_, _, cx| {
                                    entity
                                        .update(cx, |shell, cx| state::stop_profile(shell, id, cx))
                                        .ok();
                                });
                            return div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(InlineProgress::new(("schema-progress", at), label))
                                .child(
                                    div()
                                        .debug_selector(move || format!("schema-stop-{at}"))
                                        .child(stop),
                                )
                                .into_any_element();
                        }
                        let button = Button::new(("schema-profile", at), "Profile")
                            .icon(Icon::Gauge)
                            .on_click(move |_, _, cx| {
                                entity
                                    .update(cx, |shell, cx| state::start_profile(shell, id, at, cx))
                                    .ok();
                            });
                        let found = match s.profiles.get(&at) {
                            Some(Ok(p)) => {
                                let count =
                                    s.rows.counts.get(at).copied().unwrap_or(Count::Unknown);
                                let words = found_words(p, &row.owner, count, zone);
                                Some(
                                    div()
                                        .id(("schema-found", at))
                                        .flex_1()
                                        .min_w_0()
                                        .tooltip(Tooltip::text(words.clone(), None))
                                        .child(SMALL.apply(text(words)))
                                        .into_any_element(),
                                )
                            }
                            Some(Err(err)) => Some(
                                SMALL
                                    .apply(text(profile_failure(err)))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_color(theme.muted)
                                    .into_any_element(),
                            ),
                            None => None,
                        };
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .debug_selector(move || format!("schema-profile-{at}"))
                                    .child(button),
                            )
                            .children(found)
                            .into_any_element()
                    }
                }
            },
        ))
        .into_any_element()
}
