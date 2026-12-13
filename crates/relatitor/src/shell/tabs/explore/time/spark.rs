//! The sparkline of the Time lens (issue #336; `docs/design/screens.md`, "J.
//! Time lens"): a relationship property over time for the selected node, in
//! the lens's right panel, as the brief draws one article's rank across its
//! snapshots.
//!
//! - The series comes from the core ([`spark_series`]): the first
//!   relationship type, in the catalog's order, with a real date and a
//!   number (provisional; a picker is later).
//! - For the database's selected node (the first selected element, when it
//!   is a node) the core's [`spark_statement`] is read on the lens's own
//!   [`QueryRunner`], with the session's safe mode and the default timeout
//!   (ADR-0048), keyed by the node, the series and the snapshot, so a new
//!   snapshot reads again.
//! - The line and its dots are in the accent colour and the two rules, at
//!   the lowest and the highest value, in the line colour (ADR-0016). Under
//!   it, the core's words: how many relationships, the span and the range.

use std::time::SystemTime;

use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, PathBuilder, Pixels, Rgba, Subscription,
    Window, canvas, div, fill, point, prelude::*, px, size,
};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::time::{
    SparkSeries, spark_caption, spark_points, spark_positions, spark_series, spark_statement,
    spark_words,
};
use relatitor_core::inspect::parse_element_id;
use relatitor_core::result::{Date, ResultSet};
use relatitor_core::shell::{DatabaseId, OpenState, Selected};

use super::super::state::profile_run_options;
use super::profile_of;
use crate::icons::{Icon, icon};
use crate::query_runner::{QueryRunner, RunEvent, RunState, run_statement};
use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::{BODY, MONO, SMALL};
use crate::ui::progress::InlineProgress;
use crate::ui::section_caption::SectionCaption;

/// The height of the sparkline's box, as in the brief.
pub const SPARK_HEIGHT: f32 = 46.;

/// What the sparkline is read for: the node, the series and the snapshot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SparkKey {
    pub node: i64,
    pub series: SparkSeries,
    pub snapshot: SystemTime,
}

/// What the sparkline read, or why it could not.
type SparkResult = Result<Vec<(Date, f64)>, String>;

/// The sparkline's runner and what it read.
pub(crate) struct Spark {
    runner: Entity<QueryRunner<ResultSet>>,
    running: Option<SparkKey>,
    read: Option<(SparkKey, SparkResult)>,
    _subscriptions: Vec<Subscription>,
}

impl Spark {
    pub(super) fn new(id: DatabaseId, cx: &mut Context<Shell>) -> Self {
        let runner = cx.new(|_| QueryRunner::<ResultSet>::new());
        let subscriptions = vec![
            cx.observe(&runner, |_, _, cx| cx.notify()),
            cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
                if *event == RunEvent::Done {
                    done(shell, id, cx);
                }
            }),
        ];
        Self {
            runner,
            running: None,
            read: None,
            _subscriptions: subscriptions,
        }
    }

    /// The points read for `key`, once read.
    pub(crate) fn points_for(&self, key: &SparkKey) -> Option<&SparkResult> {
        self.read
            .as_ref()
            .filter(|(read, _)| read == key)
            .map(|(_, result)| result)
    }

    /// Whether the sparkline is being read.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_busy(&self, cx: &gpui::App) -> bool {
        self.runner.read(cx).is_busy()
    }
}

/// The series the lens draws for `id`: the first the core finds, once the
/// catalog and the type profile are read.
pub(crate) fn series_of(shell: &Shell, id: DatabaseId) -> Option<SparkSeries> {
    let db = shell.route().workspace().get(id)?;
    let CatalogState::Loaded(catalog) = db.catalog() else {
        return None;
    };
    let profile = profile_of(shell, id)?;
    spark_series(&profile, catalog).into_iter().next()
}

/// The node selected in `id`, as Relate's integer id.
fn selected_node(shell: &Shell, id: DatabaseId) -> Option<i64> {
    match shell.route().workspace().get(id)?.selection()? {
        Selected::Node(element) => parse_element_id(element),
        _ => None,
    }
}

/// What the sparkline needs now: the series, and the key once a node is
/// selected.
pub(crate) fn wanted(shell: &Shell, id: DatabaseId) -> Option<(SparkSeries, Option<SparkKey>)> {
    let series = series_of(shell, id)?;
    let db = shell.route().workspace().get(id)?;
    let snapshot = db.session()?.snapshot_time();
    let key = selected_node(shell, id).map(|node| SparkKey {
        node,
        series: series.clone(),
        snapshot,
    });
    Some((series, key))
}

/// Before the next frame: reads the sparkline of the selected node when it
/// has not been read for it. A read still running for another node is
/// stopped first.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if db.state() != &OpenState::Open {
        return;
    }
    let Some((_, Some(key))) = wanted(shell, id) else {
        return;
    };
    let Some(spark) = shell.explore.get(id).map(|tab| &tab.time.spark) else {
        return;
    };
    if spark.points_for(&key).is_some() || spark.running.as_ref() == Some(&key) {
        return;
    }
    let runner = spark.runner.clone();
    if runner.read(cx).is_busy() {
        runner.update(cx, |r, cx| r.stop(cx));
        return;
    }
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let options = profile_run_options(session, &defaults);
    let (statement, params) = spark_statement(key.node, &key.series);
    let started = runner.update(cx, |r, cx| {
        run_statement(r, session, statement, params, options, cx)
    });
    if started.is_ok()
        && let Some(tab) = shell.explore.get_mut(id)
    {
        tab.time.spark.running = Some(key);
        cx.notify();
    }
}

