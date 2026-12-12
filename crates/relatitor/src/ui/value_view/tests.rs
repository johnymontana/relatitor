//! Tests for typed values: every type draws in both variants and both themes,
//! long text is cut before layout, and links open only after a click and a yes.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Context, Entity, Modifiers, Render, TestAppContext, VisualTestContext, Window, div};
use relatitor_core::settings::ThemeChoice;

use super::*;
use crate::theme;

/// Every sample in both variants, folded and expanded, with a toggle.
struct AllSamples;

impl Render for AllSamples {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(gpui::px(900.)).flex().flex_col().children(
            samples()
                .into_iter()
                .enumerate()
                .flat_map(|(i, (_, value))| {
                    let value = Rc::new(value);
                    [
                        (Variant::Compact, false),
                        (Variant::Expanded, false),
                        (Variant::Expanded, true),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(move |(j, (variant, expanded))| {
                        div().w(gpui::px(300.)).child(
                            ValueView::new(
                                ElementId::named_usize("sample", i * 3 + j),
                                value.clone(),
                            )
                            .variant(variant)
                            .expanded(expanded)
                            .on_toggle(|_, _| {}),
                        )
                    })
                }),
        )
    }
}

#[test]
fn the_samples_cover_every_value_type() {
    let types: std::collections::HashSet<&str> =
        samples().iter().map(|(_, v)| v.type_name()).collect();
    for name in [
        "NULL",
        "BOOLEAN",
        "INTEGER",
        "FLOAT",
        "STRING",
        "BYTES",
        "LIST",
        "MAP",
        "NODE",
        "RELATIONSHIP",
        "PATH",
        "POINT",
        "DATE",
        "TIME",
        "LOCAL_TIME",
        "LOCAL_DATETIME",
        "DATETIME",
        "DURATION",
        "VECTOR",
        "UUID",
    ] {
        assert!(types.contains(name), "no sample of {name}");
    }
    assert_eq!(types.len(), 20, "a Value type was added: add a sample");
}

#[gpui::test]
fn every_sample_draws_in_both_variants_and_themes(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|cx| {
            theme::init_for_tests(choice, cx);
            crate::ui::init(cx);
        });
        let (_view, cx) = cx.add_window_view(|_, _| AllSamples);
        cx.run_until_parked();
    }
}

#[test]
fn a_compact_cell_lays_out_a_bounded_part_of_a_long_string() {
    let long = "x".repeat(10_000);
    let started = std::time::Instant::now();
    let folded = fold_for(&long, Variant::Compact, false);
    assert!(started.elapsed() < std::time::Duration::from_millis(20));
    assert_eq!(folded.shown.chars().count(), COMPACT_CHARS);
    assert_eq!(folded.hidden_chars, 10_000 - COMPACT_CHARS);
    let lines = "a\nb\nc\nd\ne\nf";
    assert_eq!(fold_for(lines, Variant::Compact, false).shown, "a");
    assert_eq!(
        fold_for(lines, Variant::Expanded, false).shown,
        "a\nb\nc\nd"
    );
    assert_eq!(fold_for(lines, Variant::Expanded, true).shown, lines);
    let huge = "y".repeat(SHOW_ALL_CHARS * 3);
    assert_eq!(
        fold_for(&huge, Variant::Expanded, true).shown.len(),
        SHOW_ALL_CHARS
    );
}

/// A window with one link, and a record of what the app opened.
fn link_window(
    cx: &mut TestAppContext,
) -> (
    Rc<RefCell<Vec<String>>>,
    &mut VisualTestContext,
    Entity<LinkOnly>,
) {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let record = opened.clone();
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        cx.set_global(LinkOpener(Rc::new(move |url, _| {
            record.borrow_mut().push(url.to_owned())
        })));
    });
    let (view, cx) = cx.add_window_view(|_, _| LinkOnly);
    cx.run_until_parked();
    (opened, cx, view)
}

struct LinkOnly;

impl Render for LinkOnly {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().w(gpui::px(400.)).child(ValueView::new(
            "link-sample",
            Value::String("https://relatedb.ai".into()),
        ))
    }
}

