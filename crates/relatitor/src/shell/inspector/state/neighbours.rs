//! One runner for quiet reads and manual paging. Cancellation keeps
//! the pending click and discards the old result.
use super::*;
use relatitor_core::session::Session;

/// The neighbour runner has exactly one owner until it completes. A quiet
/// check can yield to a single manual request while cancellation is pending.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NeighbourRead {
    Append { g: usize, skip: usize },
    Reload { g: usize, count: usize },
    Check { g: usize, count: usize },
}

impl NeighbourRead {
    fn group(self) -> usize {
        match self {
            Self::Append { g, .. } | Self::Reload { g, .. } | Self::Check { g, .. } => g,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NeighbourJob {
    Reading(NeighbourRead),
    Cancelling { checking: usize, requested: usize },
}

impl NeighbourJob {
    pub(super) fn group(self) -> usize {
        match self {
            Self::Reading(read) => read.group(),
            Self::Cancelling { checking, .. } => checking,
        }
    }

    pub(super) fn invalidate(self) -> Option<Self> {
        match self {
            Self::Cancelling { .. } => Some(self),
            Self::Reading(_) => None,
        }
    }

    pub(super) fn loading(self) -> Option<usize> {
        match self {
            Self::Reading(NeighbourRead::Check { .. }) => None,
            Self::Reading(read) => Some(read.group()),
            Self::Cancelling { requested, .. } => Some(requested),
        }
    }
}

impl InspectorState {
    fn neighbour_ended(&mut self, run: &RunState, page: Option<Vec<Neighbour>>) -> Option<usize> {
        let read = match self.neighbour.take()? {
            NeighbourJob::Cancelling { requested, .. } => return Some(requested),
            NeighbourJob::Reading(read) => read,
        };
        match (read, page_outcome(run, page)) {
            (NeighbourRead::Check { g, .. }, outcome) => {
                self.check_ended(g, outcome);
                return None;
            }
            (NeighbourRead::Append { g, .. }, PageOutcome::Loaded(page)) => {
                self.groups[g].loaded.extend(page);
                self.page_error = None;
            }
            (NeighbourRead::Reload { g, .. }, PageOutcome::Loaded(mut page)) => {
                let group = &mut self.groups[g];
                page.truncate(usize::try_from(group.group.count).unwrap_or(usize::MAX));
                group.loaded = page;
                group.stale = false;
                if self.page_error.as_ref().is_some_and(|(f, _)| *f == g) {
                    self.page_error = None;
                }
            }
            (_, PageOutcome::Failed(why)) => self.page_error = Some((read.group(), why)),
            (_, PageOutcome::Stopped) => {}
        }
        self.set_rows();
        None
    }

    /// Records how the quiet check of group `g` ended (issue #309): its rows
    /// are replaced by the page read, cut to its count, so identical rows
    /// change nothing seen. A failure is logged once and the rows stay
    /// marked out of date until they can be checked.
    fn check_ended(&mut self, g: usize, outcome: PageOutcome) {
        match outcome {
            PageOutcome::Loaded(page) => {
                self.check_warned = false;
                if let Some(group) = self.groups.get_mut(g).filter(|group| !group.stale) {
                    let count = usize::try_from(group.group.count).unwrap_or(usize::MAX);
                    let mut page = page;
                    page.truncate(count);
                    if group.loaded != page {
                        group.loaded = page;
                        self.set_rows();
                    }
                }
            }
            PageOutcome::Failed(_) => {
                self.groups[g].stale = true;
                self.set_rows();
                if !self.check_warned {
                    crate::log_file::notice("inspector: reading a group's rows again failed");
                    self.check_warned = true;
                }
            }
            PageOutcome::Stopped => {}
        }
    }
}

pub(super) fn more_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let (run, page) = state.more.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    if let Some(g) = state.neighbour_ended(&run, page) {
        shell.inspector_show_more(id, g, cx);
    }
    reload_next_stale(shell, id, cx);
    cx.notify();
}

/// Starts reading again the rows of the first out-of-date group not yet
/// tried this round, when no page is being read (issue
/// #271). One group at a time: each read's end starts the next. When none is
/// left, starts the next quiet check queued this round (issue #309).
pub(super) fn reload_next_stale(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    while state.neighbour.is_none() && !state.more.read(cx).is_busy() {
        let next = state.round.next(&mut state.groups);
        let Some(read) = next else {
            // Groups outside the budget now show their stale indicator.
            state.set_rows();
            break;
        };
        start_read(state, session, read, cx);
    }
}

/// Launch a manual or automatic read on the same runner.
fn start_read(
    state: &mut InspectorState,
    session: &Session,
    read: NeighbourRead,
    cx: &mut Context<Shell>,
) {
    let Details::Node(details) = &state.details else {
        return;
    };
    let node = details.node.id;
    let g = read.group();
    let group = state.groups[g].group.clone();
    if !matches!(read, NeighbourRead::Check { .. }) {
        if state
            .page_error
            .as_ref()
            .is_some_and(|(failed, _)| *failed == g)
        {
            state.page_error = None;
        }
        #[cfg(test)]
        if let Some(err) = state.fail_next_page.take() {
            state.neighbour = Some(NeighbourJob::Reading(read));
            state.neighbour_ended(&RunState::Failed(err), None);
            return;
        }
    }
    let options = RunOptions::background();
    let started = state.more.update(cx, |runner, cx| {
        runner.start(cx, || match read {
            NeighbourRead::Append { skip, .. } => {
                inspect::load_neighbours(session, node, &group, skip, options)
            }
            NeighbourRead::Reload { count, .. } | NeighbourRead::Check { count, .. } => {
                inspect::reload_neighbours(session, node, &group, count, options)
            }
        })
    });
    if started.is_ok() {
        state.neighbour = Some(NeighbourJob::Reading(read));
    }
    state.set_rows();
}

impl Shell {
    /// Reads the next page of group `g` of the node database `id`'s inspector
    /// shows: at most one page, and only one page at a time.
    pub(in crate::shell::inspector) fn inspector_show_more(
        &mut self,
        id: DatabaseId,
        g: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Some(group) = state.groups.get(g) else {
            return;
        };
        if !group.stale && group.remaining() == 0 {
            return;
        }
        match state.neighbour {
            Some(NeighbourJob::Reading(NeighbourRead::Check { g: checking, .. })) => {
                // Re-evaluate the group when the check ends. The returned
                // page can change the offset or require a full reload.
                state.neighbour = Some(NeighbourJob::Cancelling {
                    checking,
                    requested: g,
                });
                state.more.update(cx, |runner, cx| runner.stop(cx));
            }
            Some(_) => return,
            None => {
                let read = if group.stale {
                    NeighbourRead::Reload {
                        g,
                        count: reload_count(group.loaded.len(), group.group.count),
                    }
                } else {
                    NeighbourRead::Append {
                        g,
                        skip: group.loaded.len(),
                    }
                };
                start_read(state, session, read, cx);
            }
        }
        cx.notify();
    }

    /// Opens or closes group `g`. Opening reads its first page or refreshes
    /// stale rows, even when the whole group exceeds the live limit.
    pub(in crate::shell::inspector) fn inspector_toggle_group(
        &mut self,
        id: DatabaseId,
        g: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Some(group) = state.groups.get_mut(g) else {
            return;
        };
        group.open = !group.open;
        let read = group.open && (group.loaded.is_empty() || group.stale);
        state.set_rows();
        if read {
            self.inspector_show_more(id, g, cx);
        }
        cx.notify();
    }
}
