//! The Schema tab's table: one row per property, on the shared virtualized
//! table, so only the rows in view are built.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::{AnyElement, App, Context, Focusable, SharedString, WeakEntity, div, prelude::*, px};
use relatitor_core::catalog::{
    Count, Mark, Owner, Profile, marks_with, profile_details, share_text,
};
use relatitor_core::result::Tz;
use relatitor_core::session::SessionError;
use relatitor_core::shell::{DatabaseId, schema_widths};

use super::state::{self, SchemaTab};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::progress::InlineProgress;
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_table::{Column, VirtualTable};

/// In the order of [`schema_widths`].
pub const COLUMNS: [&str; 6] = [
    "Label or type",
    "Property",
    "Types",
    "Mandatory",
    "Marks",
    "Profile",
];

/// A two-line preview fits beside the row's actions from this width.
const PROFILE_PREVIEW_WIDTH: f32 = 300.;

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

fn wrapped(content: impl Into<SharedString>) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .py(px(2.))
        .whitespace_normal()
        .child(content.into())
}

fn marks_cell(at: usize, marks: &[Mark], theme: &Theme) -> AnyElement {
    // A row holds two lines. For a rare third or fourth mark, keep
    // every icon visible with a tooltip and an accessible name (#548).
    let stacked = marks.len() <= 2;
    SMALL
        .apply(div())
        .flex()
        .map(|marks| {
            if stacked {
                marks.flex_col().items_start()
            } else {
                marks.items_center().gap(px(10.))
            }
        })
        .children(marks.iter().enumerate().map(|(index, &mark)| {
            let colour = if mark_is_warning(mark) {
                theme.warn
            } else {
                theme.muted
            };
            div()
                .id((mark.words(), at))
                .debug_selector(move || format!("schema-mark-{at}-{index}"))
                .role(gpui::Role::Image)
                .aria_label(mark.words())
                .tooltip(Tooltip::text(mark.words(), None))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .whitespace_nowrap()
                .child(
                    div()
                        .text_color(colour)
                        .child(icon(mark_icon(mark)).size(px(14.))),
                )
                .when(stacked, |this| this.child(mark.words()))
        }))
        .into_any_element()
}

/// Open in Query for row `at` of `id`, once its profile has ended: loads the
/// profile's first statement and its parameters into the Query tab, running
/// nothing (issue #231).
fn open_in_query_button(id: DatabaseId, at: usize, shell: WeakEntity<Shell>) -> gpui::Div {
    div()
        .flex_none()
        .debug_selector(move || format!("schema-open-query-{at}"))
        .child(
            Button::icon_only(
                ("schema-open-query", at),
                Icon::Code,
                "Open the profile's first statement in Query",
            )
            .on_click(move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        state::open_profile_in_query(shell, id, at, cx);
                        if let Some(tab) = shell.query.get(id) {
                            window.focus(&tab.editor.focus_handle(cx), cx);
                        }
                    })
                    .ok();
            }),
        )
}

/// What the table needs of the tab, copied once per frame.
struct Snapshot {
    rows: Rc<state::Rows>,
    visible: Rc<Vec<usize>>,
    profiles: HashMap<usize, Result<Profile, SessionError>>,
    profiling: Option<usize>,
    stopping: bool,
}

