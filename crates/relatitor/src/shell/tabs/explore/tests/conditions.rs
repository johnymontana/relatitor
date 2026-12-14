//! Add control, property choices and condition chips.

use super::*;

/// The Explore filter and the popover open, for the Add control's tests.
fn filter_of(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) -> Option<Filter> {
    shell.read_with(cx, |s, _| s.explore_frame(id).unwrap().filter().cloned())
}

fn popover_of(
    shell: &Entity<Shell>,
    id: DatabaseId,
    cx: &mut VisualTestContext,
) -> Option<ExplorePopover> {
    shell.read_with(cx, |s, _| s.explore.get(id).and_then(|t| t.popover))
}

/// Types `text` into the Add control's field.
fn type_condition(shell: &Entity<Shell>, id: DatabaseId, text: &str, cx: &mut VisualTestContext) {
    let input = shell.read_with(cx, |s, _| s.explore.get(id).unwrap().add.input.clone());
    input.update(cx, |i, cx| i.set_text(text, cx));
    cx.run_until_parked();
}

/// Show Cypher shows exactly what the compiler makes of the frame's filter
/// for the lens showing.
fn assert_show_cypher_matches(shell: &Entity<Shell>, id: DatabaseId, cx: &mut VisualTestContext) {
    let (filter, lens) = shell.read_with(cx, |s, _| {
        let frame = s.explore_frame(id).unwrap();
        (frame.filter().cloned().unwrap(), frame.lens)
    });
    let expected = compile(&filter, &lens_output(lens)).unwrap();
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .expect("a label is chosen")
        .expect("it compiles");
    assert_eq!(shown.statement, expected.statement);
    assert_eq!(shown.params, expected.params);
    cx.run_until_parked();
    assert!(drawn("explore-cypher-statement", cx));
    shell.update(cx, |s, cx| s.close_explore_popover(id, cx));
    cx.run_until_parked();
}

fn text_condition_through_the_ui(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(choice, None, cx);
    let id = open_explore(&shell, &path, cx);
    // Before a label, Add is disabled.
    assert!(drawn("explore-add-condition-disabled", cx));
    click("explore-add-condition", cx);
    assert_eq!(popover_of(&shell, id, cx), None);

    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    assert!(!drawn("explore-add-condition-disabled", cx));
    click("explore-add-condition", cx);
    assert_eq!(
        popover_of(&shell, id, cx),
        Some(ExplorePopover::AddCondition)
    );
    assert!(drawn("explore-add-menu", cx));
    click("explore-add-text", cx);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::AddText));
    assert!(drawn("explore-add-step", cx));
    // Only strings are listed; the mixed `code` and the integer `year` are
    // not.
    assert!(drawn("explore-add-property-title", cx));
    assert!(!drawn("explore-add-property-code", cx));
    assert!(!drawn("explore-add-property-year", cx));
    click("explore-add-property-title", cx);
    // An empty field adds nothing and says why.
    click("explore-add-submit", cx);
    assert!(drawn("explore-add-error", cx));
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label("Event")));
    type_condition(&shell, id, "2024-0", cx);
    click("explore-add-submit", cx);
    assert_eq!(popover_of(&shell, id, cx), None);
    let filter = filter_of(&shell, id, cx).unwrap();
    assert_eq!(
        filter.text,
        Some(TextMatch {
            text: "2024-0".into(),
            property: Some("title".into()),
            index: None,
        })
    );
    let (chip, remove) = chip_selector(ChipKind::Text);
    assert!(drawn(chip, cx));
    assert_show_cypher_matches(&shell, id, cx);
    // The engine runs it: the six events of January to June 2024.
    settle_lens(&shell, id, cx, "the Graph lens on the text");
    assert_eq!(explore_nodes(&shell, id, cx), 6);
    click(remove, cx);
    assert!(!drawn(chip, cx));
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label("Event")));
}

