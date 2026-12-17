//! Matched place names (#97, #693). Only opt-outs go to settings. Conflicting
//! outlines require explicit preview in this map, without another query.
use super::{MapLens, lines::LinesLoaded};
use crate::{
    shell::Shell,
    theme::Theme,
    typography::SMALL,
    ui::{
        button::Button,
        map::{basemap::Highlight, overlay::OverlayColour},
        pill::{Pill, PillTone},
        switch::Switch,
    },
};
use gpui::{AnyElement, Context, div, prelude::*, px};
use relatitor_core::{
    basemap::{
        names::{AreaMatch, AreaMatches},
        projection::LonLat,
        regions::Level,
    },
    shell::DatabaseId,
};
use std::collections::{BTreeSet, HashMap};

const PAGE: usize = 8;

#[derive(Default)]
pub(super) struct Matches {
    pub hits: AreaMatches,
    pub off: BTreeSet<String>,
    // A different point or candidate for the same node needs its own review.
    previews: HashMap<String, (Level, usize, LonLat)>,
    pub page: Option<usize>,
}

impl Matches {
    fn enabled(&self, id: &str, hit: &AreaMatch) -> bool {
        if let Some(conflict) = &hit.conflict {
            return self.previews.get(id) == Some(&(hit.level, hit.feature, conflict.stored));
        }
        !self.off.contains(id)
    }

    pub fn label(&self, id: &str) -> Option<LonLat> {
        let hit = self.hits.get(id)?;
        self.enabled(id, hit).then_some(hit.label)
    }

    pub fn panel(&self, id: DatabaseId, theme: &Theme, cx: &mut Context<Shell>) -> AnyElement {
        let mut countries = 0;
        let mut states = 0;
        let mut conflicts = 0;
        for (node, hit) in &self.hits {
            conflicts += usize::from(hit.conflict.is_some());
            if !self.enabled(node, hit) {
                continue;
            }
            match hit.level {
                Level::Country => countries += 1,
                Level::State => states += 1,
            }
        }
        let last = self.hits.len().saturating_sub(1) / PAGE;
        let page = self.page.unwrap_or(0).min(last);
        let expanded = self.page.is_some();
        let header = format!(
            "{} matched · Countries {countries} · States {states}",
            countries + states
        );
        let review = match (expanded, conflicts) {
            (true, _) => "Hide matches".to_owned(),
            (false, 0) => "Review matches".to_owned(),
            (false, 1) => "Review matches · 1 conflict".to_owned(),
            (false, n) => format!("Review matches · {n} conflicts"),
        };
        let mut body = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(5.))
            .child(
                SMALL
                    .apply(div())
                    .debug_selector(|| "explore-area-count".into())
                    .text_color(theme.text)
                    .child(header),
            )
            .child(
                div()
                    .debug_selector(|| "explore-area-matches".into())
                    .child(
                        Button::new("explore-area-matches", review).on_click(cx.listener(
                            move |shell, _, _, cx| {
                                shell.match_page(id, (!expanded).then_some(0), cx)
                            },
                        )),
                    ),
            );
        if expanded {
            let rules = "Exact names come first, then alternatives. Countries take priority over states. The nearest label breaks ties. Only regions containing the stored point appear automatically. Preview changes this map only. Filters always use stored points.";
            body = body.child(SMALL.apply(div()).text_color(theme.muted).child(rules));
            if self.hits.is_empty() {
                body = body.child(SMALL.apply(div()).child("No place names matched."));
            }
            // Keep conflicts at the top, including while previewing them.
            let rows = self
                .hits
                .iter()
                .filter(|(_, hit)| hit.conflict.is_some())
                .chain(self.hits.iter().filter(|(_, hit)| hit.conflict.is_none()));
            for (i, (node, hit)) in rows.enumerate().skip(page * PAGE).take(PAGE) {
                let enabled = self.enabled(node, hit);
                if let Some(conflict) = &hit.conflict {
                    let region = match &conflict.country {
                        Some(country) => format!("{}, {country}", hit.name),
                        None => hit.name.to_owned(),
                    };
                    let description = format!("{} · #{node} → {region}", hit.caption);
                    let stored = conflict.stored;
                    let candidate = (hit.level, hit.feature, stored);
                    let node = node.clone();
                    let toggle = Switch::new(("explore-area-preview", i), enabled)
                        .label("Preview region on this map")
                        .on_change(cx.listener(move |s, enabled: &bool, _, cx| {
                            let Some(lens) = s.map_lens_mut(id) else {
                                return;
                            };
                            if *enabled {
                                lens.matches.previews.insert(node.clone(), candidate);
                            } else {
                                lens.matches.previews.remove(&node);
                            }
                            lens.drawn = None;
                            lens.fitted = None;
                            lens.hovered = None;
                            lens.lines.hovered = None;
                            cx.notify();
                        }));
                    body = body.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .items_start()
                            .child(
                                Pill::new(("area-conflict", i), "Point outside region")
                                    .tone(PillTone::Warning),
                            )
                            .child(
                                SMALL
                                    .apply(div())
                                    .debug_selector(|| description.clone())
                                    .child(description),
                            )
                            .child(SMALL.apply(div()).text_color(theme.muted).child(format!(
                                "Stored · lat {:.4}, lon {:.4}",
                                stored.lat, stored.lon
                            )))
                            .child(
                                div()
                                    .debug_selector(move || format!("explore-area-switch-{i}"))
                                    .child(toggle),
                            ),
                    );
                    continue;
                }
                let level = match hit.level {
                    Level::Country => "Country",
                    Level::State => "State or province",
                };
                let rule = if hit.alternate { "alternate" } else { "exact" };
                let description = format!(
                    "{} · #{} → {} · {} ({})",
                    hit.caption, node, hit.name, level, rule
                );
                let node = node.clone();
                let toggle = Switch::new(("explore-area-switch", i), enabled).on_change(
                    cx.listener(move |s, enabled: &bool, _, cx| {
                        s.change_preferences(
                            id,
                            |prefs| {
                                if *enabled {
                                    prefs.place_dots.remove(&node);
                                } else {
                                    prefs.place_dots.insert(node.clone());
                                }
                            },
                            cx,
                        );
                    }),
                );
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(SMALL.apply(div()).flex_1().min_w_0().child(description))
                        .child(
                            div()
                                .debug_selector(move || format!("explore-area-switch-{i}"))
                                .child(toggle),
                        ),
                );
            }
            if last > 0 {
                let prev = Button::new("areas-prev", "Previous")
                    .disabled(page == 0)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.match_page(id, Some(page.saturating_sub(1)), cx)
                    }));
                let next = Button::new("areas-next", "Next")
                    .disabled(page >= last)
                    .on_click(cx.listener(move |s, _, _, cx| s.match_page(id, Some(page + 1), cx)));
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(prev)
                        .child(
                            SMALL
                                .apply(div())
                                .child(format!("{} of {}", page + 1, last + 1)),
                        )
                        .child(next),
                );
            }
        }
        body.into_any_element()
    }
}

