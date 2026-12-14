//! The Explore tab's state for each open database, and how its type profile
//! is read.
//!
//! The frame itself (the lens showing and the shared filter) is in the core,
//! on `OpenDatabase::explore`; this keeps only what the view needs besides:
//! the runner that reads the profile, the store state last checked, which
//! popover is open, the Graph and Table lenses' reads and what they show
//! (issue #337), and the focus handle the tab's actions are reached from.
//!
//! The profile is read once per [`ProfileKey`]: the session's snapshot time
//! and kind, and the store's checkpoint. The checkpoint is read from the
//! store's metadata off the UI thread, when the session changes and at most
//! every [`KEY_RECHECK`] while the tab draws, so a live store that
//! checkpointed is profiled again. The profile runs on the tab's own
//! [`QueryRunner`], with the default guardrails' timeout and the session's
//! own safe mode, so it never reopens a snapshot (ADR-0048).

use std::cell::OnceCell;
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};

use gpui::{AppContext as _, Context, Entity, FocusHandle, Subscription};
use relatitor_core::catalog::CatalogState;
use relatitor_core::engine::{Engine, RelateEngine};
use relatitor_core::explore::frame::{
    Availability, Restore, availability_for, fallback_lens, restore_lens,
};
use relatitor_core::explore::map::{point_properties, resolve_property};
use relatitor_core::explore::{ProfileKey, TypeProfile, profile_types};
use relatitor_core::session::RunOptions;
use relatitor_core::session::{SessionError, SessionKind};
use relatitor_core::settings::Lens;
use relatitor_core::shell::{DatabaseId, PreferencesState};

use super::map;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::Shell;

/// How often, at most, the store's checkpoint is read again while the tab
/// draws.
pub const KEY_RECHECK: Duration = Duration::from_secs(5);

/// The Explore tab of every open database, by id.
#[derive(Default)]
pub struct ExploreTabs {
    by_database: HashMap<DatabaseId, ExploreTab>,
}

impl ExploreTabs {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&ExploreTab> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut ExploreTab> {
        self.by_database.get_mut(&id)
    }

    /// Forgets the Explore tab of `id`. Dropping its runner cancels a profile
    /// that is still running.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }
}

/// Which popover of the filter bar is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorePopover {
    Label,
    Cypher,
    /// The date control's picker (issue #44).
    Dates,
    /// The Add control's menu: Text, Equals, Date and Area (issue #396).
    AddCondition,
    /// The Add control's Text step.
    AddText,
    /// The Add control's Equals step.
    AddEquals,
}

/// One database's Explore tab.
pub struct ExploreTab {
    pub(super) runner: Entity<QueryRunner<TypeProfile>>,
    /// The key the running profile is for.
    pub(super) profiling_for: Option<ProfileKey>,
    /// The store state as last checked; `None` before the first check.
    pub(super) key: Option<ProfileKey>,
    /// The session the key was checked for: its snapshot time and kind.
    checked_for: Option<(SystemTime, SessionKind)>,
    checked_at: Option<Instant>,
    /// A checkpoint read is in flight.
    checking: bool,
    /// The Time lens: its property, year, grain and counts.
    pub(super) time: super::time::TimeLens,
    /// The saved lens has been shown, or passed over as not offered.
    pub(super) restored: bool,
    /// Point choices shared by Map, Time and the date picker, once per profile.
    points: OnceCell<Vec<(String, String)>>,
    pub(super) map: map::MapLens,
    pub(super) reader: super::reader::Reader,
    pub(super) vectors: super::vectors::Vectors,
    pub(super) popover: Option<ExplorePopover>,
    /// The Graph lens: its sample and the read that fills it (issue #337).
    pub(super) graph: super::graph::GraphLens,
    /// The Table lens: its page and the read that fills it (issue #337).
    pub(super) table: super::table::TableLens,
    pub(super) focus: FocusHandle,
    /// The date pickers: the filter bar's popover and the Time lens's panel
    /// (issue #44).
    pub(super) dates: super::dates::DatesPopover,
    /// The filter bar's Add control: its field, the property picked and the
    /// value choices (issue #396).
    pub(super) add: super::conditions::AddCondition,
    _subscriptions: Vec<Subscription>,
}

