//! The Explore lenses, filters and date picker.

use super::{NO_DATABASE, Outcome, Shell, until, update};
use gpui::{AsyncWindowContext, WeakEntity};
use relatitor_core::catalog::CatalogState;
use relatitor_core::explore::calendar::PickMode;
use relatitor_core::explore::frame::{Availability, availability_in, filter_error_words};
use relatitor_core::result::Date;
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseTab, StartMapTool};

pub(super) async fn lens(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    lens: Lens,
) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    // A lens is offered or not once the data is checked.
    let checked = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| {
            availability_in(&shell.explore_lenses(id), lens) != Availability::Checking
        })
    })
    .await;
    if !checked {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        if shell.select_lens(id, lens, cx) {
            Ok(())
        } else {
            Err("the data does not support that lens")
        }
    })
}

pub(super) async fn lens_select(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    n: usize,
) -> Outcome {
    // The lens showing reads first.
    let read = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_lens_settled(id, cx))
    })
    .await;
    if !read {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.select_lens_node(id, n, cx)
    })
}

pub(super) async fn filter_label(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    label: &str,
) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    // The label is checked against the catalog.
    let loaded = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| {
            shell.route.workspace().get(id).is_none_or(|db| {
                matches!(
                    db.catalog(),
                    CatalogState::Loaded(_) | CatalogState::Failed { .. }
                )
            })
        })
    })
    .await;
    if !loaded {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let known = shell.route.workspace().get(id).is_some_and(
            |db| matches!(db.catalog(), CatalogState::Loaded(c) if c.label(label).is_some()),
        );
        if !known {
            return Err("the database has no such label");
        }
        shell.set_explore_label(id, label, cx);
        Ok(())
    })
}

pub(super) async fn time_property(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    name: &str,
) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let checked = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_profile_settled(id))
    })
    .await;
    if !checked {
        return Outcome::TimedOut;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.set_time_property_named(id, name, cx)
    })
}

pub(super) async fn time_year(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    year: i32,
) -> Outcome {
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.set_time_year(id, year, cx);
        Ok(())
    });
    if matches!(outcome, Outcome::Done) {
        print_time(this, cx).await
    } else {
        outcome
    }
}

pub(super) async fn time_select(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    from: Date,
    to: Date,
) -> Outcome {
    // The lens settles its property once it has drawn.
    let ready = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| {
            shell
                .time_lens(id)
                .is_some_and(|lens| lens.state.property().is_some())
        })
    })
    .await;
    if !ready {
        return Outcome::Skipped("the Time lens shows no date property");
    }
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.time_select_days(id, from, to, cx)
    });
    if matches!(outcome, Outcome::Done) {
        print_time(this, cx).await
    } else {
        outcome
    }
}

pub(super) async fn show_cypher(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let mut words = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        words = Some(match shell.open_show_cypher(id, cx) {
            None => "no label is chosen".to_owned(),
            Some(Ok(compiled)) => format!(
                "{} ({} parameters)",
                compiled.statement.lines().next().unwrap_or_default(),
                compiled.params.len()
            ),
            Some(Err(err)) => filter_error_words(&err),
        });
        Ok(())
    });
    if let Some(words) = words {
        eprintln!("relatitor: start: show cypher: {words}");
    }
    outcome
}

pub(super) async fn map_property(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    label: &str,
    property: &str,
) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let checked = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_profile_settled(id))
    })
    .await;
    if !checked {
        return Outcome::TimedOut;
    }
    let chosen = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        if !shell.select_lens(id, relatitor_core::settings::Lens::Map, cx) {
            return Err("the data does not support the Map lens");
        }
        shell.set_map_property(id, label, property, cx)
    });
    if !matches!(chosen, Outcome::Done) {
        return chosen;
    }
    map_settled(this, cx).await
}

pub(super) async fn map_select(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    at: usize,
) -> Outcome {
    let settled = map_settled(this, cx).await;
    if !matches!(settled, Outcome::Done) {
        return settled;
    }
    let mut words = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let place = shell
            .map_places(id)
            .into_iter()
            .nth(at)
            .ok_or("the Map lens has fewer places")?;
        shell.select_map_place(id, place.id, cx);
        words = Some(place.caption);
        Ok(())
    });
    if let Some(words) = words {
        eprintln!("relatitor: start: map: selected {words}");
    }
    outcome
}

