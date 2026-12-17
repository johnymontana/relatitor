//! The Query toolbar: Run (Stop while a statement runs), Explain, Profile and
//! Params, then the guardrail pills, each with a popover to change it in place
//! (ADR-0031, ADR-0048):
//!
//! - **Timeout.** `Timeout 30 s`. Presets and a field; there is no way to turn
//!   it off. A length the core refuses shows why, and the old one stays.
//! - **Safe mode.** `Safe mode on` or `Safe mode off`, with an icon as well as
//!   the word. Changing it opens the store again and refreshes the snapshot,
//!   and is refused while a statement runs.
//! - **Row limit.** `Show first 1,000 rows`, or `Show all rows` after the All
//!   rows choice, with a line saying memory use is then bounded only by the
//!   timeout: a display limit, never called protection.
//! - **Namespace.** `neo4j`, `system` or `system_ontologies`.

use gpui::{Context, IntoElement, div, prelude::*, px};
use relatitor_core::query::{
    ALL_ROWS_NOTE, ROW_LIMIT_PRESETS, RowLimit, RunKind, TIMEOUT_PRESETS, duration_text,
    row_limit_label, timeout_label,
};
use relatitor_core::result::group_thousands;
use relatitor_core::shell::DatabaseId;

use super::state::{QueryTab, ToolbarPopover};
use crate::icons::{Icon, icon};
use crate::query_runner::RunState;
use crate::shell::Shell;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::SMALL;
use crate::ui::button::{Button, ButtonKind};
use crate::ui::list_row::ListRow;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::section_caption::SectionCaption;
use crate::ui::switch::Switch;

/// The safe-mode pill's words, icon and tone: the state is in the word and the
/// icon, not in the colour alone.
pub fn safe_mode_look(on: bool) -> (&'static str, Icon, PillTone) {
    if on {
        ("Safe mode on", Icon::Shield, PillTone::Confirmed)
    } else {
        ("Safe mode off", Icon::Warning, PillTone::Warning)
    }
}

/// `element` with a debug selector, for the tests.
fn tagged(selector: &'static str, element: impl IntoElement) -> gpui::Div {
    div().debug_selector(move || selector.into()).child(element)
}