/// Issue #396: a text condition added through the Add control shows as a
/// chip, Show Cypher matches the compiler, and its × removes it.
#[gpui::test]
fn a_text_condition_adds_a_removable_chip(cx: &mut TestAppContext) {
    text_condition_through_the_ui(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn a_text_condition_adds_a_removable_chip_in_the_light_theme(cx: &mut TestAppContext) {
    text_condition_through_the_ui(ThemeChoice::Light, cx);
}

/// Issue #396: a fulltext index on the label that covers the property is
/// used (provisional).
#[gpui::test]
fn a_text_condition_uses_a_fulltext_index_when_one_covers_the_property(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("vectors") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Item", cx));
    shell
        .update(cx, |s, cx| s.add_explore_text(id, "text", "red", cx))
        .expect("the text match is added");
    cx.run_until_parked();
    let filter = filter_of(&shell, id, cx).unwrap();
    assert_eq!(
        filter.text.as_ref().and_then(|t| t.index.as_deref()),
        Some("item_text")
    );
    let shown = shell
        .update(cx, |s, cx| s.open_show_cypher(id, cx))
        .unwrap()
        .unwrap();
    assert!(
        shown
            .statement
            .starts_with("CALL db.index.fulltext.queryNodes($textIndex, $text)"),
        "{}",
        shown.statement
    );
    assert_show_cypher_matches(&shell, id, cx);
    assert!(drawn(chip_selector(ChipKind::Text).0, cx));
    // The engine runs it: the six red items.
    settle_lens(&shell, id, cx, "the Graph lens on the index");
    assert_eq!(explore_nodes(&shell, id, cx), 6);
}

/// Issue #456: switching properties in the open Equals step changes the
/// example, including back to the plain prompt for a whole number.
fn check_equals_example(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(choice, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    click("explore-add-equals", cx);
    let input = shell.read_with(cx, |s, _| s.explore.get(id).unwrap().add.input.clone());
    for (selector, expected) in [
        ("explore-add-property-year", "Value"),
        ("explore-add-property-on", "2024-05-01"),
        ("explore-add-property-startsAt", "2024-05-01T09:30:00+02:00"),
        ("explore-add-property-year", "Value"),
    ] {
        click(selector, cx);
        assert!(drawn("explore-add-input", cx));
        input.read_with(cx, |i, _| {
            assert!(i.text().is_empty());
            assert_eq!(i.placeholder_text().as_str(), expected, "{selector}");
        });
    }

    // No property click when a new label makes the old choice unavailable.
    click("explore-add-property-on", cx);
    type_condition(&shell, id, "draft", cx);
    shell.update(cx, |s, cx| {
        s.explore_frame_mut(id).unwrap().set_label("Place");
        cx.notify();
    });
    cx.run_until_parked();
    input.read_with(cx, |i, _| {
        assert_eq!(i.text(), "draft");
        assert_eq!(i.placeholder_text().as_str(), "Value");
    });
}

#[gpui::test]
fn equals_example_follows_the_property_in_dark(cx: &mut TestAppContext) {
    check_equals_example(ThemeChoice::Dark, cx);
}

#[gpui::test]
fn equals_example_follows_the_property_in_light(cx: &mut TestAppContext) {
    check_equals_example(ThemeChoice::Light, cx);
}

/// Issue #396: an equals condition, read as the property's kind; a value
/// that does not read shows why and adds nothing.
#[gpui::test]
fn an_equals_condition_adds_a_removable_chip(cx: &mut TestAppContext) {
    use relatitor_core::result::Value;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    click("explore-add-equals", cx);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::AddEquals));
    // Long text is not offered for equality.
    assert!(!drawn("explore-add-property-summary", cx));
    click("explore-add-property-year", cx);
    type_condition(&shell, id, "abc", cx);
    click("explore-add-submit", cx);
    assert!(drawn("explore-add-error", cx));
    let error = shell.read_with(cx, |s, _| {
        s.explore.get(id).unwrap().add.error().map(str::to_owned)
    });
    assert_eq!(error.as_deref(), Some("The value is not a whole number."));
    assert_eq!(filter_of(&shell, id, cx).unwrap().equals, None);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::AddEquals));

    type_condition(&shell, id, "2024", cx);
    click("explore-add-submit", cx);
    assert_eq!(popover_of(&shell, id, cx), None);
    let equals = filter_of(&shell, id, cx).unwrap().equals.unwrap();
    assert_eq!(
        (equals.property.as_str(), equals.value),
        ("year", Value::Integer(2024))
    );
    let (chip, remove) = chip_selector(ChipKind::Equals);
    assert!(drawn(chip, cx));
    assert_show_cypher_matches(&shell, id, cx);
    // The engine runs it: the eight events of 2024.
    settle_lens(&shell, id, cx, "the Graph lens on the year");
    assert_eq!(explore_nodes(&shell, id, cx), 8);
    click(remove, cx);
    assert!(!drawn(chip, cx));
    assert_eq!(filter_of(&shell, id, cx).unwrap().equals, None);
}

