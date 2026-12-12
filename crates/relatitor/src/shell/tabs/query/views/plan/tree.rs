//! The operator tree: one row per operator, parent before children, indented
//! by depth with a guide line per level.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};
use relatitor_core::result::{Notification, Plan, PlanRow};
use relatitor_core::shell::DatabaseId;

use super::{PlanView, marks};
use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::{Theme, with_alpha};
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::tooltip::Tooltip;

/// How far each level is indented.
const INDENT: f32 = 16.;

pub fn render(
    id: DatabaseId,
    plan: &Plan,
    notifications: &[Notification],
    view: &PlanView,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let marks = marks(notifications);
    let rows = plan.rows().into_iter().map(|row| {
        let titles: Vec<&str> = marks
            .iter()
            .find(|(op, _)| *op == row.operator_id)
            .map(|(_, notes)| notes.iter().map(|n| n.title.as_str()).collect())
            .unwrap_or_default();
        let highlighted = view.highlighted == Some(row.operator_id);
        operator_row(id, row, &titles, highlighted, theme, cx)
    });
    div()
        .id("plan-tree")
        .debug_selector(|| "plan-tree".into())
        .flex_1()
        .min_w_0()
        .h_full()
        .overflow_y_scroll()
        .track_scroll(&view.tree_scroll)
        .py(px(4.))
        .children(rows)
        .into_any_element()
}

fn operator_row(
    id: DatabaseId,
    row: PlanRow,
    warnings: &[&str],
    highlighted: bool,
    theme: &Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let operator = row.operator_id;
    let guides = (0..row.depth).map(|_| {
        div()
            .flex_none()
            .w(px(INDENT))
            .self_stretch()
            .ml(px(4.))
            .border_l_1()
            .border_color(theme.line_strong)
    });
    let details = SharedString::from(row.details.clone());
    div()
        .id(("plan-operator", operator))
        .debug_selector(move || format!("plan-operator-{operator}"))
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(28.))
        .pl(px(8.))
        .pr(px(12.))
        .border_l_2()
        .map(|this| {
            if highlighted {
                this.bg(theme.select_wash).border_color(theme.accent)
            } else {
                this.border_color(with_alpha(theme.accent, 0.))
                    .hover(|style| style.bg(theme.raised))
            }
        })
        .cursor_pointer()
        .on_click(
            cx.listener(move |shell, _, _, cx| shell.highlight_plan_operator(id, operator, cx)),
        )
        .child(div().flex().flex_none().self_stretch().children(guides))
        .child(
            BODY.apply(div())
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(row.name.clone()),
        )
        .child(
            MONO.apply(div())
                .id(("plan-details", operator))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(theme.muted)
                .child(details.clone())
                .when(!details.is_empty(), |this| {
                    this.tooltip(Tooltip::text(details, None))
                }),
        )
        .when(!warnings.is_empty(), |this| {
            this.child(warning_mark(operator, warnings, theme))
        })
        .when_some(row.estimate_text(), |this, text| {
            this.child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .text_color(theme.muted)
                    .child(text),
            )
        })
        .when_some(row.measured_text(), |this, text| {
            this.child(
                SMALL
                    .apply(div())
                    .debug_selector(move || format!("plan-measured-{operator}"))
                    .flex_none()
                    .text_color(theme.text)
                    .child(text),
            )
        })
        .into_any_element()
}

/// The warning on an operator: the icon, the word and the warning colour,
/// never the colour alone. The titles of the notifications are its tooltip.
fn warning_mark(operator: usize, titles: &[&str], theme: &Theme) -> impl IntoElement {
    SMALL
        .apply(div())
        .id(("plan-warning", operator))
        .debug_selector(move || format!("plan-warning-{operator}"))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .text_color(theme.warn)
        .font_weight(FontWeight::MEDIUM)
        .child(icon(Icon::Warning).size(px(13.)))
        .child("Warning")
        .tooltip(Tooltip::text(titles.join(" · "), None))
}
