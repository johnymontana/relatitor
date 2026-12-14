//! Reconcile the Map lens's places read for a filter and snapshot.

use std::rc::Rc;
use std::time::SystemTime;

use gpui::Context;
use relatitor_core::basemap::regions::Level;
use relatitor_core::explore::filter::{Filter, PlaceWeight};
use relatitor_core::explore::frame::filter_error_words;
use relatitor_core::explore::map::{MapStatements, load_with_regions};
use relatitor_core::session::RunOptions;
use relatitor_core::session::SessionError;
use relatitor_core::shell::DatabaseId;

use super::{MapLens, PlacesRead, Presentation, draw, target};
use crate::query_runner::RunState;
use crate::shell::Shell;

/// The snapshot and statements that own a load. A compile error replaces
/// the previous request just as a different set of statements does.
pub(super) type Request = (MapStatements, SystemTime);

/// Starting waits for a free runner. Only Running owns a completion.
/// A compilation error settles immediately without owning a runner.
pub(super) enum PlacesLoad {
    Starting {
        previous: Option<Rc<PlacesRead>>,
    },
    Running {
        request: Rc<Request>,
        previous: Option<Rc<PlacesRead>>,
    },
    Settled {
        request: Rc<Request>,
        outcome: Result<Rc<PlacesRead>, String>,
    },
    Invalid(String),
}

impl PlacesLoad {
    pub(super) fn ready(&self) -> Option<&Rc<PlacesRead>> {
        match self {
            Self::Settled {
                outcome: Ok(read), ..
            } => Some(read),
            _ => None,
        }
    }

    pub(super) fn retained(&self) -> Option<&Rc<PlacesRead>> {
        match self {
            Self::Starting { previous } | Self::Running { previous, .. } => previous.as_ref(),
            _ => self.ready(),
        }
    }

    fn previous_for(&self, request: &Request) -> Option<Rc<PlacesRead>> {
        self.retained()
            .filter(|read| read.source.as_ref() == &request.0.places)
            .cloned()
    }

    pub(super) fn presentation(&self) -> Presentation {
        match self {
            Self::Starting { previous } | Self::Running { previous, .. } => Presentation::Loading {
                previous: previous.clone(),
            },
            Self::Settled {
                outcome: Ok(read), ..
            } => Presentation::Ready(read.clone()),
            Self::Settled {
                outcome: Err(why), ..
            }
            | Self::Invalid(why) => Presentation::Failed(why.clone()),
        }
    }

    fn settled_for(&self, wanted: &Result<Request, String>) -> bool {
        match (self, wanted) {
            (Self::Invalid(why), Err(error)) => why == error,
            (Self::Settled { request, .. }, Ok(key)) => request.as_ref() == key,
            _ => false,
        }
    }
}

fn request(
    filter: &Filter,
    property: &str,
    weight: &PlaceWeight,
    snapshot: SystemTime,
    shade: Option<Level>,
) -> Result<Request, String> {
    MapStatements::for_lens(filter, property, weight, shade)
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
        lens.shade,
    );
    if lens.load.settled_for(&wanted) {
        return;
    }
    if let PlacesLoad::Running { request, .. } = &lens.load {
        if wanted.as_ref().ok() == Some(request.as_ref()) {
            return;
        }
        lens.runner.update(cx, |r, cx| r.stop(cx));
    }
    let request = match wanted {
        Err(why) => {
            lens.publish(PlacesLoad::Invalid(why), cx);
            return;
        }
        Ok(request) => request,
    };
    let previous = lens.load.previous_for(&request);
    let options = RunOptions::for_profile(&defaults);
    let started = lens.runner.update(cx, |r, cx| {
        r.start(cx, || {
            load_with_regions(
                session,
                request.0.clone(),
                options,
                crate::ui::map::tiers::regions,
            )
        })
    });
    // Cancellation is cooperative. While an obsolete read finishes, keep
    // compatible dots but discard ownership of that read's completion.
    let next = match started {
        Ok(()) => PlacesLoad::Running {
            request: Rc::new(request),
            previous,
        },
        Err(_) => PlacesLoad::Starting { previous },
    };
    lens.publish(next, cx);
}

fn current(shell: &Shell, id: DatabaseId) -> Option<Result<Request, String>> {
    let (filter, property) = target(shell, id)?;
    let snapshot = shell.route.workspace().get(id)?.session()?.snapshot_time();
    let weight = &shell.explore.get(id)?.map.state.weight;
    Some(request(
        &filter,
        &property,
        weight,
        snapshot,
        shell.explore.get(id)?.map.shade,
    ))
}

pub(super) fn settled(shell: &Shell, id: DatabaseId) -> bool {
    current(shell, id).is_some_and(|wanted| {
        shell
            .explore
            .get(id)
            .is_some_and(|tab| tab.map.load.settled_for(&wanted))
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
    let PlacesLoad::Running { request, previous } = &lens.load else {
        return;
    };
    let wanted = current.as_ref().and_then(|key| key.as_ref().ok());
    if wanted != Some(request.as_ref()) {
        let previous = wanted.and_then(|key| lens.load.previous_for(key));
        lens.publish(PlacesLoad::Starting { previous }, cx);
        draw(shell, id, cx);
        return;
    }
    let outcome = match (state, result) {
        (RunState::Finished { took }, Some(points)) => Ok(Rc::new(PlacesRead {
            source: Rc::new(request.0.places.clone()),
            points,
            took,
        })),
        (RunState::Failed(err), _) => Err(failure_words(&err)),
        (RunState::TimedOut { limit }, _) => Err(failure_words(&SessionError::TimedOut { limit })),
        _ => {
            lens.publish(
                PlacesLoad::Starting {
                    previous: previous.clone(),
                },
                cx,
            );
            return;
        }
    };
    lens.publish(
        PlacesLoad::Settled {
            request: request.clone(),
            outcome,
        },
        cx,
    );
    draw(shell, id, cx);
}

impl MapLens {
    fn publish(&mut self, next: PlacesLoad, cx: &mut Context<Shell>) {
        let before = self.load.presentation();
        self.load = next;
        let after = self.load.presentation();
        if before == after {
            return;
        }
        cx.notify();
        if before.same_dots(&after) {
            return;
        }

        // Keep the view while drawing an area. Fit only a new set of places.
        // Keep the dot positions reachable when a match is turned off.
        // Also fit the main part of each outline so a lone country is visible.
        let points = self.places().iter().map(|place| place.at);
        let corners = self
            .load
            .retained()
            .into_iter()
            .flat_map(|r| r.points.matches.iter())
            .filter(|(id, _)| !self.matches.off.contains(*id))
            .flat_map(|(_, hit)| hit.corners);
        let fit = relatitor_core::basemap::projection::GeoBox::around(points.chain(corners));
        let camera = match self.load.ready() {
            Some(read) if self.fitted.as_ref() != Some(&read.source) => {
                self.fitted = Some(read.source.clone());
                fit
            }
            _ => None,
        };
        self.generation += 1;
        self.hovered = None;
        self.view.update(cx, |map, cx| {
            map.set_fit_box(fit);
            if let Some(fit) = camera {
                map.fit(fit, cx);
            }
        });
    }
}

fn failure_words(err: &SessionError) -> String {
    format!("The places were not read: {err}")
}