/// The toolbar of database `id`'s Query tab.
pub fn toolbar(
    shell: &Shell,
    id: DatabaseId,
    tab: &QueryTab,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let theme = cx.theme().clone();
    let state = tab.runner.read(cx).state().clone();
    let reopening = tab.reopen.read(cx).is_busy();
    let busy = state.is_busy() || reopening;
    let safe_mode = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
        .is_none_or(|session| session.safe_mode());

    let run = match state {
        RunState::Running { .. } => tagged(
            "query-stop",
            Button::new("query-stop", "Stop")
                .icon(Icon::Stop)
                .on_click(cx.listener(move |shell, _, _, cx| shell.stop_query(id, cx))),
        ),
        RunState::Stopping { .. } => tagged(
            "query-stopping",
            Button::new("query-stopping", "Stopping…")
                .icon(Icon::Stop)
                .disabled(true),
        ),
        _ => tagged(
            "query-run",
            Button::new("query-run", "Run")
                .kind(ButtonKind::Primary)
                .icon(Icon::Play)
                .disabled(reopening)
                .on_click(
                    cx.listener(move |shell, _, _, cx| shell.run_query(id, RunKind::Run, cx)),
                ),
        ),
    };
    let explain = tagged(
        "query-explain",
        Button::new("query-explain", "Explain")
            .icon(Icon::Plan)
            .disabled(busy)
            .on_click(
                cx.listener(move |shell, _, _, cx| shell.run_query(id, RunKind::Explain, cx)),
            ),
    );
    let profile = tagged(
        "query-profile",
        Button::new("query-profile", "Profile")
            .icon(Icon::Gauge)
            .disabled(busy)
            .on_click(
                cx.listener(move |shell, _, _, cx| shell.run_query(id, RunKind::Profile, cx)),
            ),
    );
    let param_count = tab.params.rows().len();
    let params = tagged(
        "query-params",
        Button::new(
            "query-params",
            if param_count == 0 {
                "Params".to_owned()
            } else {
                format!("Params · {param_count}")
            },
        )
        .icon(Icon::Tag)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_query_params(id, cx))),
    );

    let wrap = tagged(
        "query-wrap",
        Switch::new("query-wrap", tab.editor.read(cx).wraps())
            .label("Wrap")
            .on_change(cx.listener(move |shell, _, _, cx| shell.toggle_query_wrap(id, cx))),
    );
    let expand = tagged(
        "query-expand",
        Button::new(
            "query-expand",
            if tab.editor.read(cx).expanded() {
                "Collapse editor"
            } else {
                "Expand editor"
            },
        )
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_editor_size(id, cx))),
    );
    let g = tab.guardrails;
    let (safe_text, safe_icon, safe_tone) = safe_mode_look(safe_mode);
    let pill = |selector: &'static str,
                which: ToolbarPopover,
                pill: Pill,
                content: gpui::Div,
                cx: &mut Context<Shell>| {
        let shell_entity = cx.entity().downgrade();
        tagged(
            selector,
            Popover::new(selector, tab.popover == Some(which))
                .trigger(pill.on_click(
                    cx.listener(move |shell, _, _, cx| shell.toggle_query_popover(id, which, cx)),
                ))
                .content(content)
                .on_dismiss(move |_, cx| {
                    shell_entity
                        .update(cx, |shell, cx| shell.close_query_popover(id, cx))
                        .ok();
                }),
        )
    };
    let timeout = pill(
        "guardrail-timeout",
        ToolbarPopover::Timeout,
        Pill::new("guardrail-timeout-pill", timeout_label(g.timeout)).icon(Icon::Clock),
        timeout_panel(id, tab, &theme, cx),
        cx,
    );
    let safe = pill(
        "guardrail-safe-mode",
        ToolbarPopover::SafeMode,
        Pill::new("guardrail-safe-mode-pill", safe_text)
            .icon(safe_icon)
            .tone(safe_tone),
        safe_mode_panel(
            id,
            safe_mode,
            busy,
            !shell.route().mode().is_read_only(),
            &theme,
            cx,
        ),
        cx,
    );
    let rows = pill(
        "guardrail-row-limit",
        ToolbarPopover::RowLimit,
        Pill::new("guardrail-row-limit-pill", row_limit_label(g.row_limit)).icon(Icon::Table),
        row_limit_panel(id, tab, &theme, cx),
        cx,
    );
    let namespace = pill(
        "query-namespace",
        ToolbarPopover::Namespace,
        Pill::new("query-namespace-pill", g.namespace.relate_name()).icon(Icon::Database),
        namespace_panel(shell, id, tab, &theme, cx),
        cx,
    );

    div()
        .debug_selector(|| "query-toolbar".into())
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .bg(theme.ground)
        .border_b_1()
        .border_color(theme.line)
        .child(run)
        .child(explain)
        .child(profile)
        .child(params)
        .child(div().w(px(8.)))
        .child(timeout)
        .child(safe)
        .child(rows)
        .child(namespace)
        .child(wrap)
        .child(expand)
}

/// An inline error under a field: a warning icon and the reason.
fn field_error(text: &str, theme: &Theme) -> gpui::Div {
    SMALL
        .apply(div())
        .debug_selector(|| "guardrail-error".into())
        .flex()
        .items_start()
        .gap(px(6.))
        .text_color(theme.warn)
        .child(icon(Icon::Warning).size(px(12.)))
        .child(div().min_w_0().child(text.to_owned()))
}

fn note(text: &'static str, theme: &Theme) -> gpui::Div {
    SMALL.apply(div()).text_color(theme.muted).child(text)
}

fn preset_row(presets: impl Iterator<Item = gpui::AnyElement>) -> gpui::Div {
    div().flex().flex_wrap().gap(px(6.)).children(presets)
}

fn timeout_panel(
    id: DatabaseId,
    tab: &QueryTab,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let current = tab.guardrails.timeout;
    let presets = TIMEOUT_PRESETS.iter().enumerate().map(|(at, d)| {
        let d = *d;
        Button::new(("timeout-preset", at), duration_text(d))
            .kind(if d == current {
                ButtonKind::Primary
            } else {
                ButtonKind::Default
            })
            .on_click(cx.listener(move |shell, _, _, cx| shell.set_query_timeout(id, d, cx)))
            .into_any_element()
    });
    let presets = preset_row(presets);
    let input = tab.timeout_input.clone();
    popover_panel(theme)
        .w(px(280.))
        .gap(px(8.))
        .child(SectionCaption::new("Statement timeout"))
        .child(note(
            "A statement stops after this long. It is always on; its length can change.",
            theme,
        ))
        .child(presets)
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(div().flex_1().child(input.clone()))
                .child(Button::new("timeout-apply", "Set").on_click(cx.listener(
                    move |shell, _, _, cx| {
                        let text = input.read(cx).text().to_owned();
                        shell.apply_query_timeout_text(id, &text, cx);
                    },
                ))),
        )
        .when_some(
            tab.guardrail_error
                .as_deref()
                .filter(|_| tab.popover == Some(ToolbarPopover::Timeout)),
            |this, error| this.child(field_error(error, theme)),
        )
}

