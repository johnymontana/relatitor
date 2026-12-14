//! Reconcile the Map lens's places read for a filter and snapshot.

use std::rc::Rc;
use std::time::SystemTime;

use gpui::Context;
use relatitor_core::explore::filter::{Filter, PlaceWeight};
use relatitor_core::explore::frame::filter_error_words;
use relatitor_core::explore::map::{MAP_POINT_LIMIT, MapStatements, fit_box, load_points};
use relatitor_core::session::SessionError;
use relatitor_core::shell::DatabaseId;

use super::{MapLens, PlacesRead, Presentation, draw, target};
use crate::query_runner::RunState;
use crate::shell::Shell;
use crate::shell::tabs::profile_run_options;

/// The snapshot and statements that own a load. A compile error replaces
/// the previous request just as a different set of statements does.
pub(super) type Request = (MapStatements, SystemTime);

fn request(
    filter: &Filter,
    property: &str,
    weight: &PlaceWeight,
    snapshot: SystemTime,
) -> Result<Request, String> {
    MapStatements::new(filter, property, weight, MAP_POINT_LIMIT)
        .map(|statements| (statements, snapshot))
        .map_err(|err| filter_error_words(&err))
}

pub(super) fn start(
    shell: &mut Shell,
    id: DatabaseId,
    filter: &Filter,
    property: &str,
    cx: &mut Context<Shell>,
) {
    let defaults = shell.default_guardrails();
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let Some(lens) = shell.explore.get_mut(id).map(|tab| &mut tab.map) else {
        return;
    };
    let wanted = request(
        filter,
        property,
        &lens.state.weight,
        session.snapshot_time(),
    );
    if lens.load.as_ref() == Some(&wanted) {
        return;
    }
    // Cancellation is cooperative. Remove ownership before asking the old
    // runner to stop, even if the new filter cannot be compiled.
    lens.load = None;
    let busy = lens.runner.read(cx).is_busy();
    if busy {
        lens.runner.update(cx, |r, cx| r.stop(cx));
    }
    match &wanted {
        Err(why) => {
            lens.publish(Presentation::Failed(why.clone()), cx);
        }
        Ok((statements, _)) => {
            // Publish the replacement even while the previous read stops.
            // The next frame starts it once the runner is free.
            lens.publish(lens.presentation.loading(&statements.places), cx);
            if busy {
                return;
            }
            let options = profile_run_options(&defaults);
            if lens
                .runner
                .update(cx, |r, cx| {
                    r.start(cx, || load_points(session, statements.clone(), options))
                })
                .is_err()
            {
                return;
            }
        }
    }
    lens.load = Some(wanted);
}

fn current(shell: &Shell, id: DatabaseId) -> Option<Result<Request, String>> {
    let (filter, property) = target(shell, id)?;
    let snapshot = shell.route.workspace().get(id)?.session()?.snapshot_time();
    let weight = &shell.explore.get(id)?.map.state.weight;
    Some(request(&filter, &property, weight, snapshot))
}

pub(super) fn settled(shell: &Shell, id: DatabaseId) -> bool {
    shell.explore.get(id).is_some_and(|tab| {
        let lens = &tab.map;
        !lens.is_loading() && lens.load.is_some() && lens.load == current(shell, id)
    })
}

/// Recheck the target here too. A filter or snapshot change can precede
/// the deferred preparation of the next frame.
pub(super) fn done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let current = current(shell, id);
    let Some(lens) = shell.map_lens_mut(id) else {
        return;
    };
    let (state, result) = lens
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    cx.notify();
    let Some(Ok((sent, _))) = &lens.load else {
        return;
    };
    if current != lens.load {
        lens.load = None;
        return;
    }
    let presentation = match (state, result) {
        (RunState::Finished { took }, Some(points)) => Presentation::Ready(Rc::new(PlacesRead {
            source: Rc::new(sent.places.clone()),
            points,
            took,
        })),
        (RunState::Failed(err), _) => Presentation::Failed(failure_words(&err)),
        (RunState::TimedOut { limit }, _) => {
            Presentation::Failed(failure_words(&SessionError::TimedOut { limit }))
        }
        _ => {
            lens.load = None;
            return;
        }
    };
    lens.publish(presentation, cx);
    draw(shell, id, cx);
}

impl MapLens {
    fn publish(&mut self, presentation: Presentation, cx: &mut Context<Shell>) {
        let same_read =
            self.presentation.retained().map(Rc::as_ptr) == presentation.retained().map(Rc::as_ptr);
        if same_read && self.presentation == presentation {
            return;
        }
        self.presentation = presentation;
        cx.notify();
        // A refresh can change the status without changing the dots.
        if same_read {
            return;
        }

        // Keep the view while drawing an area. Fit only a new set of places.
        let fit = fit_box(self.places());
        let mut refit = false;
        if let Presentation::Ready(read) = &self.presentation
            && self.fitted.as_ref() != Some(&read.source)
        {
            self.fitted = Some(read.source.clone());
            refit = true;
        }
        self.generation += 1;
        self.hovered = None;
        self.view.update(cx, |map, cx| {
            map.set_fit_box(fit);
            if let Some(fit) = fit.filter(|_| refit) {
                map.fit(fit, cx);
            }
        });
    }
}

fn failure_words(err: &SessionError) -> String {
    format!("The places were not read: {err}")
}