fn click_link(cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds("value-link").expect("the link is drawn");
    cx.simulate_click(bounds.center(), Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn a_link_opens_only_after_a_click_and_a_yes(cx: &mut TestAppContext) {
    let (opened, cx, _view) = link_window(cx);
    // Drawing the link opens nothing.
    assert!(opened.borrow().is_empty());
    assert!(!cx.has_pending_prompt());

    click_link(cx);
    assert!(cx.has_pending_prompt(), "the first click asks");
    assert!(
        opened.borrow().is_empty(),
        "nothing opens before the answer"
    );
    cx.simulate_prompt_answer("Open");
    cx.run_until_parked();
    assert_eq!(*opened.borrow(), ["https://relatedb.ai"]);

    // Allowed for the rest of the run: the next click opens without asking.
    click_link(cx);
    assert!(!cx.has_pending_prompt());
    assert_eq!(opened.borrow().len(), 2);
}

#[gpui::test]
fn cancel_opens_nothing_and_asks_again(cx: &mut TestAppContext) {
    let (opened, cx, _view) = link_window(cx);
    click_link(cx);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(opened.borrow().is_empty());
    click_link(cx);
    assert!(cx.has_pending_prompt(), "a cancelled run asks again");
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(opened.borrow().is_empty());
}

#[gpui::test]
fn text_that_is_not_a_web_address_is_never_opened(cx: &mut TestAppContext) {
    let (opened, cx, _view) = link_window(cx);
    cx.update(|window, cx| {
        request_open("javascript:alert(1)".into(), window, cx);
        request_open("file:///etc/hosts".into(), window, cx);
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());
    assert!(opened.borrow().is_empty());
}

fn sample(name: &str) -> Value {
    samples()
        .into_iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v)
        .unwrap_or_else(|| panic!("a {name} sample"))
}

#[gpui::test]
fn without_a_device_zone_dates_and_times_read_as_stored(cx: &mut TestAppContext) {
    let zone = cx.update(|cx| crate::device_zone::zone(cx));
    assert_eq!(zone, None, "tests never read the device's zone");
    assert_eq!(
        temporal_texts(&sample("DATETIME"), zone),
        Some((
            "11 Dec 2026, 14:03 +00:00 Europe/Lisbon".to_owned(),
            "2026-12-11T14:03:00Z[Europe/Lisbon]".to_owned(),
        ))
    );
    assert_eq!(
        temporal_texts(&sample("LOCAL_DATETIME"), zone).map(|t| t.0),
        Some("11 Dec 2026, 14:03".to_owned())
    );
    assert_eq!(temporal_texts(&sample("DURATION"), zone), None);
    assert_eq!(temporal_texts(&sample("STRING"), zone), None);
}

#[gpui::test]
fn a_zoned_datetime_reads_on_the_device_clock_with_the_stored_value_on_hover(
    cx: &mut TestAppContext,
) {
    use relatitor_core::result::Tz;
    let zone = cx.update(|cx| {
        cx.set_global(crate::device_zone::DeviceZone(Some(Tz::Asia__Tokyo)));
        crate::device_zone::zone(cx)
    });
    assert_eq!(zone, Some(Tz::Asia__Tokyo));
    // 14:03 in Lisbon in December is 23:03 in Tokyo; the hover text and the
    // muted line keep the stored value.
    assert_eq!(
        temporal_texts(&sample("DATETIME"), zone),
        Some((
            "11 Dec 2026, 23:03 +09:00".to_owned(),
            "2026-12-11T14:03:00Z[Europe/Lisbon]".to_owned(),
        ))
    );
    // Values without a zone are not moved.
    for name in ["LOCAL_DATETIME", "DATE", "TIME", "LOCAL_TIME"] {
        assert_eq!(
            temporal_texts(&sample(name), zone),
            temporal_texts(&sample(name), None),
            "{name} reads as stored"
        );
    }
    // Every sample still draws, in both themes, with a device zone.
    for choice in [ThemeChoice::Dark, ThemeChoice::Light] {
        cx.update(|cx| {
            theme::init_for_tests(choice, cx);
            crate::ui::init(cx);
        });
        let (_view, cx) = cx.add_window_view(|_, _| AllSamples);
        cx.run_until_parked();
    }
}