pub(super) async fn time_gap(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    // The months come after the years and the days of the year shown.
    let read = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| {
            shell.time_gaps(id).is_some()
                || shell
                    .time_lens(id)
                    .is_none_or(|lens| lens.state.failure().is_some())
        })
    })
    .await;
    if !read {
        return Outcome::TimedOut;
    }
    let mut words = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        if shell.time_gaps(id).is_none() {
            return Err("the Time lens has not read its months");
        }
        words = Some(
            shell
                .time_show_gap(id, cx)
                .map_or_else(|| "no gap".to_owned(), |w| format!("gap: {w}")),
        );
        Ok(())
    });
    if let Some(words) = words {
        eprintln!("relatitor: start: time: {words}");
    }
    outcome
}

pub(super) async fn date_picker(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let checked = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_profile_settled(id))
    })
    .await;
    if !checked {
        return Outcome::TimedOut;
    }
    let mut why = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        if let Err(reason) = shell.open_explore_dates(id, cx) {
            why = Some(reason);
        }
        Ok(())
    });
    match why {
        Some(why) => {
            eprintln!("relatitor: start: dates: the date control is disabled: {why}");
            Outcome::Skipped("the date control is disabled")
        }
        None => outcome,
    }
}

pub(super) async fn date_pick(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    mode: PickMode,
    from: Date,
    to: Date,
) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let checked = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_profile_settled(id))
    })
    .await;
    if !checked {
        return Outcome::TimedOut;
    }
    let mut why = None;
    let outcome = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        if let Err(reason) = shell.date_pick(id, mode, from, to, cx) {
            why = Some(reason);
        }
        Ok(())
    });
    if let Some(why) = why {
        eprintln!("relatitor: start: dates: nothing was chosen: {why}");
        return Outcome::Skipped("the date picker could not choose");
    }
    if !matches!(outcome, Outcome::Done) {
        return outcome;
    }
    if let Ok(words) = this.read_with(cx, |shell, _| {
        shell
            .open_showing()
            .and_then(|id| shell.explore_dates_words(id))
    }) {
        eprintln!(
            "relatitor: start: dates: {}",
            words.unwrap_or_else(|| "no range is set".to_owned())
        );
    }
    Outcome::Done
}

pub(super) async fn map_tool(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    tool: StartMapTool,
) -> Outcome {
    let tool = match tool {
        StartMapTool::Select => crate::ui::map::MapTool::Select,
        StartMapTool::Box => crate::ui::map::MapTool::Box,
        StartMapTool::Circle => crate::ui::map::MapTool::Circle,
    };
    let settled = map_settled(this, cx).await;
    if !matches!(settled, Outcome::Done) {
        return settled;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.set_map_tool(id, tool, cx);
        Ok(())
    })
}

pub(super) async fn map_box(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    west: f64,
    south: f64,
    east: f64,
    north: f64,
) -> Outcome {
    let shape = relatitor_core::explore::area::Shape::Box(
        relatitor_core::basemap::projection::GeoBox::new(west, south, east, north),
    );
    map_area(this, cx, Some(shape)).await
}

pub(super) async fn map_circle(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    longitude: f64,
    latitude: f64,
    metres: f64,
) -> Outcome {
    let shape = relatitor_core::explore::area::Shape::Circle {
        centre: relatitor_core::basemap::projection::LonLat::new(longitude, latitude),
        metres,
    };
    map_area(this, cx, Some(shape)).await
}

pub(super) async fn map_lines(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    at: usize,
) -> Outcome {
    let settled = map_settled(this, cx).await;
    if !matches!(settled, Outcome::Done) {
        return settled;
    }
    let read = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.map_line_paths_read(id))
    })
    .await;
    if !read {
        return Outcome::TimedOut;
    }
    let chosen = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.choose_map_lines(id, at, cx).map(|_| ())
    });
    if !matches!(chosen, Outcome::Done) {
        return chosen;
    }
    let drawn = until(this, cx, |shell, _, cx| {
        shell
            .open_showing()
            .is_none_or(|id| shell.map_lines_settled(id, cx))
    })
    .await;
    if !drawn {
        return Outcome::TimedOut;
    }
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell
            .open_showing()
            .and_then(|id| shell.map_lines_summary(id))
    }) {
        eprintln!("relatitor: start: map: lines: {words}");
    }
    Outcome::Done
}

