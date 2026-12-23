//! A composed graph open as a database (docs/design/graph-composition):
//! `Composed · N stores` on the mode pill, a bar with its stores, the stale
//! banner with Recompose, Save as .rl and the store filter. The temporary
//! store lives as long as the database is open. Fleet → Compose
//! (`home/compose.rs`) builds it and opens it here.

mod conflicts;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::fleet::compose::{Composed, Example, LabelQuorum, SourceStore, Staleness};
use relatitor_core::fleet::context::{source_label, source_letters};
use relatitor_core::shell::{DatabaseId, DatabaseRef, Mode, Route};

use super::home::compose::Job;
use super::open::Recents;
use super::tabs::query::views::graph;
use super::{Shell, open};
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::virtual_list::{VirtualList, VirtualListState};

/// How often an open composed graph checks its sources' checkpoints.
const STALE_CHECK: Duration = Duration::from_secs(3);

/// The composed graphs open as databases, with their temporary stores.
#[derive(Default)]
pub(in crate::shell) struct ComposedGraphs {
    by_database: HashMap<DatabaseId, Opened>,
}

impl ComposedGraphs {
    pub(in crate::shell) fn get(&self, id: DatabaseId) -> Option<&Opened> {
        self.by_database.get(&id)
    }

    /// Only the live temporary result is protected. A saved copy may also
    /// contain provenance properties and is an ordinary independent store.
    pub(in crate::shell) fn write_restriction(&self, id: DatabaseId) -> Option<&'static str> {
        self.by_database.contains_key(&id).then_some(
            "This temporary composed graph is read-only. Choose Save as .rl and open the copy to make changes.",
        )
    }

    /// Release both review lists on the UI thread. Only the temporary stores
    /// need to outlive the background close of the session that reads them.
    pub(in crate::shell) fn drop_for(&mut self, id: DatabaseId) -> impl Send + use<> {
        self.by_database
            .remove(&id)
            .map(|o| (o.composed, o._example))
    }

    /// The names of database `id`'s stores in letter order; none for a
    /// database that is not composed.
    pub(in crate::shell) fn store_names(&self, id: DatabaseId) -> Vec<String> {
        self.get(id).map_or_else(Vec::new, |opened| {
            opened
                .composed
                .stores
                .iter()
                .map(|s| s.store().name.clone())
                .collect()
        })
    }
}

/// `A · name` for the store with `letter`, among `names` in letter order,
/// or the letter alone when there is no such store.
pub(in crate::shell) fn store_label(names: &[String], letter: &str) -> String {
    names
        .iter()
        .enumerate()
        .find(|(i, _)| source_letters(*i) == letter)
        .map_or_else(|| letter.to_owned(), |(i, name)| source_label(i, name))
}

pub(in crate::shell) struct Opened {
    composed: Arc<Composed>,
    job: Job,
    coverage: Option<VirtualListState>,
    review: Option<conflicts::Review>,
    staleness: Staleness,
    busy: bool,
    notice: Option<String>,
    /// The demo's temporary sources, kept while their composition is open.
    _example: Option<Arc<Example>>,
}

impl Opened {
    /// Match explanations and disputed targets belong to this snapshot.
    pub(in crate::shell) fn graph(&self) -> &Composed {
        &self.composed
    }

    /// The stores composed, excluded ones left out, with their position.
    fn composed_stores(&self) -> impl Iterator<Item = (usize, &SourceStore)> {
        self.composed
            .stores
            .iter()
            .enumerate()
            .filter(|(_, s)| s.exclusion().is_none())
            .map(|(i, s)| (i, s.store()))
    }