impl Shell {
    pub(super) fn match_page(
        &mut self,
        id: DatabaseId,
        page: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if let Some(lens) = self.map_lens_mut(id) {
            lens.matches.page = page;
            cx.notify();
        }
    }
}

pub(super) fn update(lens: &mut MapLens, selected: Option<&str>, slot: u32) -> Vec<Highlight> {
    let mut hits = lens
        .load
        .retained()
        .map(|r| r.points.matches.clone())
        .unwrap_or_default();
    if let Some(LinesLoaded::Pairs(read)) = &lens.lines.loaded
        && lens.lines.chosen.is_some()
    {
        for (id, hit) in &read.matches {
            hits.entry(id.clone()).or_insert_with(|| hit.clone());
        }
    }
    lens.matches.hits = hits;
    let visible: HashMap<_, _> = lens
        .places()
        .iter()
        .map(|p| (p.id.as_str(), p.in_filter))
        .collect();
    let mut areas = Vec::<Highlight>::new();
    let mut used = HashMap::new();
    for (node, hit) in &lens.matches.hits {
        if !lens.matches.enabled(node, hit) {
            continue;
        }
        let selected = selected == Some(node.as_str());
        let faded = visible.get(node.as_str()) == Some(&false);
        let colour = if selected {
            OverlayColour::Selection
        } else {
            OverlayColour::LabelSlot(slot)
        };
        let key = (hit.level, hit.feature);
        let i = *used.entry(key).or_insert_with(|| {
            areas.push(Highlight {
                area: hit.clone(),
                colour,
                faded,
            });
            areas.len() - 1
        });
        if selected {
            areas[i].colour = colour;
        }
        areas[i].faded &= faded;
    }
    areas
}
