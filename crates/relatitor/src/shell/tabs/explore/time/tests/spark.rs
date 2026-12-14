use relatitor_core::explore::time::{SparkSeries, spark_caption};

use super::*;

fn open_city_sparkline(
    shell: &Entity<Shell>,
    path: &Path,
    cx: &mut VisualTestContext,
) -> DatabaseId {
    let id = open_explore_on(shell, path, "City", cx);
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Table, cx)));
    settle(shell, cx, "the table", |s, cx| {
        s.explore_lens_settled(id, cx)
    });
    shell
        .update(cx, |s, cx| s.select_lens_node(id, 0, cx))
        .expect("the table has a first city");
    shell.update(cx, |s, cx| assert!(s.select_lens(id, Lens::Time, cx)));
    id
}

fn read_sparkline(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> (SparkSeries, Vec<(Date, f64)>) {
    settle(shell, cx, "the sparkline", |s, cx| {
        let Some(lens) = s.time_lens(id) else {
            return false;
        };
        !lens.spark.is_busy(cx)
            && super::super::spark::wanted(s, id)
                .and_then(|wanted| wanted.key)
                .is_some_and(|key| lens.spark.points_for(&key).is_some())
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert!(drawn(cx, "explore-time-spark-line".into()));
    shell.read_with(cx, |s, _| {
        let wanted = super::super::spark::wanted(s, id).unwrap();
        let points = s
            .time_lens(id)
            .unwrap()
            .spark
            .points_for(&wanted.key.unwrap())
            .unwrap()
            .clone()
            .expect("the sparkline is read");
        (wanted.series, points)
    })
}

fn sparkline_for_a_city(choice: ThemeChoice, cx: &mut TestAppContext) {
    use super::super::spark::{SPARK_HEIGHT, spark_colours};
    use relatitor_core::explore::time::spark_words;
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_city_sparkline(&shell, &path, cx);
    let (series, points) = read_sparkline(&shell, id, cx);
    assert!(!drawn(cx, "explore-time-series-picker".into()));
    assert_eq!(
        (
            series.relationship_type.as_str(),
            series.date_property.as_str(),
            series.value_property.as_str()
        ),
        ("ROAD", "opened", "km")
    );
    // Every city has at least one road.
    assert!(!points.is_empty());
    assert!(points.windows(2).all(|w| w[0].0 <= w[1].0));
    assert!(drawn(cx, "explore-time-spark".into()));
    assert!(drawn(cx, "explore-time-spark-words".into()));
    let line = bounds(cx, "explore-time-spark-line".into());
    assert_eq!(line.size.height, px(SPARK_HEIGHT));
    let words = spark_words(&points, &series);
    assert!(words.contains(" ROAD relationship"), "{words}");
    assert!(words.contains("km "), "{words}");
    let theme = cx.update(|_, cx| cx.theme().clone());
    assert_eq!(spark_colours(&theme), (theme.accent, theme.line));
}

/// Issue #336: a selected node with dated relationships draws a sparkline
/// in the Time lens's right panel, with its words. Dark theme.
#[gpui::test]
fn a_selected_node_with_dated_relationships_draws_a_sparkline(cx: &mut TestAppContext) {
    sparkline_for_a_city(ThemeChoice::Dark, cx);
}

/// The same in the light theme.
#[gpui::test]
fn a_selected_node_draws_a_sparkline_in_light(cx: &mut TestAppContext) {
    sparkline_for_a_city(ThemeChoice::Light, cx);
}

/// Issue #457: two series on the same type, one rising and one falling.
fn choose_series(choice: ThemeChoice, cx: &mut TestAppContext) {
    let (_dir, path) = temporary_store("series");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect()
            .unwrap()
            .query(
                "CREATE (c:City {founded: date('2000-01-01')}), \
                 (c)-[:ROAD {opened: date('2010-01-01'), km: 10, toll: 4.5}]->(:Town), \
                 (c)-[:ROAD {opened: date('2020-01-01'), km: 20, toll: 1.5}]->(:Town)",
            )
            .unwrap();
        db.checkpoint().unwrap();
    }
    let (shell, cx) = open_shell(choice, cx);
    let id = open_city_sparkline(&shell, &path, cx);
    // #564: the divider follows the full picker instruction, including
    // months with six weeks. The right panel scrolls as a single unit.
    read_sparkline(&shell, id, cx);
    let panel = shell.read_with(cx, |s, _| s.explore_dates(id).unwrap().panel.clone());
    cx.simulate_resize(size(px(1172.), px(762.)));
    for month in [1, 2] {
        panel.update(cx, |p, cx| p.move_to(d(2000, month, 1), cx));
        cx.run_until_parked();
        let hint = bounds(cx, "explore-time-picker-summary-empty".into());
        let picker = bounds(cx, "explore-time-panel".into());
        let right = bounds(cx, "explore-time-right".into());
        let spark = bounds(cx, "explore-time-spark".into());
        assert!(hint.bottom() + px(12.) <= picker.bottom());
        assert!(hint.bottom() <= right.bottom());
        assert!(picker.bottom() < spark.top());
    }
    cx.simulate_resize(size(px(1600.), px(900.)));
    cx.run_until_parked();
    let km = [(d(2010, 1, 1), 10.), (d(2020, 1, 1), 20.)];
    let toll = [(d(2010, 1, 1), 4.5), (d(2020, 1, 1), 1.5)];
    for (pick, caption, expected) in [
        (None, "ROAD km over opened", km),
        (Some(1), "ROAD toll over opened", toll),
        (Some(0), "ROAD km over opened", km),
    ] {
        if let Some(at) = pick {
            let trigger = bounds(cx, "explore-time-series-picker".into());
            cx.simulate_click(trigger.center(), Modifiers::none());
            cx.run_until_parked();
            let row = bounds(cx, format!("explore-time-series-{at}"));
            cx.simulate_click(row.center(), Modifiers::none());
            cx.run_until_parked();
            assert!(!drawn(cx, "explore-time-series-0".into()));
        }
        let (series, points) = read_sparkline(&shell, id, cx);
        assert_eq!(spark_caption(&series), caption);
        assert_eq!(points, expected);
        assert!(drawn(cx, "explore-time-spark-words".into()));
    }
}

#[gpui::test]
fn choose_series_dark(cx: &mut TestAppContext) {
    choose_series(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn choose_series_light(cx: &mut TestAppContext) {
    choose_series(ThemeChoice::Light, cx);
}
