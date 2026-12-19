//! A composed graph open as a database: `Composed · N stores` on the mode
//! pill, a bar with its stores, the stale banner with Recompose, Save as .rl
//! and the store filter. The temporary store lives as long as the database
//! is open.

use std::sync::Arc;
use std::time::Duration;

use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::fleet::compose::{Composed, Example, Staleness};
use relatitor_core::shell::{DatabaseId, DatabaseRef};

use super::{Job, Shell};
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::button::Button;
use crate::ui::pill::{Pill, PillTone};

/// How often an open composed graph checks its sources' checkpoints.
const STALE_CHECK: Duration = Duration::from_secs(3);

pub(in crate::shell) struct Opened {
    composed: Arc<Composed>,
    job: Job,
    /// The store letter whose contribution the canvas shows, or every store.
    pub(in crate::shell) filter: Option<String>,
    stale: bool,
    busy: bool,
    notice: Option<String>,
    /// The demo's temporary sources, kept while their composition is open.
    _example: Option<Arc<Example>>,
}

impl Opened {
    /// The stores composed, excluded ones left out: (letter, name).
    fn composed_stores(&self) -> impl Iterator<Item = (&str, &str)> {
        self.composed
            .stores
            .iter()
            .filter(|s| s.exclusion().is_none())
            .map(|s| (s.store().letter.as_str(), s.store().name.as_str()))
    }

    #[cfg(test)]
    pub(in crate::shell) fn is_stale(&self) -> bool {
        self.stale
    }

    #[cfg(test)]
    pub(in crate::shell) fn accepted(&self) -> &[relatitor_core::fleet::compose::AcceptedMatch] {
        &self.job.plan.matches
    }

    /// The name of the store with `letter`.
    pub(in crate::shell) fn store_name(&self, letter: &str) -> Option<&str> {
        self.composed
            .stores
            .iter()
            .find(|s| s.store().letter == letter)
            .map(|s| s.store().name.as_str())
    }
}

/// The mode pill's words for the database showing, when it is composed.
pub(in crate::shell) fn mode_label(shell: &Shell) -> Option<String> {
    let id = shell.route.workspace().active_id()?;
    let opened = shell.composed.get(&id)?;
    Some(format!(
        "Composed · {} stores",
        opened.composed_stores().count()
    ))
}

impl Shell {
    /// Opens `composed` as a database with its own tab. It is not a recent:
    /// its folder is removed when the database closes.
    pub(super) fn open_composed(
        &mut self,
        composed: Composed,
        job: Job,
        example: Option<Arc<Example>>,
        cx: &mut Context<Self>,
    ) -> DatabaseId {
        let mut database = DatabaseRef::from_path(composed.path());
        database.name = format!("{} · composed", job.ontology);
        let id = self.open_database_with(database, false, cx);
        self.composed.insert(
            id,
            Opened {
                composed: Arc::new(composed),
                job,
                filter: None,
                stale: false,
                busy: false,
                notice: None,
                _example: example,
            },
        );
        self.watch_staleness(id, cx);
        id
    }

    /// Checks the sources' checkpoints now and then while `id` is open.
    fn watch_staleness(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(STALE_CHECK).await;
                let Ok(Some(composed)) =
                    this.read_with(cx, |s, _| s.composed.get(&id).map(|o| o.composed.clone()))
                else {
                    break;
                };
                let stale = cx
                    .background_spawn(async move { composed.is_stale() == Staleness::Changed })
                    .await;
                let kept = this.update(cx, |s, cx| {
                    let Some(opened) = s.composed.get_mut(&id) else {
                        return false;
                    };
                    if opened.stale != stale {
                        opened.stale = stale;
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
        let Some(opened) = self.composed.get_mut(&id).filter(|o| !o.busy) else {
            return;
        };
        opened.busy = true;
        opened.notice = Some("Recomposing…".into());
        let job = opened.job.clone();
        let example = opened._example.clone();
        let settings = self.fleet.sources.settings_path.clone();
        let work = job.clone();
        let task = cx.background_spawn(async move { work.run(settings, &Default::default()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |s, cx| match result {
                Ok(composed) if s.composed.contains_key(&id) => {
                    s.close_database(id, cx);
                    s.open_composed(composed, job, example, cx);
                }
                Ok(_) => {}
                Err(e) => {
                    if let Some(opened) = s.composed.get_mut(&id) {
                        opened.busy = false;
                        opened.notice = Some(format!("Could not recompose. {e}"));
                        cx.notify();
                    }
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
        let Some(opened) = self.composed.get(&id) else {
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
            this.update(cx, |s, cx| {
                if let Some(opened) = s.composed.get_mut(&id) {
                    opened.notice = Some(match saved {
                        Ok(_) => format!("Saved as {}.", path.display()),
                        Err(e) => format!("Could not save. {e}"),
                    });
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

/// The bar under the header of a composed database.
pub(in crate::shell) fn bar(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let id = shell.route.workspace().active_id()?;
    let opened = shell.composed.get(&id)?;
    let theme = cx.theme().clone();
    let stores: Vec<String> = opened
        .composed_stores()
        .map(|(letter, name)| format!("{letter} · {name}"))
        .collect();
    let filter_pill = |key: usize, text: String, letter: Option<String>| {
        let on = opened.filter == letter;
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
    for (i, (letter, name)) in opened.composed_stores().enumerate() {
        filters.push(filter_pill(
            i + 1,
            format!("{letter} · {name}"),
            Some(letter.to_owned()),
        ));
    }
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
            .when(opened.stale, |d| {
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
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(SMALL.text(format!("Composed from {}", stores.join(", "))))
                    .child(div().flex_1())
                    .child(
                        div().debug_selector(|| "compose-save".into()).child(
                            Button::new("compose-save", "Save as .rl…")
                                .icon(Icon::Database)
                                .on_click(cx.listener(move |s, _, _, cx| s.save_composed(id, cx))),
                        ),
                    ),
            )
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
                d.child(
                    SMALL
                        .apply(div())
                        .debug_selector(|| "compose-missing".into())
                        .text_color(theme.warn)
                        .child(format!(
                            "Accepted matches no longer found, not merged: {}.",
                            names.join(", ")
                        )),
                )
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