/// The Schema table, laid out between the rail and the inspector.
pub fn table(
    id: DatabaseId,
    tab: &SchemaTab,
    available: f32,
    cx: &mut Context<Shell>,
) -> AnyElement {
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
    let details = tab.details;
    let widths = schema_widths(available);
    let preview = widths[5] >= PROFILE_PREVIEW_WIDTH;
    let columns: Vec<Column> = COLUMNS
        .into_iter()
        .zip(widths)
        .map(|(title, width)| Column::new(title, px(width)))
        .collect();
    let table = {
        let entity = cx.entity().downgrade();
        let snapshot = snapshot.clone();
        VirtualTable::new(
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
                    0 => wrapped(row.owner.display())
                        .debug_selector(move || format!("schema-row-{at}"))
                        .into_any_element(),
                    1 => MONO
                        .apply(wrapped(row.property.clone()))
                        .debug_selector(move || format!("schema-property-{at}"))
                        .into_any_element(),
                    2 => SMALL
                        .apply(wrapped(row.types.join(", ")))
                        .debug_selector(move || format!("schema-types-{at}"))
                        .text_color(theme.muted)
                        .into_any_element(),
                    3 => SMALL
                        .apply(wrapped(mandatory_text(row.mandatory)))
                        .into_any_element(),
                    4 => {
                        let profile = s.profiles.get(&at).and_then(|p| p.as_ref().ok());
                        marks_cell(at, &marks_with(row, profile), &theme)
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
                                .child(if preview {
                                    InlineProgress::new(("schema-progress", at), label)
                                        .into_any_element()
                                } else {
                                    SMALL
                                        .apply(div())
                                        .text_color(theme.muted)
                                        .child(label)
                                        .into_any_element()
                                })
                                .child(
                                    div()
                                        .debug_selector(move || format!("schema-stop-{at}"))
                                        .child(stop),
                                )
                                .into_any_element();
                        }
                        // Once a profile has ended the button gives its room
                        // to the result: its icon only, its words a tooltip
                        // (issue #311).
                        let ended = s.profiles.contains_key(&at);
                        let profile_entity = entity.clone();
                        let button = if ended {
                            Button::icon_only(("schema-profile", at), Icon::Gauge, "Profile again")
                        } else {
                            Button::new(("schema-profile", at), "Profile").icon(Icon::Gauge)
                        }
                        .on_click(move |_, _, cx| {
                            profile_entity
                                .update(cx, |shell, cx| state::start_profile(shell, id, at, cx))
                                .ok();
                        });
                        // An ended profile's first statement opens in Query,
                        // with its parameters, running nothing (issue #231).
                        let convert = s
                            .profiles
                            .get(&at)
                            .and_then(|result| result.as_ref().ok())
                            .and_then(|profile| {
                                relatitor_core::edit::convert::Source::schema(row, profile)
                            })
                            .map(|source| {
                                let shell = entity.clone();
                                div()
                                    .flex_none()
                                    .debug_selector(move || format!("schema-convert-{at}"))
                                    .child(
                                        Button::icon_only(
                                            ("schema-convert", at),
                                            Icon::Calendar,
                                            "Convert to dates…",
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                shell
                                                    .update(cx, |s, cx| {
                                                        s.preview_dates(id, source.clone(), cx)
                                                    })
                                                    .ok();
                                            },
                                        ),
                                    )
                            });
                        let open = ended.then(|| open_in_query_button(id, at, entity.clone()));
                        let found = match s.profiles.get(&at) {
                            Some(Ok(p)) => {
                                let count =
                                    s.rows.counts.get(at).copied().unwrap_or(Count::Unknown);
                                let words = found_words(p, &row.owner, count, zone);
                                let showing = details == Some(at);
                                let (glyph, title) = if showing {
                                    (Icon::ChevronDown, "Hide profile details")
                                } else {
                                    (Icon::ChevronRight, "Show profile details")
                                };
                                Some(
                                    div()
                                        .id(("schema-found", at))
                                        .debug_selector(move || format!("schema-found-{at}"))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .flex_1()
                                        .min_w_0()
                                        .tooltip(Tooltip::text(words.clone(), None))
                                        .child(
                                            div()
                                                .flex_none()
                                                .debug_selector(move || {
                                                    format!("schema-disclosure-{at}")
                                                })
                                                .child(
                                                    Button::icon_only(
                                                        ("schema-disclosure", at),
                                                        glyph,
                                                        title,
                                                    )
                                                    .on_click(move |_, _, cx| {
                                                        entity
                                                            .update(cx, |shell, cx| {
                                                                if let Some(tab) =
                                                                    shell.schema.get_mut(id)
                                                                {
                                                                    tab.details =
                                                                        (!showing).then_some(at);
                                                                    cx.notify();
                                                                }
                                                            })
                                                            .ok();
                                                    }),
                                                ),
                                        )
                                        .when(preview, |this| {
                                            this.child(
                                                SMALL
                                                    .apply(div())
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .line_clamp(2)
                                                    .text_ellipsis()
                                                    .child(words),
                                            )
                                        })
                                        .into_any_element(),
                                )
                            }
                            Some(Err(err)) => Some(
                                SMALL
                                    .apply(div().min_w_0().truncate().child(profile_failure(err)))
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
                            .flex_1()
                            .items_center()
                            .gap(px(10.))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .debug_selector(move || format!("schema-profile-{at}"))
                                    .child(button),
                            )
                            .children(open)
                            .children(convert)
                            .children(found)
                            .into_any_element()
                    }
                }
            },
        )
    };
    let table = table.accessible_rows("Schema properties", move |ix, body, _, _| {
        let at = snapshot.visible[ix];
        let row = &snapshot.rows.rows[at];
        body.id(("schema-property-row", at))
            .role(gpui::Role::Row)
            .aria_row_index(ix)
            .aria_label(format!(
                "{}.{}, {}, mandatory {}",
                row.owner.display(),
                row.property,
                row.types.join(", "),
                mandatory_text(row.mandatory)
            ))
            .min_h(px(state::ROW_HEIGHT))
            .into_any_element()
    });
    div()
        .debug_selector(|| "schema-table".into())
        .size_full()
        .child(table)
        .into_any_element()
}
