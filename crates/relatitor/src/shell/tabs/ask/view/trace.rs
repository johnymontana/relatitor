use super::{Composer, Shell, column, row};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, MONO, SMALL};
use crate::ui::button::Button;
use gpui::{Context, div, prelude::*};
use relatitor_core::ask::{Draft, Trace};
use relatitor_core::shell::DatabaseId;

fn draft_text(draft: &Draft) -> String {
    format!("{}{}", draft.statement, parameter_text(draft))
}

fn parameter_text(draft: &Draft) -> String {
    let mut text = String::new();
    for (name, value) in &draft.params {
        let param = relatitor_core::query::param_row(name, value);
        text.push_str(&format!(
            "\n${name} · {} = {}",
            param.kind.title(),
            param.text
        ));
    }
    text
}

/// The accepted draft already appears beside its actions. Expanding that
/// step only adds the planner's notes to the final query.
pub(in crate::shell::tabs::ask) fn diagnostic(trace: &Trace, index: usize) -> String {
    let attempt = &trace.attempts[index];
    let mut text = match &attempt.draft {
        Ok(_) if index + 1 == trace.attempts.len() && trace.final_draft().is_some() => {
            String::new()
        }
        Ok(draft) => format!("Draft {}\n{}\n", index + 1, draft_text(draft)),
        Err(error) => {
            let mut text = format!("Draft {} skipped. {}", index + 1, error.summary);
            if trace.final_draft().is_some() {
                text.push_str(&format!(
                    " Ask corrected this automatically in Draft {}.",
                    trace.attempts.len()
                ));
            } else if index + 1 < trace.attempts.len() {
                text.push_str(" Ask tried again.");
            }
            if let Some(statement) = &error.statement {
                text.push('\n');
                text.push_str(statement);
            }
            return text;
        }
    };
    match &attempt.explain {
        Some(Ok(plan)) => {
            text.push_str(&format!("EXPLAIN · {:?}", plan.query_kind));
            for note in &plan.notifications {
                text.push_str(&format!("\n{} · {}", note.title, note.description));
                if let Some(remedy) = &note.remedy {
                    text.push_str(&format!("\n{remedy}"));
                }
            }
        }
        Some(Err(error)) => text.push_str(&format!("EXPLAIN · {error}")),
        None => text.push_str("Not planned."),
    }
    text
}

fn step(id: DatabaseId, ix: usize, name: String, cx: &mut Context<Shell>) -> Button {
    Button::new(("ask-step", ix), name).on_click(cx.listener(move |s, _, _, cx| {
        if let Some(thread) = s.ask.composer_mut(id) {
            thread.expanded = (thread.expanded != Some(ix)).then_some(ix);
            thread.show_diagnostics = false;
            cx.notify();
        }
    }))
}

pub(super) fn render(
    composer: Composer<'_>,
    id: DatabaseId,
    trace: &Trace,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let thread = composer.thread();
    let usage = trace.usage();
    let mut steps = row().child(step(
        id,
        0,
        format!("Context · {} ms", trace.context_time.as_millis()),
        cx,
    ));
    let mut detail = None;
    let mut diagnostics = None;
    if thread.expanded == Some(0) {
        detail = Some(trace.context.as_ref().map_or_else(
            || "No context loaded.".into(),
            |c| {
                format!(
                    "{:?} · {} samples · {} rows{}\n{}",
                    c.source(),
                    c.samples(),
                    c.rows(),
                    if c.truncated() { " · truncated" } else { "" },
                    c.as_str()
                )
            },
        ));
    }
    let last = trace.attempts.len();
    let final_draft = trace.final_draft();
    for (i, attempt) in trace.attempts.iter().enumerate() {
        let ix = i + 1;
        let status = match &attempt.explain {
            Some(Ok(plan)) if plan.notifications.iter().any(|n| n.is_warning()) => "Warning",
            Some(Ok(_)) => "Checked",
            Some(Err(_)) => "Error",
            None if attempt.draft.is_err() => "Skipped",
            None => "Unplanned",
        };
        steps = steps.child(step(id, ix, format!("Draft {ix} · {status}"), cx));
        if thread.expanded == Some(ix) && (ix != last || final_draft.is_none()) {
            detail = Some(diagnostic(trace, i));
            if let Err(error) = &attempt.draft {
                diagnostics = Some((&attempt.reply, &error.instruction));
            }
        }
    }
    let mut view = column()
        .child(steps)
        .when_some(detail, |v, d| v.child(MONO.apply(div()).child(d)))
        .when_some(diagnostics, |v, (reply, instruction)| {
            let label = if thread.show_diagnostics {
                "Hide diagnostics"
            } else {
                "Show diagnostics"
            };
            v.child(
                row().child(
                    div()
                        .debug_selector(|| "ask-toggle-diagnostics".into())
                        .child(Button::new("ask-diagnostics", label).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(thread) = s.ask.composer_mut(id) {
                                    thread.show_diagnostics = !thread.show_diagnostics;
                                    cx.notify();
                                }
                            },
                        ))),
                ),
            )
            .when(thread.show_diagnostics, |v| {
                v.child(
                    column()
                        .debug_selector(|| "ask-raw-response".into())
                        .child("Original model response")
                        .child(MONO.apply(div()).child(reply.clone()))
                        .child("Repair instruction for the model")
                        .child(MONO.apply(div()).child(instruction.clone())),
                )
            })
        })
        .child(
            SMALL
                .apply(div())
                .text_color(cx.theme().muted)
                .child(format!(
                    "{} ms · {} input tokens · {} output tokens",
                    trace.total_time.as_millis(),
                    usage.input_tokens,
                    usage.output_tokens
                )),
        );
    if let Some(draft) = final_draft {
        if let Composer::Correction(c) = composer {
            view = checked_correction(view, draft, c.comparison.diff());
            if thread.expanded == Some(last) {
                view = view.child(MONO.apply(div()).child(diagnostic(trace, last - 1)));
            }
            return view;
        }
        view =
            view.child(format!("Final query · Draft {last}"))
                .child(MONO.apply(div()).child(draft_text(draft)))
                .when(thread.expanded == Some(last), |v| {
                    v.child(MONO.apply(div()).child(diagnostic(trace, last - 1)))
                })
                .child(
                    row().child(Button::new("ask-open-query", "Open in Query").on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.open_ask_in_query(id, cx);
                        }),
                    )),
                );
    }
    view
}

fn checked_correction(mut view: gpui::Div, draft: &Draft, diff: Option<&str>) -> gpui::Div {
    view = view.child(HEADING.text("Checked with EXPLAIN · not run"));
    if let Some(diff) = diff {
        view = view.child(
            MONO.apply(div())
                .debug_selector(|| "ask-correction-diff".into())
                .whitespace_normal()
                .child(if diff.is_empty() {
                    "No statement changes.".to_owned()
                } else {
                    diff.to_owned()
                }),
        );
    }
    if !draft.params.is_empty() {
        view = view.child("Checked with these example parameters").child(
            MONO.apply(div())
                .child(parameter_text(draft).trim().to_owned()),
        );
    }
    view
}