/// Issue #396: the Equals step lists the property's commonest values, read
/// by the core's bounded statement; clicking one adds it.
#[gpui::test]
fn the_value_picker_lists_top_values(cx: &mut TestAppContext) {
    use relatitor_core::result::Value;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    click("explore-add-equals", cx);
    click("explore-add-property-year", cx);
    let year_choices = move |s: &Shell| {
        s.explore
            .get(id)
            .and_then(|t| t.add.choices().cloned())
            .and_then(Result::ok)
            .filter(|rows| {
                !rows.is_empty()
                    && rows
                        .iter()
                        .all(|(v, _)| matches!(v, Value::Integer(y) if *y > 2000))
            })
    };
    settle(&shell, cx, "the year choices", move |s, _| {
        year_choices(s).is_some()
    });
    assert_eq!(
        shell.read_with(cx, |s, _| year_choices(s)),
        Some(vec![(Value::Integer(2025), 12), (Value::Integer(2024), 8)])
    );
    assert!(drawn("explore-add-choices", cx));
    click("explore-add-choice-0", cx);
    let equals = filter_of(&shell, id, cx).unwrap().equals.unwrap();
    assert_eq!(
        (equals.property.as_str(), equals.value),
        ("year", Value::Integer(2025))
    );
    assert_eq!(popover_of(&shell, id, cx), None);
    assert!(drawn(chip_selector(ChipKind::Equals).0, cx));
    assert!(shell.read_with(cx, |s, cx| !s.explore.get(id).unwrap().add.is_busy(cx)));
}

/// Issue #396: the Date row opens the date control's own picker.
#[gpui::test]
fn the_date_row_opens_the_date_picker(cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Event", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    assert!(!drawn("explore-add-date-reason", cx));
    click("explore-add-date", cx);
    assert_eq!(popover_of(&shell, id, cx), Some(ExplorePopover::Dates));
    assert!(drawn("explore-dates-popover", cx));
}

/// Issue #396: the Area rows show the Map lens with its Box or Circle tool.
#[gpui::test]
fn the_area_row_shows_the_map_lens_with_the_box_tool(cx: &mut TestAppContext) {
    use crate::ui::map::MapTool;
    let Some((_dir, path, _)) = copy_of("typed") else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Light, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, "Place", cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    assert!(!drawn("explore-add-box-reason", cx));
    // Place has no date property: the Date row says so.
    assert!(drawn("explore-add-date-reason", cx));
    click("explore-add-box", cx);
    assert_eq!(lens_of(&shell, id, cx), Lens::Map);
    assert_eq!(popover_of(&shell, id, cx), None);
    assert_eq!(
        shell.read_with(cx, |s, cx| s.map_tool(id, cx)),
        Some(MapTool::Box)
    );
    click("explore-add-condition", cx);
    assert!(!drawn("explore-add-circle-reason", cx));
    click("explore-add-circle", cx);
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label("Place")));
    assert_eq!(
        shell.read_with(cx, |s, cx| s.map_tool(id, cx)),
        Some(MapTool::Circle)
    );
}

fn disabled_area_rows(fixture: &str, label: &str, cx: &mut TestAppContext) {
    let Some((_dir, path, _)) = copy_of(fixture) else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, None, cx);
    let id = open_explore(&shell, &path, cx);
    shell.update(cx, |s, cx| s.set_explore_label(id, label, cx));
    cx.run_until_parked();
    click("explore-add-condition", cx);
    assert!(drawn("explore-add-box-reason", cx));
    assert!(drawn("explore-add-circle-reason", cx));
    click("explore-add-box", cx);
    click("explore-add-circle", cx);
    assert_eq!(filter_of(&shell, id, cx), Some(Filter::label(label)));
    assert_eq!(lens_of(&shell, id, cx), Lens::Graph);
    assert_eq!(
        popover_of(&shell, id, cx),
        Some(ExplorePopover::AddCondition)
    );
}

/// Issue #396: with no points in the database, Area shows the Map lens's reason.
#[gpui::test]
fn the_area_row_is_disabled_without_points(cx: &mut TestAppContext) {
    disabled_area_rows("basic", "Person", cx);
}

/// Issue #455: Place has points, but the filter is on Event.
#[gpui::test]
fn the_area_rows_are_disabled_without_points_on_the_chosen_label(cx: &mut TestAppContext) {
    disabled_area_rows("typed", "Event", cx);
}
