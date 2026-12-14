//! The findings panel: each finding in words, with how many and
//! a button that opens its evidence statement in Query (ADR-0041).

use super::state::OverviewTab;
use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::catalog::{EntityKind, FINDINGS_SAMPLE, Finding, FindingGroup, FindingKind};
use relatitor_core::shell::{DatabaseId, OpenDatabase, PreferencesState};

use crate::icons::{Icon, icon};
use crate::shell::Shell;
use crate::theme::ActiveTheme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::list_row::format_count;
use crate::ui::section_caption::SectionCaption;

const PAGE_SIZE: usize = 4;
const GROUPS: [FindingGroup; 4] = [
    FindingGroup::Duplicates,
    FindingGroup::Data,
    FindingGroup::Health,
    FindingGroup::Structure,
];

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
    let p = &finding.subject;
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
        FindingKind::IndexWithoutValues => format!("Index {p} has no matching values on {on}"),
        FindingKind::DuplicateName => format!("{on}.{p} has duplicate names"),
        FindingKind::NameVariant => format!("{on}.{p} has names differing only in case or spacing"),
        FindingKind::OriginPoint => format!("{on}.{p} is at latitude 0, longitude 0"),
        FindingKind::DistantPoint => {
            format!("{on}.{p} is far from places sharing a name stem or parent")
        }
        FindingKind::OutlyingDate => format!("{on}.{p} is far outside the usual date range"),
        FindingKind::TextDate => format!("{on}.{p} stores dates as text"),
        FindingKind::MissingProperty => format!("{on}.{p} is missing on most sampled nodes"),
        FindingKind::SingletonLabel => format!("{on} labels a single node"),
        FindingKind::SingletonType => format!("{on} occurs once"),
        FindingKind::Isolated => format!("{on} has nodes without relationships"),
        FindingKind::ZeroVector => format!("{on}.{p} contains all-zero vectors"),
        FindingKind::SparseVector => format!("{on}.{p} contains sparse vectors"),
        FindingKind::IdenticalVectors => format!("{on} has identical vectors in {p}"),
    }
}

/// How many, in words: `0 nodes`, `2 vectors in the sample`, `30,000 nodes`.
pub fn how_many(finding: &Finding) -> Option<String> {
    let n = finding.count?;
    let what = match finding.kind {
        FindingKind::VectorDimensionMismatch => "in the sample",
        _ if finding.examples().next().is_some() => "in the sample",
        _ if n == 1 && finding.entity == EntityKind::Node => "node",
        _ if n == 1 => "relationship",
        _ => data(finding.entity),
    };
    Some(format!("{} {what}", format_count(n)))
}

/// Loads a finding's evidence statement and its parameters (such as
/// `$dimensions`) into the Query tab and shows it, without running it. Only
/// for the database showing.
pub fn open_evidence(
    shell: &mut Shell,
    id: DatabaseId,
    finding: &Finding,
    cx: &mut Context<Shell>,
) {
    if shell.route().workspace().active_id() != Some(id) {
        return;
    }
    shell.open_in_query(
        id,
        finding.evidence.statement.clone(),
        finding.evidence.params.clone(),
        cx,
    );
}

fn caption(group: FindingGroup) -> &'static str {
    match group {
        FindingGroup::Duplicates => "Duplicates and near-duplicates",
        FindingGroup::Data => "Misplaced or missing data",
        FindingGroup::Health => "Query and index health",
        FindingGroup::Structure => "Structure oddities",
    }
}

/// Group the scan's reason suffixes without including potentially very
/// long index or label names. The disclosure keeps each original message.
pub(super) fn skipped_summary(skipped: &[String]) -> String {
    let mut reasons = std::collections::BTreeMap::new();
    for item in skipped {
        let reason = if item.ends_with(" (time limit)") {
            "time limit"
        } else if item.ends_with(" (read failed)") {
            "read failed"
        } else if item.ends_with(" (dimension unavailable)") {
            "dimension unavailable"
        } else {
            "other"
        };
        *reasons.entry(reason).or_insert(0_usize) += 1;
    }
    let mut summary = format!("{} checks skipped", skipped.len());
    for (reason, count) in reasons {
        summary.push_str(" · ");
        summary.push_str(reason);
        if count != skipped.len() {
            summary.push_str(&format!(" ({count})"));
        }
    }
    summary
}