/// Makes the Explore tab of `id` if it has none.
pub(super) fn ensure(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.explore.get(id).is_some() {
        return;
    }
    let runner = cx.new(|_| QueryRunner::<TypeProfile>::new());
    let subscriptions = vec![
        cx.observe(&runner, |_, _, cx| cx.notify()),
        cx.subscribe(&runner, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                profile_done(shell, id, cx);
            }
        }),
    ];
    shell.explore.by_database.insert(
        id,
        ExploreTab {
            runner,
            profiling_for: None,
            key: None,
            checked_for: None,
            checked_at: None,
            checking: false,
            time: super::time::TimeLens::new(id, cx),
            restored: false,
            points: OnceCell::new(),
            map: map::MapLens::new(id, cx),
            reader: Default::default(),
            vectors: Default::default(),
            popover: None,
            graph: super::graph::GraphLens::new(id, cx),
            table: super::table::TableLens::new(id, cx),
            focus: cx.focus_handle(),
            dates: super::dates::DatesPopover::new(id, cx),
            add: super::conditions::AddCondition::new(id, cx),
            _subscriptions: subscriptions,
        },
    );
}

/// Reads the store's checkpoint again, off the UI thread, when the session
/// changed since the last check or [`KEY_RECHECK`] has passed.
pub(super) fn check_key(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(session) = shell
        .route()
        .workspace()
        .get(id)
        .and_then(|db| db.session())
    else {
        return;
    };
    let now = (session.snapshot_time(), session.kind());
    let location = session.store().location.clone();
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let stale =
        tab.checked_for != Some(now) || tab.checked_at.is_none_or(|at| at.elapsed() >= KEY_RECHECK);
    if tab.checking || !stale {
        return;
    }
    tab.checking = true;
    let reading = cx.background_spawn(async move { RelateEngine.checkpoint(&location) });
    cx.spawn(async move |this, cx| {
        let checkpoint = reading.await;
        this.update(cx, |shell, cx| {
            let Some(tab) = shell.explore.get_mut(id) else {
                return;
            };
            tab.checking = false;
            tab.checked_for = Some(now);
            tab.checked_at = Some(Instant::now());
            let checkpoint = checkpoint.unwrap_or_else(|err| {
                log::warn!("explore: the store's checkpoint was not read: {err}");
                None
            });
            let key = ProfileKey {
                snapshot: now.0,
                kind: now.1,
                checkpoint,
            };
            if tab.key != Some(key) {
                tab.key = Some(key);
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}

/// Starts reading the profile of `id` for its current key, once the catalog
/// has loaded, unless one was read or is being read for that key. A profile
/// still running for an older key is stopped first.
pub(super) fn ensure_profile(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let defaults = shell.default_guardrails();
    let Some(key) = shell.explore.get(id).and_then(|tab| tab.key) else {
        return;
    };
    let Some(db) = shell.route().workspace().get(id) else {
        return;
    };
    if !db.explore().needs_profile(&key) {
        return;
    }
    let Some(tab) = shell.explore.get(id) else {
        return;
    };
    let runner = tab.runner.clone();
    if runner.read(cx).is_busy() {
        if tab.profiling_for != Some(key) {
            runner.update(cx, |r, cx| r.stop(cx));
        }
        return;
    }
    let catalog = match db.catalog() {
        CatalogState::Loaded(catalog) => catalog.as_ref().clone(),
        // The catalog could not be read: neither can the profile.
        CatalogState::Failed { error, .. } => {
            let error = error.clone();
            if let Some(db) = shell.route.workspace_mut().get_mut(id) {
                db.explore_mut().begin(key);
                db.explore_mut().finish(key, Err(error));
            }
            cx.notify();
            return;
        }
        _ => return,
    };
    let Some(session) = db.session() else {
        return;
    };
    let options = RunOptions::for_profile(&defaults);
    let started = runner.update(cx, |r, cx| {
        r.start(cx, || profile_types(session, &catalog, options))
    });
    if started.is_err() {
        return;
    }
    if let Some(tab) = shell.explore.get_mut(id) {
        tab.profiling_for = Some(key);
    }
    if let Some(db) = shell.route.workspace_mut().get_mut(id) {
        db.explore_mut().begin(key);
    }
    cx.notify();
}

/// A profile ended: keep it, or why it did not finish, for the key it was
/// read for. A result for a key that is no longer current is dropped by the
/// core ([`relatitor_core::explore::ExploreState::finish`]).
fn profile_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(tab) = shell.explore.get_mut(id) else {
        return;
    };
    let (state, result) = tab
        .runner
        .update(cx, |r, _| (r.state().clone(), r.take_result()));
    let Some(key) = tab.profiling_for.take() else {
        return;
    };
    let outcome = match (state, result) {
        (RunState::Finished { .. }, Some(profile)) => Ok(profile),
        (RunState::Failed(err), _) => Err(err),
        (RunState::TimedOut { limit }, _) => Err(SessionError::TimedOut { limit }),
        (RunState::Cancelled, _) => Err(SessionError::Cancelled),
        _ => return,
    };
    if let Some(db) = shell.route.workspace_mut().get_mut(id) {
        tab.points.take();
        db.explore_mut().finish(key, outcome);
    }
    cx.notify();
}

/// The type profile for the store as it is now.
pub(super) fn profile(shell: &Shell, id: DatabaseId) -> Option<&TypeProfile> {
    let key = shell.explore.get(id)?.key?;
    shell
        .route
        .workspace()
        .get(id)?
        .explore()
        .profile(&key)
        .map(AsRef::as_ref)
}

pub(super) fn points(shell: &Shell, id: DatabaseId) -> Option<&[(String, String)]> {
    let profile = profile(shell, id)?;
    Some(
        shell
            .explore
            .get(id)?
            .points
            .get_or_init(|| point_properties(profile)),
    )
}

/// Resolve the same point for the places read and the date reads, even
/// while another lens is showing. Only Map needs to build a places filter.
pub(super) fn point_choice(shell: &Shell, id: DatabaseId) -> Option<(String, String)> {
    let filter = shell.explore_frame(id)?.filter();
    let state = &shell.explore.get(id)?.map.state;
    resolve_property(points(shell, id)?, filter.map(|f| f.label.as_str()), state)
}

pub(super) fn date_point(shell: &Shell, id: DatabaseId) -> Option<String> {
    shell.explore_frame(id)?.date_path()?;
    point_choice(shell, id).map(|(_, property)| property)
}

/// Which lenses `id` offers now.
pub(super) fn lens_row(shell: &Shell, id: DatabaseId) -> [(Lens, Availability); 6] {
    let key = shell.explore.get(id).and_then(|tab| tab.key);
    match shell.route().workspace().get(id) {
        Some(db) => {
            let mut row = availability_for(db.explore().profile_state(), key.as_ref());
            if matches!(db.preferences(),PreferencesState::Loaded(prefs) if prefs.document_mapping.is_some())
                && let Some((_, status)) = row.iter_mut().find(|(l, _)| *l == Lens::Reader)
            {
                *status = Availability::Offered;
            }
            row
        }
        None => relatitor_core::explore::frame::lens_availability(None),
    }
}

/// Shows the saved lens once it is known to be offered, and moves off a lens
/// that is no longer offered.
pub(super) fn settle_lens(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let row = lens_row(shell, id);
    let restored = shell.explore.get(id).is_some_and(|tab| tab.restored);
    let Some(db) = shell.route.workspace_mut().get_mut(id) else {
        return;
    };
    let before = db.explore().frame.lens;
    let mut done = restored;
    if !restored && let PreferencesState::Loaded(prefs) = db.preferences() {
        match restore_lens(prefs.lenses.last_lens, &row) {
            Restore::Wait => {}
            Restore::Use(lens) => {
                db.explore_mut().frame.lens = lens;
                done = true;
            }
            Restore::Keep => done = true,
        }
    }
    let lens = fallback_lens(db.explore().frame.lens, &row);
    db.explore_mut().frame.lens = lens;
    if let Some(tab) = shell.explore.get_mut(id) {
        tab.restored = done;
    }
    if lens != before {
        cx.notify();
    }
}
