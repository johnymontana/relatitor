//! The findings panel: each catalog-level finding in words, with how many and
//! a button that opens its evidence statement in Query (ADR-0041).

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::catalog::{EntityKind, Finding, FindingKind};
use relatitor_core::shell::{DatabaseId, DatabaseTab};

use crate::icons::{Icon, icon};
use crate::shell::{Shell, StatusMessage};
use crate::theme::ActiveTheme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::list_row::format_count;
use crate::ui::pill::PillTone;
use crate::ui::section_caption::SectionCaption;

/// `:Label` for a node label, `[:TYPE]` for a relationship type.
fn owner(entity: EntityKind, label: &str) -> String {
    match entity {
        EntityKind::Node => format!(":{label}"),
        EntityKind::Relationship => format!("[:{label}]"),
    }
}

/// What has no data: nodes or relationships.
fn data(entity: EntityKind) -> &'static str {
    match entity {
        EntityKind::Node => "nodes",
        EntityKind::Relationship => "relationships",
    }
}

/// A finding in words.
pub fn describe(finding: &Finding) -> String {
    let on = owner(finding.entity, &finding.label);
    match finding.kind {
        FindingKind::IndexOnEmptyLabel => format!(
            "Index {} is on {on}, which has no {}",
            finding.subject,
            data(finding.entity)
        ),
        FindingKind::ConstraintOnEmptyLabel => format!(
            "Constraint {} is on {on}, which has no {}",
            finding.subject,
            data(finding.entity)
        ),
        FindingKind::VectorDimensionMismatch => format!(
            "Vector index {} on {on} holds vectors of another dimension than it declares",
            finding.subject
        ),
        FindingKind::UnindexedLargeLabel => format!("{on} has no index at all"),
    }
}

/// How many, in words: `0 nodes`, `2 vectors in the sample`, `30,000 nodes`.
pub fn how_many(finding: &Finding) -> Option<String> {
    let n = finding.count?;
    let what = match finding.kind {
        FindingKind::VectorDimensionMismatch => "in the sample",
        _ => data(finding.entity),
    };
    Some(format!("{} {what}", format_count(n)))
}

/// Shows a finding's evidence. Until the Query tab can take a statement
/// (issue #23), this shows the Query tab and puts the statement on the status
/// bar.
pub fn open_evidence(
    shell: &mut Shell,
    id: DatabaseId,
    finding: &Finding,
    cx: &mut Context<Shell>,
) {
    if shell.route().workspace().active_id() != Some(id) {
        return;
    }
    shell.select_tab(DatabaseTab::Query, cx);
    let message = StatusMessage {
        text: format!("Evidence: {}", finding.evidence.statement).into(),
        icon: Icon::Code,
        tone: PillTone::Neutral,
    };
    shell.update_status_bar(cx, |bar| bar.set_message(Some(message)));
}

/// The findings panel.
pub fn panel(
    id: DatabaseId,
    findings: &[Finding],
    loaded: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let mut panel = div()
        .debug_selector(|| "overview-findings".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(SectionCaption::new("Findings").count(findings.len() as u64));
    if !loaded {
        return panel
            .child(
                SMALL
                    .apply(div())
                    .px(px(12.))
                    .text_color(theme.muted)
                    .child("Findings show once the store is counted."),
            )
            .into_any_element();
    }
    if findings.is_empty() {
        return panel
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "overview-no-findings".into())
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(12.))
                    .text_color(theme.muted)
                    .child(icon(Icon::Check).size(px(14.)))
                    .child("No catalog-level findings."),
            )
            .into_any_element();
    }
    for (ix, finding) in findings.iter().enumerate() {
        let shown = finding.clone();
        let open = Button::new(("overview-open-evidence", ix), "Open in Query")
            .icon(Icon::Code)
            .on_click(cx.listener(move |shell, _, _, cx| open_evidence(shell, id, &shown, cx)));
        let row = div()
            .debug_selector(move || format!("overview-finding-{ix}"))
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.line)
            // A warning: its icon and its words, not colour alone.
            .child(
                div()
                    .flex_none()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(
                BODY.apply(div())
                    .flex_1()
                    .min_w_0()
                    .child(describe(finding)),
            )
            .when_some(how_many(finding), |this, n| {
                this.child(
                    MONO.apply(div())
                        .flex_none()
                        .text_color(theme.muted)
                        .child(n),
                )
            })
            .child(
                div()
                    .flex_none()
                    .debug_selector(move || format!("overview-open-evidence-{ix}"))
                    .child(open),
            );
        panel = panel.child(row);
    }
    panel.into_any_element()
}
