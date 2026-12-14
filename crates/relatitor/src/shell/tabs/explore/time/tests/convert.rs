//! The #74 preview uses the full property and the existing stage.
use super::*;
use relatitor_core::edit::Change;

fn click(name: &str, cx: &mut VisualTestContext) {
    let at = bounds(cx, name.into()).center();
    cx.simulate_click(at, Modifiers::none());
    cx.run_until_parked();
}

fn preview(cx: &mut VisualTestContext) {
    let start = Instant::now();
    while !drawn(cx, "convert-summary".into()) {
        assert!(drawn(cx, "convert-preview".into()), "the preview opens");
        assert!(!drawn(cx, "convert-error".into()), "the preview reads");
        assert!(start.elapsed() < PATIENCE, "the preview completes");
        cx.executor().advance_clock(POLL_INTERVAL);
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(drawn(cx, "convert-samples".into()));
}

fn flow(choice: ThemeChoice, cx: &mut TestAppContext) {
    let Some((_dir, path)) = fixture_copy("lens") else {
        return;
    };
    let (shell, cx) = open_shell(choice, cx);
    let id = open_explore_on(&shell, &path, "Record", cx);
    shell.update(cx, |s, cx| s.toggle_edit(cx));
    settle(&shell, cx, "the editor and profile", |s, _| {
        s.edits.stage(id).is_some() && s.explore_profile_settled(id)
    });
    shell.update(cx, |s, cx| {
        s.set_explore_label(id, "Record", cx);
        assert!(s.select_lens(id, Lens::Time, cx));
    });
    settle(&shell, cx, "the Time lens", |s, _| {
        s.time_lens(id)
            .is_some_and(|l| l.state.property().is_some())
    });
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Record.noted", cx).unwrap()
    });
    settle(&shell, cx, "the text dates", |s, cx| {
        s.time_lens(id)
            .is_some_and(|l| !l.is_busy(cx) && l.state.inferred().is_some())
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    click("explore-time-convert", cx);
    preview(cx);
    assert!(drawn(cx, "convert-unparsed".into()));
    assert!(drawn(cx, "convert-key".into()));
    click("convert-close", cx);
    assert!(shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().is_empty()));
    click("explore-time-convert", cx);
    preview(cx);
    click("convert-destination-1", cx);
    assert!(!drawn(cx, "convert-key".into()));
    click("convert-stage", cx);
    assert!(!drawn(cx, "convert-preview".into()));
    shell.read_with(cx, |s, _| {
        let stage = s.edits.stage(id).unwrap();
        assert_eq!(stage.len(), 18);
        assert!(stage.group(0).is_some());
        assert!(
            stage.changes().all(
                |c| matches!(c,Change::SetProperty{key,value:Value::Date(_),..} if key=="noted")
            )
        );
    });
    shell.update(cx, |s, cx| {
        s.set_time_property_named(id, "Record.year", cx).unwrap()
    });
    cx.run_until_parked();
    click("explore-time-convert", cx);
    preview(cx);
    assert!(!drawn(cx, "convert-unparsed".into()));
    click("convert-stage", cx);
    shell.read_with(cx,|s,_|{
        let stage=s.edits.stage(id).unwrap();
        assert_eq!(stage.len(),42);
        assert_ne!(stage.group(0),stage.group(18));
        assert!(stage.changes().skip(18).all(|c|matches!(c,Change::SetProperty{key,value:Value::Date(Date{month:1,day:1,..}),..} if key=="yearDate")));
    });
}

#[gpui::test]
fn convert_from_time_in_dark(cx: &mut TestAppContext) {
    flow(ThemeChoice::Dark, cx);
}
#[gpui::test]
fn convert_from_time_in_light(cx: &mut TestAppContext) {
    flow(ThemeChoice::Light, cx);
}

#[gpui::test]
fn convert_from_profiled_schema_row(cx: &mut TestAppContext) {
    let Some((_dir, path)) = typed_copy() else {
        return;
    };
    let (shell, cx) = open_shell(ThemeChoice::Dark, cx);
    let id = open_explore_on(&shell, &path, "Event", cx);
    shell.update(cx, |s, cx| {
        s.select_tab(DatabaseTab::Schema, cx);
        s.toggle_edit(cx);
    });
    settle(&shell, cx, "the editor and schema", |s, _| {
        s.edits.stage(id).is_some() && s.schema_rows_listed(id)
    });
    let row = shell.update(cx, |s, cx| {
        s.start_schema_profile(id, "Event", "reported", cx).unwrap()
    });
    settle(&shell, cx, "a text date profile", |s, _| {
        s.schema_profile_ended(id)
    });
    shell.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    click(&format!("schema-convert-{row}"), cx);
    preview(cx);
    click("convert-stage", cx);
    assert_eq!(
        shell.read_with(cx, |s, _| s.edits.stage(id).unwrap().len()),
        20
    );
}