pub(super) async fn explore_add_menu(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
) -> Outcome {
    let checked = explore_checked(this, cx).await;
    if !matches!(checked, Outcome::Done) {
        return checked;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        shell.open_add_condition(id, cx)
    })
}

pub(super) async fn explore_add(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    equals: bool,
    property: &str,
    value: &str,
) -> Outcome {
    let checked = explore_checked(this, cx).await;
    if !matches!(checked, Outcome::Done) {
        return checked;
    }
    update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        let added = if equals {
            shell.add_explore_equals(id, property, value, cx)
        } else {
            shell.add_explore_text(id, property, value, cx)
        };
        added.map_err(|why| {
            eprintln!("relatitor: start: explore-add: not added: {why}");
            "the condition was not added"
        })
    })
}

/// Shows the Explore tab and waits until its type profile has been read.
async fn explore_checked(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let shown = show_explore(this, cx).await;
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    let checked = until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore_profile_settled(id))
    })
    .await;
    if checked {
        Outcome::Done
    } else {
        Outcome::TimedOut
    }
}

/// The words `map-box`, `map-circle` and `map-clear-area`: once the Map lens
/// has read its places, sets the area as a finished drag does (or clears it,
/// as Clear area does), waits for the places of the new filter and prints
/// `relatitor: start: map: area: <n> places, <ms> ms`.
pub(super) async fn map_area(
    this: &WeakEntity<Shell>,
    cx: &mut AsyncWindowContext,
    shape: Option<relatitor_core::explore::area::Shape>,
) -> Outcome {
    let settled = map_settled(this, cx).await;
    if !matches!(settled, Outcome::Done) {
        return settled;
    }
    let set = update(this, cx, |shell, _, cx| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        match shape {
            Some(shape) => shell.map_area_changed(id, shape, cx),
            None => {
                shell.clear_map_area(id, cx);
                Ok(())
            }
        }
    });
    if !matches!(set, Outcome::Done) {
        return set;
    }
    let read = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| shell.map_settled(id))
    })
    .await;
    if !read {
        return Outcome::TimedOut;
    }
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell
            .open_showing()
            .and_then(|id| shell.map_area_summary(id))
    }) {
        eprintln!("relatitor: start: map: area: {words}");
    }
    Outcome::Done
}

/// Waits until the Map lens of the database showing has read its places,
/// then prints what its bar says.
async fn map_settled(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let showing = update(this, cx, |shell, _, _| {
        let id = shell.open_showing().ok_or(NO_DATABASE)?;
        match shell.explore_frame(id).map(|f| f.lens) {
            Some(relatitor_core::settings::Lens::Map) => Ok(()),
            _ => Err("the Map lens is not showing"),
        }
    });
    if !matches!(showing, Outcome::Done) {
        return showing;
    }
    let settled = until(this, cx, |shell, _, _| {
        shell.open_showing().is_none_or(|id| shell.map_settled(id))
    })
    .await;
    if !settled {
        return Outcome::TimedOut;
    }
    if let Ok(Some(words)) = this.read_with(cx, |shell, _| {
        shell.open_showing().and_then(|id| shell.map_summary(id))
    }) {
        eprintln!("relatitor: start: map: {words}");
    }
    Outcome::Done
}

/// Shows the Explore tab of the database showing, and waits until it has
/// drawn once, so its state is there.
async fn show_explore(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let shown = update(this, cx, |shell, _, cx| {
        shell.open_showing().ok_or(NO_DATABASE)?;
        shell.route.select_tab(DatabaseTab::Explore);
        cx.notify();
        Ok(())
    });
    if !matches!(shown, Outcome::Done) {
        return shown;
    }
    until(this, cx, |shell, _, _| {
        shell
            .open_showing()
            .is_none_or(|id| shell.explore.get(id).is_some())
    })
    .await
    .into()
}

/// Waits for the Time lens's counts and prints what it shows.
async fn print_time(this: &WeakEntity<Shell>, cx: &mut AsyncWindowContext) -> Outcome {
    let mut words = None;
    let read = until(this, cx, |shell, _, _| {
        let Some(id) = shell.open_showing() else {
            return true;
        };
        words = shell.time_status_words(id);
        words.is_some()
    })
    .await;
    if let Some(words) = words {
        eprintln!("relatitor: start: time: {words}");
    }
    read.into()
}