/// The read ended: keep its points, or why it failed.
fn done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let spark = &mut tab.time.spark;
    let (state, result) = spark
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some(key) = spark.running.take() else {
        return;
    };
    let outcome = match (state, result) {
        (RunState::Finished { .. }, Some(rows)) => Ok(spark_points(&rows.rows)),
        (RunState::Failed(err), _) => Err(format!("{err}.")),
        (RunState::TimedOut { limit }, _) => Err(format!(
            "The sparkline ran past the statement timeout ({} s).",
            limit.as_secs().max(1)
        )),
        _ => {
            cx.notify();
            return;
        }
    };
    spark.read = Some((key, outcome));
    cx.notify();
}

/// The colours of the sparkline: the line and its dots, and the rules.
pub fn spark_colours(theme: &Theme) -> (Rgba, Rgba) {
    (theme.accent, theme.line)
}

/// The sparkline section of the right panel; nothing when no relationship
/// type has a date and a number.
pub(super) fn spark_section(shell: &Shell, id: DatabaseId, theme: &Theme) -> Option<AnyElement> {
    let (series, key) = wanted(shell, id)?;
    let spark = &shell.explore.get(id)?.time.spark;
    let muted = |words: String| {
        SMALL
            .apply(div())
            .debug_selector(|| "explore-time-spark-words".into())
            .text_color(theme.muted)
            .child(words)
            .into_any_element()
    };
    let body: AnyElement = match key.as_ref().map(|k| spark.points_for(k)) {
        None => muted(format!(
            "Select a node to draw its {} {} over time.",
            series.relationship_type, series.value_property
        )),
        Some(None) => {
            InlineProgress::new("explore-time-spark-progress", "Reading…").into_any_element()
        }
        Some(Some(Err(why))) => SMALL
            .apply(div())
            .flex()
            .gap(px(6.))
            .child(
                div()
                    .text_color(theme.warn)
                    .child(icon(Icon::Warning).size(px(14.))),
            )
            .child(why.clone())
            .into_any_element(),
        Some(Some(Ok(points))) if points.is_empty() => muted(spark_words(points, &series)),
        Some(Some(Ok(points))) => {
            let positions = spark_positions(points);
            let (line, rule) = spark_colours(theme);
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .debug_selector(|| "explore-time-spark-line".into())
                        .w_full()
                        .h(px(SPARK_HEIGHT))
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    paint_spark(bounds, &positions, line, rule, window)
                                },
                            )
                            .size_full(),
                        ),
                )
                .child(
                    MONO.apply(div())
                        .debug_selector(|| "explore-time-spark-words".into())
                        .text_color(theme.muted)
                        .child(spark_words(points, &series)),
                )
                .into_any_element()
        }
    };
    Some(
        div()
            .debug_selector(|| "explore-time-spark".into())
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(SectionCaption::new("Over time"))
            .child(
                BODY.apply(div())
                    .text_color(theme.text)
                    .child(spark_caption(&series)),
            )
            .child(body)
            .into_any_element(),
    )
}

/// Paints the rules at the lowest and highest value, the line through the
/// points and a dot on each, inside `bounds`. Positions run from 0 to 1, up
/// from the bottom.
fn paint_spark(
    bounds: Bounds<Pixels>,
    positions: &[(f64, f64)],
    line: Rgba,
    rule: Rgba,
    window: &mut Window,
) {
    let (pad_x, pad_y) = (4.0_f32, 5.0_f32);
    let width = (f32::from(bounds.size.width) - 2. * pad_x).max(1.);
    let height = (f32::from(bounds.size.height) - 2. * pad_y).max(1.);
    let at = |(x, y): (f64, f64)| {
        bounds.origin
            + point(
                px(pad_x + x as f32 * width),
                px(pad_y + (1. - y as f32) * height),
            )
    };
    for y in [pad_y, pad_y + height] {
        window.paint_quad(fill(
            Bounds::new(
                bounds.origin + point(px(0.), px(y)),
                size(bounds.size.width, px(1.)),
            ),
            rule,
        ));
    }
    let points: Vec<_> = positions.iter().map(|p| at(*p)).collect();
    if points.len() >= 2 {
        let mut builder = PathBuilder::stroke(px(1.3));
        builder.add_polygon(&points, false);
        if let Ok(path) = builder.build() {
            window.paint_path(path, line);
        }
    }
    let r = if points.len() == 1 { 2.5 } else { 1.5 };
    for p in points {
        window.paint_quad(
            fill(
                Bounds::new(p - point(px(r), px(r)), size(px(2. * r), px(2. * r))),
                line,
            )
            .corner_radii(px(r)),
        );
    }
}