    fn agreement_button(&self, id: DatabaseId, cx: &mut Context<Shell>) -> AnyElement {
        let count = self.composed_stores().count();
        let threshold = self.job.plan.quorum.unwrap_or(count).min(count);
        let label = if count < 2 {
            "Agreement · Single source".into()
        } else {
            format!("Agreement · {threshold} of {count}")
        };
        let (action, icon) = if self.coverage.is_some() {
            ("Hide", Icon::ChevronDown)
        } else {
            ("Show", Icon::ChevronRight)
        };
        div()
            .debug_selector(|| "compose-agreement-details".into())
            .child(
                Button::new("compose-agreement-details", label.clone())
                    .icon(icon)
                    .aria_label(format!("{label} · {action} counts by label and type"))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(opened) = shell.composed.by_database.get_mut(&id) {
                            opened.review = None;
                            opened.coverage = opened
                                .coverage
                                .is_none()
                                .then(|| VirtualListState::measured(opened.composed.quorum.len()));
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    /// Use the same holder counts that classified this snapshot, including
    /// while the source files have changed and the graph is marked stale.
    fn coverage_list(&self, list: &VirtualListState) -> AnyElement {
        if list.count() == 0 {
            return SMALL.text("No labels or relationship types in this graph.");
        }
        let graph = self.composed.clone();
        div()
            .debug_selector(|| "compose-coverage".into())
            .flex_none()
            .h(px(22. * list.count().min(6) as f32))
            .child(VirtualList::new(
                "compose-coverage",
                list,
                move |i, _, _| {
                    let text = coverage_text(&graph.quorum[i]);
                    SMALL
                        .apply(div())
                        .min_h(px(22.))
                        .id(("compose-coverage-label", i))
                        .role(gpui::Role::Label)
                        .aria_label(text.clone())
                        .child(text)
                        .into_any_element()
                },
            ))
            .into_any_element()
    }

    #[cfg(test)]
    pub(in crate::shell) fn is_stale(&self) -> bool {
        self.staleness == Staleness::Changed
    }

    #[cfg(test)]
    pub(in crate::shell) fn accepted(&self) -> &[relatitor_core::fleet::compose::AcceptedMatch] {
        &self.job.plan.matches
    }
}

fn coverage_text(row: &LabelQuorum) -> String {
    let kind = if row.relationship {
        "Relationship type"
    } else {
        "Node label"
    };
    if row.stores == 1 {
        format!(
            "{kind} · 1 of 1 stores with {} · Single source, added",
            row.name
        )
    } else {
        format!(
            "{kind} · Require {} of {} stores with {}",
            row.required, row.stores, row.name
        )
    }
}

/// What the mode pill of the database showing stands for: a composed graph
/// of several stores, or one store in its mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::shell) enum HeaderMode {
    Composed { stores: usize },
    Plain(Mode),
}

impl HeaderMode {
    pub(in crate::shell) fn of(shell: &Shell) -> Self {
        let route = shell.route();
        route
            .workspace()
            .active_id()
            .and_then(|id| shell.composed.get(id))
            .map_or(Self::Plain(route.mode()), |opened| Self::Composed {
                stores: opened.composed_stores().count(),
            })
    }

    pub(in crate::shell) fn label(self) -> String {
        match self {
            Self::Composed { stores } => format!("Composed · {stores} stores"),
            Self::Plain(mode) => mode.label().into(),
        }
    }

    /// Whether the pill switches the store between a snapshot and following
    /// live. A composed graph's temporary store has no writer to follow.
    pub(in crate::shell) fn can_follow_live(self, route: &Route) -> bool {
        matches!(self, Self::Plain(_)) && open::can_follow_live(route)
    }
}

impl Shell {
    /// Opens `composed` as a database with its own tab. It is not a recent:
    /// its folder is removed when the database closes.
    pub(in crate::shell) fn open_composed(
        &mut self,
        composed: Composed,
        job: Job,
        example: Option<Arc<Example>>,
        cx: &mut Context<Self>,
    ) -> DatabaseId {
        let mut database = DatabaseRef::from_path(composed.path());
        database.name = format!("{} · composed", job.ontology);
        let id = self.open_database_with(database, Recents::Skip, cx);
        self.composed.by_database.insert(
            id,
            Opened {
                composed: Arc::new(composed),
                job,
                coverage: None,
                review: None,
                staleness: Staleness::Unchanged,
                busy: false,
                notice: None,
                _example: example,
            },
        );
        self.watch_staleness(id, cx);
        id
    }

    /// Shows `notice` in the bar of composed database `id`.
    pub(in crate::shell) fn composed_notice(
        &mut self,
        id: DatabaseId,
        notice: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(opened) = self.composed.by_database.get_mut(&id) {
            opened.notice = Some(notice);
            cx.notify();
        }
    }

    /// Shows only what the store with `letter` contributed to composed
    /// database `id`'s Query graph, or every store with None.
    fn set_store_filter(&mut self, id: DatabaseId, letter: Option<String>, cx: &mut Context<Self>) {
        if let Some(tab) = self.query.get_mut(id) {
            tab.views.graph.exploration_mut().set_store(letter);
        }
        graph::refresh(self, id, cx);
    }

    /// Checks the sources' checkpoints now and then while `id` is open.
    fn watch_staleness(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STALE_CHECK).await;
                let Ok(Some(composed)) =
                    this.read_with(cx, |s, _| s.composed.get(id).map(|o| o.composed.clone()))
                else {
                    break;
                };
                let staleness = cx
                    .background_spawn(async move { composed.is_stale() })
                    .await;
                let kept = this.update(cx, |s, cx| {
                    let Some(opened) = s.composed.by_database.get_mut(&id) else {
                        return false;
                    };
                    if opened.staleness != staleness {
                        opened.staleness = staleness;
                        cx.notify();
                    }
                    true
                });
                if !matches!(kept, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Composes the same stores again with the reviewed matches, then
    /// replaces this database with the new graph.
    fn recompose(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(opened) = self.composed.by_database.get_mut(&id).filter(|o| !o.busy) else {
            return;
        };
        opened.busy = true;
        opened.notice = Some("Recomposing…".into());
        let job = opened.job.clone();
        let example = opened._example.clone();
        let work = job.clone();
        let task = cx.background_spawn(async move { work.run(&Default::default()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |s, cx| match result {
                Ok(composed) if s.composed.get(id).is_some() => {
                    s.close_database(id, cx);
                    s.open_composed(composed, job, example, cx);
                }
                Ok(_) => {}
                Err(e) => {
                    if let Some(opened) = s.composed.by_database.get_mut(&id) {
                        opened.busy = false;
                    }
                    s.composed_notice(id, format!("Could not recompose. {e}"), cx);
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Asks for a new path and copies the composed graph there with the
    /// core's save (a clone, counted on both sides).
    fn save_composed(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(opened) = self.composed.get(id) else {
            return;
        };
        let composed = opened.composed.clone();
        let name = format!("{}.rl", opened.job.ontology);
        let folder = std::env::home_dir().unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let target = path.clone();
            let saved = cx
                .background_spawn(async move { composed.save(&target) })
                .await;
            let notice = match saved {
                Ok(_) => format!("Saved as {}.", path.display()),
                Err(e) => format!("Could not save. {e}"),
            };
            this.update(cx, |s, cx| s.composed_notice(id, notice, cx))
                .ok();
        })
        .detach();
    }
}

/// The bar under the header of a composed database.
pub(in crate::shell) fn bar(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let id = shell.route.workspace().active_id()?;
    let opened = shell.composed.get(id)?;
    let theme = cx.theme().clone();
    let shown = shell
        .query
        .get(id)
        .and_then(|tab| tab.views.graph.exploration().store());
    let stores: Vec<String> = opened
        .composed_stores()
        .map(|(i, store)| source_label(i, &store.name))
        .collect();
    let filter_pill = |key: usize, text: String, letter: Option<String>| {
        let on = shown == letter.as_deref();
        div()
            .debug_selector(move || format!("compose-filter-{key}"))
            .child(
                Pill::new(("compose-filter", key), text)
                    .tone(if on {
                        PillTone::Accent
                    } else {
                        PillTone::Neutral
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.set_store_filter(id, letter.clone(), cx);
                    })),
            )
    };
    let mut filters = vec![filter_pill(0, "All stores".into(), None)];
    for (key, (i, store)) in opened.composed_stores().enumerate() {
        filters.push(filter_pill(
            key + 1,
            source_label(i, &store.name),
            Some(store.letter.clone()),
        ));
    }
    let excluded: Vec<String> = opened
        .composed
        .stores
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let exclusion = s.exclusion()?;
            Some(format!(
                "{}: {}",
                source_label(i, &s.store().name),
                exclusion.reason()
            ))
        })
        .collect();
    let warning = |selector: &'static str, text: String| {
        SMALL
            .apply(div())
            .debug_selector(move || selector.into())
            .text_color(theme.warn)
            .child(text)
    };
    Some(
        div()
            .debug_selector(|| "compose-bar".into())
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .px(px(16.))
            .py(px(6.))
            .border_b_1()
            .border_color(theme.line)
            .when(opened.staleness == Staleness::Changed, |d| {
                d.child(
                    div()
                        .debug_selector(|| "compose-stale".into())
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(theme.warn)
                        .child(crate::icons::icon(Icon::Warning).size(px(14.)))
                        .child("Stale: a source has changed since this graph was composed.")
                        .child(
                            div().debug_selector(|| "compose-recompose".into()).child(
                                Button::new("compose-recompose", "Recompose")
                                    .disabled(opened.busy)
                                    .on_click(cx.listener(move |s, _, _, cx| s.recompose(id, cx))),
                            ),
                        ),
                )
            })
            .when(opened.staleness == Staleness::Unknown, |d| {
                d.child(warning(
                    "compose-stale-unknown",
                    "A source could not be checked for changes since this graph was composed."
                        .into(),
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(SMALL.text(format!("Composed from {}", stores.join(", "))))
                    .child(div().flex_1())
                    .child(opened.agreement_button(id, cx))
                    .child(opened.conflicts_button(id, cx))
                    .child(
                        div().debug_selector(|| "compose-save".into()).child(
                            Button::new("compose-save", "Save as .rl…")
                                .icon(Icon::Database)
                                .on_click(cx.listener(move |s, _, _, cx| s.save_composed(id, cx))),
                        ),
                    ),
            )
            .when_some(opened.coverage.as_ref(), |d, list| {
                d.child(opened.coverage_list(list))
            })
            .when_some(opened.review.as_ref(), |d, review| {
                d.child(review.panel(opened, id, cx))
            })
            .when(!excluded.is_empty(), |d| {
                d.child(warning(
                    "compose-excluded",
                    format!("Left out: {}", excluded.join(" · ")),
                ))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(SMALL.text("Show on canvas"))
                    .children(filters),
            )
            .when(!opened.composed.missing.is_empty(), |d| {
                let names: Vec<String> = opened
                    .composed
                    .missing
                    .iter()
                    .map(|m| format!("{} “{}” ↔ “{}”", m.label, m.left.text, m.right.text))
                    .collect();
                d.child(warning(
                    "compose-missing",
                    format!(
                        "Accepted matches no longer found, not merged: {}.",
                        names.join(", ")
                    ),
                ))
            })
            .when_some(opened.notice.clone(), |d, notice| {
                d.child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "compose-bar-notice".into())
                        .text_color(theme.muted)
                        .child(notice),
                )
            })
            .into_any_element(),
    )
}