fn row_limit_panel(
    id: DatabaseId,
    tab: &QueryTab,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let current = tab.guardrails.row_limit;
    let presets = ROW_LIMIT_PRESETS.iter().enumerate().map(|(at, n)| {
        let limit = RowLimit::First(*n);
        Button::new(("row-limit-preset", at), group_thousands(*n))
            .kind(if limit == current {
                ButtonKind::Primary
            } else {
                ButtonKind::Default
            })
            .on_click(cx.listener(move |shell, _, _, cx| shell.set_query_row_limit(id, limit, cx)))
            .into_any_element()
    });
    let presets = preset_row(presets);
    let all =
        tagged(
            "row-limit-all",
            Button::new("row-limit-all", "All rows")
                .kind(if current == RowLimit::All {
                    ButtonKind::Primary
                } else {
                    ButtonKind::Default
                })
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.set_query_row_limit(id, RowLimit::All, cx)
                })),
        );
    let all_note = note(ALL_ROWS_NOTE, theme).debug_selector(|| "row-limit-all-note".into());
    let input = tab.row_limit_input.clone();
    popover_panel(theme)
        .w(px(280.))
        .gap(px(8.))
        .child(SectionCaption::new("Show first N rows"))
        .child(note(
            "The engine still produces every row; only the first ones are kept and shown.",
            theme,
        ))
        .child(presets)
        .child(div().flex().child(all))
        .child(all_note)
        .child(
            div()
                .flex()
                .gap(px(6.))
                .child(div().flex_1().child(input.clone()))
                .child(Button::new("row-limit-apply", "Set").on_click(cx.listener(
                    move |shell, _, _, cx| {
                        let text = input.read(cx).text().to_owned();
                        shell.apply_query_row_limit_text(id, &text, cx);
                    },
                ))),
        )
        .when_some(
            tab.guardrail_error
                .as_deref()
                .filter(|_| tab.popover == Some(ToolbarPopover::RowLimit)),
            |this, error| this.child(field_error(error, theme)),
        )
}

fn safe_mode_panel(
    id: DatabaseId,
    on: bool,
    busy: bool,
    editing: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    popover_panel(theme)
        .w(px(280.))
        .gap(px(8.))
        .child(SectionCaption::new("Safe mode"))
        .child(tagged(
            "safe-mode-switch",
            Switch::new("safe-mode-switch", on)
                .disabled(editing)
                .label(if on { "On" } else { "Off" })
                .on_change(cx.listener(move |shell, on: &bool, _, cx| {
                    shell.set_query_safe_mode(id, *on, cx)
                })),
        ))
        .child(note(
            "Refuses statements that are easy to get wrong, such as a MATCH with no LIMIT.",
            theme,
        ))
        .child(note(
            if editing {
                "Leave edit mode to change safe mode."
            } else {
                "Changing it opens the store again and refreshes the snapshot."
            },
            theme,
        ))
        .when(busy, |this| {
            this.child(note("It cannot change while a statement runs.", theme))
        })
}

/// The namespace popover: the namespaces the store reports, then the engine
/// settings viewer (issue #35).
fn namespace_panel(
    _shell: &Shell,
    id: DatabaseId,
    tab: &QueryTab,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let choices = super::namespace::choices(&tab.namespaces);
    let current = tab.guardrails.namespace;
    let rows = choices.into_iter().enumerate().map(|(at, choice)| {
        let namespace = choice.namespace;
        div()
            .debug_selector(move || format!("namespace-{}", namespace.relate_name()))
            .flex()
            .flex_col()
            .child(
                ListRow::new(("namespace", at), namespace.relate_name())
                    .icon(Icon::Database)
                    .selected(namespace == current)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.set_query_namespace(id, namespace, cx)
                    })),
            )
            .when_some(choice.note, |this, words| {
                this.child(
                    SMALL
                        .apply(div())
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .pl(px(34.))
                        .text_color(theme.note)
                        .child(icon(Icon::Sparkle).size(px(12.)))
                        .child(words),
                )
            })
    });
    popover_panel(theme)
        .w(px(360.))
        .gap(px(4.))
        .child(SectionCaption::new("Namespace"))
        .children(rows)
        .child(note(
            "The graph a statement runs in when it has no USE clause.",
            theme,
        ))
        .child(div().h(px(6.)))
        .child(super::namespace::settings_section(
            tab.namespaces.viewer(cx),
            theme,
        ))
}