/// The four groups keep a fixed order. The original index remains part
/// of the button id when another finding is hidden.
pub(super) fn panel(
    db: &OpenDatabase,
    tab: &OverviewTab,
    loaded: bool,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let id = db.id();
    let theme = cx.theme().clone();
    let dismissed = match db.preferences() {
        PreferencesState::Loaded(p) => Some(&p.dismissed_findings),
        _ => None,
    };
    // Group before paging so changing pages never repeats or skips a
    // finding. Keep the original indexes for the evidence actions.
    let findings: Vec<_> = GROUPS
        .into_iter()
        .flat_map(|group| {
            tab.findings().iter().enumerate().filter(move |(_, f)| {
                f.kind.rule().1 == group
                    && !dismissed.is_some_and(|hidden| hidden.contains(&f.dismissal_id()))
            })
        })
        .collect();
    let mut header = div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .child(SectionCaption::new("Findings").count(findings.len() as u64));
    if let Some(hidden) = dismissed
        && !hidden.is_empty()
    {
        header = header.child(
            div().debug_selector(|| "overview-restore".into()).child(
                Button::new(
                    "overview-restore",
                    format!("Restore dismissed ({})", hidden.len()),
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    if let Some(tab) = shell.overview.get_mut(id) {
                        tab.findings_page = 0;
                    }
                    shell.change_preferences(id, |prefs| prefs.dismissed_findings.clear(), cx);
                })),
            ),
        );
    }
    let mut panel = div()
        .debug_selector(|| "overview-findings".into())
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(header);
    let note = || SMALL.apply(div()).px(px(12.)).text_color(theme.muted);
    if !loaded || !tab.checked {
        return panel
            .child(note().child(if loaded {
                "Checking the data…"
            } else {
                "Findings show once the store is counted."
            }))
            .into_any_element();
    }
    if let [item] = tab.skipped.as_slice() {
        panel = panel.child(
            note()
                .text_color(theme.warn)
                .debug_selector(|| "overview-skipped".into())
                .child(format!("Skipped · {item}")),
        );
    } else if !tab.skipped.is_empty() {
        let (label, icon) = if tab.show_skipped {
            ("Hide skipped", Icon::ChevronDown)
        } else {
            ("Show skipped", Icon::ChevronRight)
        };
        let toggle = Button::new("overview-skipped-toggle", label)
            .icon(icon)
            .on_click(cx.listener(move |shell, _, _, cx| {
                if let Some(tab) = shell.overview.get_mut(id) {
                    tab.show_skipped = !tab.show_skipped;
                    cx.notify();
                }
            }));
        panel = panel.child(
            div()
                .debug_selector(|| "overview-skipped".into())
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .child(
                    SMALL
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .text_color(theme.warn)
                        .child(skipped_summary(&tab.skipped)),
                )
                .child(
                    div()
                        .debug_selector(|| "overview-skipped-toggle".into())
                        .flex_none()
                        .child(toggle),
                ),
        );
        if tab.show_skipped {
            panel = panel.child(
                note()
                    .debug_selector(|| "overview-skipped-list".into())
                    .id("overview-skipped-list")
                    .max_h(px(144.))
                    .overflow_y_scroll()
                    .child(tab.skipped.join("\n")),
            );
        }
    }
    if findings.is_empty() {
        let words = if !tab.skipped.is_empty() {
            "No findings in the completed checks."
        } else if tab.findings().is_empty() {
            "No findings in the checked data."
        } else {
            "All findings dismissed."
        };
        return panel
            .child(
                note()
                    .debug_selector(|| "overview-no-findings".into())
                    .child(words),
            )
            .into_any_element();
    }
    panel = panel.child(note().child(format!(
        "Value checks sample up to {FINDINGS_SAMPLE} nodes per label."
    )));
    let total = findings.len();
    let last = (total - 1) / PAGE_SIZE;
    let page = tab.findings_page.min(last);
    let start = page * PAGE_SIZE;
    let end = (start + PAGE_SIZE).min(total);
    if last > 0 {
        let button = |name: &'static str, icon, title: &'static str, to: usize| {
            div().debug_selector(move || name.into()).child(
                Button::icon_only(name, icon, title)
                    .disabled(to == page)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(tab) = shell.overview.get_mut(id) {
                            tab.findings_page = to;
                            cx.notify();
                        }
                    })),
            )
        };
        panel = panel.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .child(
                    SMALL
                        .apply(div())
                        .flex_1()
                        .child(format!("{}–{end} of {total} findings", start + 1)),
                )
                .child(button(
                    "overview-findings-previous",
                    Icon::ChevronLeft,
                    "Previous findings",
                    page.saturating_sub(1),
                ))
                .child(button(
                    "overview-findings-next",
                    Icon::ChevronRight,
                    "Next findings",
                    (page + 1).min(last),
                )),
        );
    }
    let mut previous_group = None;
    for &(ix, finding) in &findings[start..end] {
        let group = finding.kind.rule().1;
        if previous_group != Some(group) {
            panel = panel.child(SectionCaption::new(caption(group)));
            previous_group = Some(group);
        }
        let shown = finding.clone();
        let open = Button::new(("overview-open-evidence", ix), "Open in Query")
            .icon(Icon::Code)
            .on_click(cx.listener(move |shell, _, _, cx| open_evidence(shell, id, &shown, cx)));
        let key = finding.dismissal_id();
        let dismiss = Button::new(("overview-dismiss", ix), "Dismiss")
            .disabled(dismissed.is_none())
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.change_preferences(
                    id,
                    |prefs| {
                        prefs.dismissed_findings.insert(key.clone());
                    },
                    cx,
                );
            }));
        let examples = finding
            .examples()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>();
        let mut details = how_many(finding).unwrap_or_default();
        if !examples.is_empty() {
            details.push_str(&format!(" · e.g. {}", examples.join(", ")));
        }
        let row = div()
            .debug_selector(move || format!("overview-finding-{ix}"))
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(theme.raised)
            .border_1()
            .border_color(theme.line)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_none()
                            .text_color(theme.warn)
                            .child(icon(Icon::Warning).size(px(14.))),
                    )
                    .child(
                        BODY.apply(div())
                            .min_w_0()
                            .flex_1()
                            .child(describe(finding)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(MONO.apply(div()).text_color(theme.muted).child(details))
                    .child(
                        div()
                            .debug_selector(move || format!("overview-open-evidence-{ix}"))
                            .child(open),
                    )
                    .child(
                        div()
                            .debug_selector(move || format!("overview-dismiss-{ix}"))
                            .child(dismiss),
                    ),
            );
        panel = panel.child(row);
    }
    panel.into_any_element()
}
