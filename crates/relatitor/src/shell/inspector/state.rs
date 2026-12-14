//! The inspector's state for each open database, and how it loads.
//!
//! [`prepare`] runs before every frame. When the element the inspector shows
//! changes, the database's state is made again: the old runners are dropped,
//! which cancels anything they were reading, and the new element is read
//! through the session off the UI thread (`relatitor_core::inspect`). While it
//! reads, a node the last result holds is shown at once from the result.
//!
//! While the database showing follows its writer live, the element shown is
//! read again every [`LIVE_REFRESH`] (issue #248): the engine tells a live
//! reader nothing when the writer commits, so the inspector asks. A group
//! whose rows the node's read again does not cover (opened by hand, or paged
//! past one page) is marked out of date and its rows are read again, to the
//! end of the last page it read, one group at a time (issue #271). Every
//! round, such a group that is not out of date is also read again quietly,
//! after the out-of-date ones, so rows that changed while the count and the
//! first page stayed the same show too; that check draws nothing while it
//! reads (issue #309). Both sorts of read share a limit each round. Rows
//! that do not fit stay out of date until a later round or the group is
//! reopened (issue #369).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use gpui::{AppContext as _, ClipboardItem, Context, Entity, Subscription, Task, px};
use relatitor_core::graph::explore::Direction;
use relatitor_core::graph::{GraphModel, GraphNode, GraphRelationship};
use relatitor_core::inspect::expand::ExpandRequest;
use relatitor_core::inspect::{
    self, Neighbour, NeighbourGroup, NodeDetails, RelationshipDetails, parse_element_id,
};
use relatitor_core::result::{self, Value};
#[cfg(test)]
use relatitor_core::session::SessionError;
use relatitor_core::session::{RunOptions, Session, SessionKind};
use relatitor_core::shell::{
    DatabaseId, DatabaseTab, OpenState, ResultSlot, RightPanel, Scope, Selected,
};

use super::node::PropertyCells;
use crate::icons::Icon;
use crate::query_runner::{QueryRunner, RunEvent, RunState};
use crate::shell::{Shell, StatusMessage};
use crate::ui::pill::PillTone;
use crate::ui::virtual_list::VirtualListState;

/// The height of one row of the relationship list and of the list of a
/// selection of several.
pub const ROW_HEIGHT: f32 = 26.;

/// The most rows the relationship list shows before it scrolls.
pub const VISIBLE_ROWS: usize = 12;

/// How often the inspector reads the element it shows again while the
/// database showing follows its writer live (issue #248).
pub const LIVE_REFRESH: Duration = Duration::from_secs(2);

/// Up to ten pages across all groups per live round, in addition to the
/// first pages read with the node. Explicit reads do not spend this limit.
pub(super) const LIVE_RELOAD_ROWS: usize = 10 * inspect::NEIGHBOUR_PAGE;

/// The inspector of every open database, by id.
#[derive(Default)]
pub struct InspectorStates {
    by_database: HashMap<DatabaseId, InspectorState>,
}

impl InspectorStates {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, id: DatabaseId) -> Option<&InspectorState> {
        self.by_database.get(&id)
    }

    pub fn get_mut(&mut self, id: DatabaseId) -> Option<&mut InspectorState> {
        self.by_database.get_mut(&id)
    }

    /// Forgets the inspector of `id`. Dropping its runners cancels what they
    /// were reading.
    pub fn drop_for(&mut self, id: DatabaseId) {
        self.by_database.remove(&id);
    }

    /// How many relationships of `node` an expansion of `request` can read,
    /// when database `id`'s inspector has read that node's groups (issue
    /// #33): the sum of the groups it follows. None when it has not.
    pub fn expansion_size(&self, id: DatabaseId, request: &ExpandRequest) -> Option<u64> {
        let state = self.by_database.get(&id)?;
        let Details::Node(details) = &state.details else {
            return None;
        };
        if details.node.id != request.node {
            return None;
        }
        Some(
            details
                .groups
                .iter()
                .filter(|g| request.rel_type.as_ref().is_none_or(|t| *t == g.rel_type))
                .filter(|g| match request.direction {
                    Direction::Both => true,
                    Direction::Outgoing => g.outgoing,
                    Direction::Incoming => !g.outgoing,
                })
                .map(|g| g.count)
                .sum(),
        )
    }
}

/// What the inspector has read about the element it shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Details {
    /// Nothing to read: no element, several, or a label or type, which come
    /// from the catalog.
    Nothing,
    /// Reading. The node or relationship as the last result holds it, if it
    /// does, to show at once.
    Loading {
        node: Option<result::Node>,
        relationship: Option<result::Relationship>,
    },
    Node(NodeDetails),
    /// Both end buttons share these details with the property panel.
    Relationship(Rc<RelationshipDetails>),
    /// The store has no element with this id, or the id is not one.
    NotFound,
    /// The read failed, timed out or was refused: why, in words.
    Failed(String),
}

/// One group of a node's relationships as the list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupView {
    pub group: NeighbourGroup,
    pub open: bool,
    /// The neighbours read so far, page by page.
    pub loaded: Vec<Neighbour>,
    /// The live round could not verify these rows (issues #271, #369).
    pub stale: bool,
}

impl GroupView {
    /// How many of the group are not read yet.
    pub fn remaining(&self) -> u64 {
        self.group.count.saturating_sub(self.loaded.len() as u64)
    }
}

/// One row of the relationship list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelRow {
    /// A group's heading: its direction, type and count. A click opens or
    /// closes it.
    Header(usize),
    /// A neighbour of an open group: (group, index in its loaded neighbours).
    Neighbour(usize, usize),
    /// "Show more" under an open group that has more than it has read.
    More(usize),
    /// Why the last page of group `g` could not be read, under its Show more
    /// row (issue #248); for an out-of-date group, why its rows could not be
    /// read again, under its [`RelRow::Stale`] row (issue #271).
    MoreError(usize),
    /// Group `g`'s rows are out of date and are being read again, or wait to
    /// be (issue #271).
    Stale(usize),
}

/// The rows of the relationship list: each group's heading, and for an open
/// group the neighbours it has read and a Show more row while there are more.
/// An open group that is out of date says so under its heading. `failed` is
/// the group whose last read failed, if one did: the error is under its Show
/// more row, or under the out-of-date row when it was a read again.
pub fn relationship_rows(groups: &[GroupView], failed: Option<usize>) -> Vec<RelRow> {
    let mut rows = Vec::new();
    for (g, group) in groups.iter().enumerate() {
        rows.push(RelRow::Header(g));
        if group.open {
            if group.stale {
                rows.push(RelRow::Stale(g));
                if failed == Some(g) {
                    rows.push(RelRow::MoreError(g));
                }
            }
            rows.extend((0..group.loaded.len()).map(|n| RelRow::Neighbour(g, n)));
            if group.remaining() > 0 {
                rows.push(RelRow::More(g));
                if failed == Some(g) && !group.stale {
                    rows.push(RelRow::MoreError(g));
                }
            }
        }
    }
    rows
}

/// The groups a live round reads again quietly, in order (issue #309): those
/// with rows the node's read again does not cover, because they read more
/// than one page or are not among the `first_pages` groups read with the
/// node, and that are not out of date (those are read again anyway).
pub fn groups_to_check(groups: &[GroupView], first_pages: usize) -> Vec<usize> {
    groups
        .iter()
        .enumerate()
        .filter(|(g, view)| {
            !view.loaded.is_empty()
                && !view.stale
                && (view.loaded.len() > inspect::NEIGHBOUR_PAGE || *g >= first_pages)
        })
        .map(|(g, _)| g)
        .collect()
}

/// How a read of a page of neighbours ended.
#[derive(Debug, Clone, PartialEq)]
pub enum PageOutcome {
    /// The page, to add to the group.
    Loaded(Vec<Neighbour>),
    /// It failed or timed out: why, in words.
    Failed(String),
    /// It was stopped: a newer selection replaced it. Nothing to say.
    Stopped,
}

/// How a page read that ended in `run`, with `page` its result if it
/// finished, ended.
pub fn page_outcome(run: &RunState, page: Option<Vec<Neighbour>>) -> PageOutcome {
    match (page, ended(run)) {
        (Some(page), _) => PageOutcome::Loaded(page),
        (None, Some(why)) => PageOutcome::Failed(why),
        (None, None) => PageOutcome::Stopped,
    }
}

/// One database's inspector.
pub struct InspectorState {
    /// The element read, or none: for several elements, a label or a type
    /// nothing is read.
    pub(super) showing: Option<Selected>,
    pub(super) details: Details,
    pub(super) groups: Vec<GroupView>,
    /// The group whose next page is being read, or whose rows are being
    /// read again when `reloading`.
    pub(super) loading_group: Option<usize>,
    /// The read of `loading_group` reads its rows again, not its next page
    /// (issue #271).
    pub(super) reloading: bool,
    /// The out-of-date groups read again since the node was last read again:
    /// each is tried once a round, so a failure does not loop (issue #271).
    reload_tried: HashSet<usize>,
    /// Rows still available for automatic reads this round (issue #369).
    pub(super) reload_left: usize,
    /// The groups to read again quietly this live round, in order
    /// ([`groups_to_check`], issue #309).
    check_queue: Vec<usize>,
    /// The group being read again quietly: it sets neither `loading_group`
    /// nor `stale`, so nothing in the panel changes while it reads.
    checking: Option<usize>,
    /// Show more was pressed for this group while a check read: the check
    /// was stopped, and the page is read when it ends.
    page_after_check: Option<usize>,
    /// A failed check has been logged; cleared when one succeeds.
    check_warned: bool,
    /// The group whose last page could not be read, and why (issue #248).
    /// Show more clears it and tries again.
    pub(super) page_error: Option<(usize, String)>,
    /// The relationship list.
    pub(super) rows: VirtualListState,
    /// The list of a selection of several elements.
    pub(super) many: VirtualListState,
    /// The property rows shown whole (long text, collections).
    pub(super) open_values: HashSet<String>,
    /// Property rows of the node or relationship shown, made once per read (#242, #407).
    pub(super) cells: PropertyCells,
    node: Entity<QueryRunner<Option<NodeDetails>>>,
    relationship: Entity<QueryRunner<Option<RelationshipDetails>>>,
    more: Entity<QueryRunner<Vec<Neighbour>>>,
    /// The session the state was made for: when it loaded the store and how
    /// it holds it. A new session (a switch to live or back) makes the state
    /// again.
    session_for: Option<(SystemTime, SessionKind)>,
    /// Reads the element again every [`LIVE_REFRESH`] while the session
    /// follows its writer live. None for a snapshot, which cannot change.
    /// Dropping the state drops it.
    #[cfg_attr(not(test), allow(dead_code))] // Held for its drop; the tests read it.
    pub(super) refresh: Option<Task<()>>,
    /// The node or relationship runner is reading the element again, not for
    /// the first time.
    refreshing: bool,
    /// A failed read again has been logged; cleared when one succeeds.
    refresh_warned: bool,
    /// The next page read fails with this, without reading (tests only).
    #[cfg(test)]
    pub(super) fail_next_page: Option<SessionError>,
    _subscriptions: Vec<Subscription>,
}

impl InspectorState {
    pub fn details(&self) -> &Details {
        &self.details
    }

    pub fn groups(&self) -> &[GroupView] {
        &self.groups
    }

    #[cfg_attr(not(test), allow(dead_code))] // The tests read it.
    pub fn showing(&self) -> Option<&Selected> {
        self.showing.as_ref()
    }

    /// Whether anything is being read.
    #[cfg_attr(not(test), allow(dead_code))] // The tests read it.
    pub fn is_busy(&self, cx: &gpui::App) -> bool {
        self.node.read(cx).is_busy()
            || self.relationship.read(cx).is_busy()
            || self.more.read(cx).is_busy()
    }

    /// Whether a quiet check is reading (issue #309).
    #[cfg(test)]
    pub(super) fn is_checking(&self) -> bool {
        self.checking.is_some()
    }

    fn set_rows(&mut self) {
        let failed = self.page_error.as_ref().map(|(g, _)| *g);
        self.rows
            .set_count(relationship_rows(&self.groups, failed).len());
    }

    /// Records how the page read for `loading_group` ended: a page is added
    /// to its group, a failure is kept to show under Show more, and the rows
    /// already read stay either way. A read again replaces the group's rows
    /// and it is no longer out of date; when it fails, the group stays out of
    /// date with its rows (issue #271).
    fn page_ended(&mut self, run: &RunState, page: Option<Vec<Neighbour>>) {
        let g = self.loading_group.take();
        let reloading = std::mem::take(&mut self.reloading);
        match (page_outcome(run, page), g) {
            (PageOutcome::Loaded(page), Some(g)) => {
                if let Some(group) = self.groups.get_mut(g) {
                    if reloading {
                        group.loaded = page;
                        let count = usize::try_from(group.group.count).unwrap_or(usize::MAX);
                        group.loaded.truncate(count);
                        group.stale = false;
                    } else {
                        group.loaded.extend(page);
                    }
                }
                if !reloading || self.page_error.as_ref().is_some_and(|(f, _)| *f == g) {
                    self.page_error = None;
                }
            }
            (PageOutcome::Failed(why), Some(g)) => self.page_error = Some((g, why)),
            _ => {}
        }
        self.set_rows();
    }

    /// Reserve the whole read before sending it. A partial read would
    /// discard the rest of the loaded pages. Skipped groups keep their rows
    /// and cannot bypass the limit via the out-of-date queue (issue #369).
    fn reserve_reload(&mut self, g: usize) -> Option<usize> {
        let view = &self.groups[g];
        let count = reload_count(view.loaded.len(), view.group.count);
        if let Some(left) = self.reload_left.checked_sub(count) {
            self.reload_left = left;
            Some(count)
        } else {
            self.unverified(g);
            None
        }
    }

    fn unverified(&mut self, g: usize) {
        self.reload_tried.insert(g);
        if !self.groups[g].stale {
            self.groups[g].stale = true;
            self.set_rows();
        }
    }

    /// Records how the quiet check of group `g` ended (issue #309): its rows
    /// are replaced by the page read, cut to its count, so identical rows
    /// change nothing seen. A failure is logged once and the rows stay
    /// marked out of date until they can be checked.
    fn check_ended(&mut self, g: usize, run: &RunState, page: Option<Vec<Neighbour>>) {
        match page_outcome(run, page) {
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
            PageOutcome::Failed(why) => {
                self.unverified(g);
                if !self.check_warned {
                    log::warn!("inspector: reading a group's rows again failed: {why}");
                    self.check_warned = true;
                }
            }
            PageOutcome::Stopped => {}
        }
    }

    /// Queues this round's quiet checks (issue #309): every group
    /// [`groups_to_check`] picks that is not being read.
    fn queue_checks(&mut self) {
        let Details::Node(details) = &self.details else {
            self.check_queue.clear();
            return;
        };
        let busy = [self.loading_group, self.checking];
        self.check_queue = groups_to_check(&self.groups, details.first_pages.len())
            .into_iter()
            .filter(|g| !busy.contains(&Some(*g)))
            .collect();
    }

    /// Drops the queued checks and stops the one reading, if any.
    fn drop_checks(&mut self, cx: &mut Context<Shell>) {
        self.check_queue.clear();
        self.page_after_check = None;
        if self.checking.take().is_some() {
            self.more.update(cx, |runner, cx| runner.stop(cx));
        }
    }
}

/// The groups of a node as first read: the first groups open with their
/// first page.
fn groups_from(details: &NodeDetails) -> Vec<GroupView> {
    details
        .groups
        .iter()
        .enumerate()
        .map(|(g, group)| {
            let loaded = details.first_pages.get(g).cloned();
            GroupView {
                group: group.clone(),
                open: loaded.is_some(),
                loaded: loaded.unwrap_or_default(),
                stale: false,
            }
        })
        .collect()
}

/// Whether `old` and `new` list the same groups, by type and direction, in
/// the same order.
fn same_groups(old: &[GroupView], new: &[NeighbourGroup]) -> bool {
    old.len() == new.len()
        && old
            .iter()
            .zip(new)
            .all(|(a, b)| a.group.rel_type == b.rel_type && a.group.outgoing == b.outgoing)
}

/// The session database `id` has, as [`InspectorState::session_for`] keeps
/// it.
fn session_key(shell: &Shell, id: DatabaseId) -> Option<(SystemTime, SessionKind)> {
    let session = shell.route.workspace().get(id)?.session()?;
    Some((session.snapshot_time(), session.kind()))
}

/// What the inspector of the database showing must read: the one selected
/// element, or nothing for several or none.
fn target(shell: &Shell) -> Option<(DatabaseId, Option<Selected>)> {
    let db = shell.route.workspace().active()?;
    if db.state() != &OpenState::Open {
        return None;
    }
    let elements = db.selected_elements();
    let one = (!elements.is_many())
        .then(|| elements.first().cloned())
        .flatten();
    Some((db.id(), one))
}

/// Before the shell is drawn: when the inspector shows, starts reading the
/// element it shows if that changed, and the catalog for a label or a type.
pub fn prepare(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.route.scope() != Scope::Database
        || shell.route.panels(&shell.layout).right != Some(RightPanel::Inspector)
    {
        return;
    }
    let Some((id, selected)) = target(shell) else {
        return;
    };
    let many = shell
        .route
        .workspace()
        .get(id)
        .map_or(0, |db| db.selected_elements().len());
    if matches!(
        selected,
        Some(Selected::Label(_) | Selected::RelationshipType(_))
    ) {
        crate::shell::tabs::ensure_catalog(shell, id, cx);
    }
    let session = session_key(shell, id);
    match shell.inspector.get_mut(id) {
        Some(state) if state.showing == selected && state.session_for == session => {
            if state.many.count() != many {
                state.many.set_count(many);
            }
        }
        _ => start(shell, id, selected, cx),
    }
}

/// Makes the inspector of `id` again for `selected`, and starts reading it.
fn start(shell: &mut Shell, id: DatabaseId, selected: Option<Selected>, cx: &mut Context<Shell>) {
    let node = cx.new(|_| QueryRunner::<Option<NodeDetails>>::new());
    let relationship = cx.new(|_| QueryRunner::<Option<RelationshipDetails>>::new());
    let more = cx.new(|_| QueryRunner::<Vec<Neighbour>>::new());
    let subscriptions = vec![
        cx.observe(&node, |_, _, cx| cx.notify()),
        cx.observe(&relationship, |_, _, cx| cx.notify()),
        cx.observe(&more, |_, _, cx| cx.notify()),
        cx.subscribe(&node, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                node_done(shell, id, cx);
            }
        }),
        cx.subscribe(&relationship, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                relationship_done(shell, id, cx);
            }
        }),
        cx.subscribe(&more, move |shell, _, event: &RunEvent, cx| {
            if *event == RunEvent::Done {
                more_done(shell, id, cx);
            }
        }),
    ];
    let Some(db) = shell.route.workspace().get(id) else {
        return;
    };
    let many = db.selected_elements().len();
    let from_result = match db.result() {
        ResultSlot::Ready(result) => Some(result.as_ref()),
        _ => None,
    };
    let element_id = match &selected {
        Some(Selected::Node(key) | Selected::Relationship(key)) => Some(parse_element_id(key)),
        _ => None,
    };
    let details = match (&selected, element_id) {
        (_, Some(None)) => Details::NotFound,
        (Some(Selected::Node(_)), Some(Some(n))) => Details::Loading {
            node: from_result.and_then(|r| inspect::node_in_result(r, n)),
            relationship: None,
        },
        (Some(Selected::Relationship(_)), Some(Some(r))) => Details::Loading {
            node: None,
            relationship: from_result.and_then(|res| inspect::relationship_in_result(res, r)),
        },
        _ => Details::Nothing,
    };
    let mut cells = PropertyCells::default();
    match &details {
        Details::Loading { node: Some(n), .. } => cells.sync(n),
        Details::Loading {
            relationship: Some(r),
            ..
        } => cells = PropertyCells::from_map(&r.properties),
        _ => {}
    }
    let session_for = session_key(shell, id);
    let follows_live = session_for.is_some_and(|(_, kind)| kind == SessionKind::Live);
    // Only a node or relationship being read is read again.
    let refresh = (follows_live && matches!(details, Details::Loading { .. })).then(|| {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LIVE_REFRESH).await;
                if this
                    .update(cx, |shell, cx| refresh_live(shell, id, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    });
    // The new state replaces the old one, whose runners' drop cancels them.
    shell.inspector.by_database.insert(
        id,
        InspectorState {
            showing: selected.clone(),
            details,
            groups: Vec::new(),
            loading_group: None,
            reloading: false,
            reload_tried: HashSet::new(),
            reload_left: 0,
            check_queue: Vec::new(),
            checking: None,
            page_after_check: None,
            check_warned: false,
            page_error: None,
            rows: VirtualListState::fixed(0, px(ROW_HEIGHT)),
            many: VirtualListState::fixed(many, px(ROW_HEIGHT)),
            open_values: HashSet::new(),
            cells,
            node: node.clone(),
            relationship: relationship.clone(),
            more,
            session_for,
            refresh,
            refreshing: false,
            refresh_warned: false,
            #[cfg(test)]
            fail_next_page: None,
            _subscriptions: subscriptions,
        },
    );
    let (Some(session), Some(Some(element))) = (
        shell.route.workspace().get(id).and_then(|db| db.session()),
        element_id,
    ) else {
        return;
    };
    let options = RunOptions::background();
    let refused = match selected {
        Some(Selected::Node(_)) => node.update(cx, |runner, cx| {
            runner.start(cx, || inspect::load_node(session, element, options))
        }),
        Some(Selected::Relationship(_)) => relationship.update(cx, |runner, cx| {
            runner.start(cx, || inspect::load_relationship(session, element, options))
        }),
        _ => Ok(()),
    };
    if refused.is_err() {
        log::warn!("inspector: a new runner refused to start");
    }
}

/// The words for a read that did not finish, or none when it was stopped
/// (a newer selection replaced it).
fn ended(state: &RunState) -> Option<String> {
    match state {
        RunState::Failed(err) => Some(err.to_string()),
        RunState::TimedOut { limit } => Some(format!(
            "Reading stopped after {} s, the timeout.",
            limit.as_secs()
        )),
        _ => None,
    }
}

/// Reads the element database `id`'s inspector shows again, when the
/// database shows, follows its writer live, the inspector shows one node or
/// relationship and reads nothing else (issue #248).
fn refresh_live(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    if shell.route.scope() != Scope::Database
        || shell.route.panels(&shell.layout).right != Some(RightPanel::Inspector)
        || shell.route.workspace().active().map(|db| db.id()) != Some(id)
    {
        return;
    }
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    if session.kind() != SessionKind::Live {
        return;
    }
    let Some(state) = shell.inspector.by_database.get_mut(&id) else {
        return;
    };
    if state.is_busy(cx) {
        return;
    }
    let Some(Some(element)) = (match &state.showing {
        Some(Selected::Node(key) | Selected::Relationship(key)) => Some(parse_element_id(key)),
        _ => None,
    }) else {
        return;
    };
    let options = RunOptions::background();
    let started = match state.details {
        Details::Node(_) => state.node.update(cx, |runner, cx| {
            runner.start(cx, || inspect::load_node(session, element, options))
        }),
        Details::Relationship(_) => state.relationship.update(cx, |runner, cx| {
            runner.start(cx, || inspect::load_relationship(session, element, options))
        }),
        _ => return,
    };
    if started.is_ok() {
        state.refreshing = true;
    }
}

/// A read again that failed: the details shown stay, so a hiccup does not
/// blank the panel, and it is logged once until one succeeds.
fn refresh_failed(state: &mut InspectorState, why: &str) {
    if !state.refresh_warned {
        log::warn!("inspector: reading the element again failed: {why}");
        state.refresh_warned = true;
    }
}

/// Puts a node read again in place of the one shown. When the node has the
/// same groups, they keep what is open and the pages read, with the new
/// counts, and a group that has read only its first page takes the new
/// first page; otherwise the groups start again.
///
/// A group with rows the new read does not cover, because it was opened by
/// hand or has read more than one page, keeps its rows and is marked out of
/// date, to be read again ([`reload_next_stale`], issue #271). So is a group
/// whose next page was being read: that read counted from the old rows, so
/// it is stopped.
///
/// The same details change nothing here; the quiet checks queued after
/// ([`InspectorState::queue_checks`]) still read those groups' rows again,
/// since their rows can change while the count and first page do not (issue
/// #309).
fn refreshed_node(state: &mut InspectorState, details: NodeDetails, cx: &mut Context<Shell>) {
    if matches!(&state.details, Details::Node(old) if *old == details) {
        return;
    }
    if same_groups(&state.groups, &details.groups) {
        let reading = state.loading_group;
        let mut stop = false;
        for (g, view) in state.groups.iter_mut().enumerate() {
            view.group = details.groups[g].clone();
            if view.loaded.is_empty() {
                // Nothing shown yet; a first page being read counts from 0.
                continue;
            }
            match details.first_pages.get(g) {
                Some(first)
                    if view.loaded.len() <= inspect::NEIGHBOUR_PAGE && reading != Some(g) =>
                {
                    view.loaded = first.clone();
                    view.stale = false;
                }
                _ => {
                    view.stale = true;
                    stop |= reading == Some(g);
                }
            }
        }
        if stop {
            state.loading_group = None;
            state.reloading = false;
            state.more.update(cx, |runner, cx| runner.stop(cx));
        }
    } else {
        // A page or a check being read belongs to the old groups.
        state.drop_checks(cx);
        if state.loading_group.take().is_some() {
            state.reloading = false;
            state.more.update(cx, |runner, cx| runner.stop(cx));
        }
        state.groups = groups_from(&details);
        state.page_error = None;
    }
    state.cells.sync(&details.node);
    state.details = Details::Node(details);
    state.set_rows();
}

fn node_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let (run, result) = state.node.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    let refreshing = std::mem::take(&mut state.refreshing);
    let mut reload = false;
    match (result, ended(&run)) {
        (Some(Some(details)), _) if refreshing => {
            state.refresh_warned = false;
            refreshed_node(state, details, cx);
            // A new round: each out-of-date group is tried again, and the
            // groups the node's read does not cover are checked (issue #309).
            state.reload_tried.clear();
            state.reload_left = LIVE_RELOAD_ROWS;
            state.queue_checks();
            reload = true;
        }
        (Some(Some(details)), _) => {
            state.groups = groups_from(&details);
            state.set_rows();
            state.cells.sync(&details.node);
            state.details = Details::Node(details);
        }
        (Some(None), _) => state.details = Details::NotFound,
        (None, Some(why)) if refreshing => refresh_failed(state, &why),
        (None, Some(why)) => state.details = Details::Failed(why),
        (None, None) => return,
    }
    if reload {
        reload_next_stale(shell, id, cx);
    }
    cx.notify();
}

fn relationship_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let (run, result) = state.relationship.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    let refreshing = std::mem::take(&mut state.refreshing);
    match (result, ended(&run)) {
        (Some(Some(details)), _) => {
            state.refresh_warned = false;
            if !matches!(&state.details, Details::Relationship(old) if **old == details) {
                state.cells = PropertyCells::from_map(&details.relationship.properties);
                state.details = Details::Relationship(Rc::new(details));
            }
        }
        (Some(None), _) => state.details = Details::NotFound,
        (None, Some(why)) if refreshing => refresh_failed(state, &why),
        (None, Some(why)) => state.details = Details::Failed(why),
        (None, None) => return,
    }
    cx.notify();
}

fn more_done(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    let (run, page) = state.more.update(cx, |runner, _| {
        (runner.state().clone(), runner.take_result())
    });
    let mut page_after = None;
    match state.checking.take() {
        Some(g) => {
            state.check_ended(g, &run, page);
            page_after = state.page_after_check.take();
            if page_after.is_some() {
                state.loading_group = None;
            }
        }
        None => state.page_ended(&run, page),
    }
    // Show more was pressed while the check read: the page now.
    if let Some(g) = page_after {
        shell.inspector_show_more(id, g, cx);
    }
    reload_next_stale(shell, id, cx);
    cx.notify();
}

/// Starts reading again the rows of the first out-of-date group not yet
/// tried this round, when no page is being read (issue
/// #271). One group at a time: each read's end starts the next. When none is
/// left, starts the next quiet check queued this round (issue #309).
fn reload_next_stale(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(session) = shell.route.workspace().get(id).and_then(|db| db.session()) else {
        return;
    };
    let Some(state) = shell.inspector.get_mut(id) else {
        return;
    };
    // A read that fails at once (the tests' hook) moves on to the next group.
    while state.loading_group.is_none() && !state.more.read(cx).is_busy() {
        let Some(g) = state
            .groups
            .iter()
            .enumerate()
            .position(|(g, view)| view.stale && !state.reload_tried.contains(&g))
        else {
            break;
        };
        if let Some(count) = state.reserve_reload(g) {
            state.reload_tried.insert(g);
            start_reload(state, session, g, count, cx);
        }
    }
    while state.loading_group.is_none() && !state.more.read(cx).is_busy() {
        if state.check_queue.is_empty() {
            return;
        }
        let g = state.check_queue.remove(0);
        // A group marked out of date or emptied since it was queued is not
        // checked.
        if state
            .groups
            .get(g)
            .is_some_and(|view| !view.stale && !view.loaded.is_empty())
            && let Some(count) = state.reserve_reload(g)
        {
            start_check(state, session, g, count, cx);
        }
    }
}

/// Reads group `g`'s rows again quietly, as many as [`reload_count`] says, in
/// one read (issue #309). Nothing seen changes while it reads.
fn start_check(
    state: &mut InspectorState,
    session: &Session,
    g: usize,
    count: usize,
    cx: &mut Context<Shell>,
) {
    let Details::Node(details) = &state.details else {
        return;
    };
    let node = details.node.id;
    let group = state.groups[g].group.clone();
    let options = RunOptions::background();
    let started = state.more.update(cx, |runner, cx| {
        runner.start(cx, || {
            inspect::reload_neighbours(session, node, &group, count, options)
        })
    });
    if started.is_ok() {
        state.checking = Some(g);
    }
}

/// How many rows a group that has read `loaded` reads again when it has
/// `count`: to the end of the last page it read, so a group that grows shows
/// the new rows that page has room for, and never more than it has (issue
/// #271).
pub fn reload_count(loaded: usize, count: u64) -> usize {
    let pages = loaded.div_ceil(inspect::NEIGHBOUR_PAGE).max(1);
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    (pages * inspect::NEIGHBOUR_PAGE).min(count).max(1)
}

/// Reads group `g`'s rows again, as many as [`reload_count`] says, in one
/// read.
fn start_reload(
    state: &mut InspectorState,
    session: &Session,
    g: usize,
    count: usize,
    cx: &mut Context<Shell>,
) {
    let Details::Node(details) = &state.details else {
        return;
    };
    let node = details.node.id;
    let group = state.groups[g].group.clone();
    if state.page_error.as_ref().is_some_and(|(f, _)| *f == g) {
        state.page_error = None;
    }
    #[cfg(test)]
    if let Some(err) = state.fail_next_page.take() {
        state.loading_group = Some(g);
        state.reloading = true;
        state.page_ended(&RunState::Failed(err), None);
        return;
    }
    let options = RunOptions::background();
    let started = state.more.update(cx, |runner, cx| {
        runner.start(cx, || {
            inspect::reload_neighbours(session, node, &group, count, options)
        })
    });
    if started.is_ok() {
        state.loading_group = Some(g);
        state.reloading = true;
    }
    state.set_rows();
}

impl Shell {
    /// Reads the next page of group `g` of the node database `id`'s inspector
    /// shows: at most one page, and only one page at a time.
    pub(super) fn inspector_show_more(&mut self, id: DatabaseId, g: usize, cx: &mut Context<Self>) {
        let Some(session) = self.route.workspace().get(id).and_then(|db| db.session()) else {
            return;
        };
        let Some(state) = self.inspector.get_mut(id) else {
            return;
        };
        let Details::Node(details) = &state.details else {
            return;
        };
        let Some(group) = state.groups.get(g) else {
            return;
        };
        if state.loading_group.is_some() {
            return;
        }
        // A quiet check gives way: it is stopped, and this group's page is
        // read when it ends (issue #309). Loading… shows meanwhile.
        if state.checking.is_some() && (group.stale || group.remaining() > 0) {
            state.page_after_check = Some(g);
            state.loading_group = Some(g);
            state.more.update(cx, |runner, cx| runner.stop(cx));
            state.set_rows();
            cx.notify();
            return;
        }
        // Out of date: the next page would count from rows that may have
        // moved, so its rows are read again first (issue #271).
        if group.stale {
            let count = reload_count(group.loaded.len(), group.group.count);
            start_reload(state, session, g, count, cx);
            cx.notify();
            return;
        }
        if group.remaining() == 0 {
            return;
        }
        let (node, skip, group) = (details.node.id, group.loaded.len(), group.group.clone());
        // Trying again: the last failure is no longer the news.
        if state
            .page_error
            .as_ref()
            .is_some_and(|(failed, _)| *failed == g)
        {
            state.page_error = None;
        }
        #[cfg(test)]
        if let Some(err) = state.fail_next_page.take() {
            state.loading_group = Some(g);
            state.page_ended(&RunState::Failed(err), None);
            cx.notify();
            return;
        }
        let options = RunOptions::background();
        let started = state.more.update(cx, |runner, cx| {
            runner.start(cx, || {
                inspect::load_neighbours(session, node, &group, skip, options)
            })
        });
        if started.is_ok() {
            state.loading_group = Some(g);
        }
        state.set_rows();
        cx.notify();
    }

    /// Opens or closes group `g`. Opening reads its first page or refreshes
    /// stale rows, even when the whole group exceeds the live limit.
    pub(super) fn inspector_toggle_group(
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

    /// Shows a property's whole value, or folds it again.
    pub(super) fn inspector_toggle_value(
        &mut self,
        id: DatabaseId,
        key: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self.inspector.get_mut(id) {
            if !state.open_values.remove(key) {
                state.open_values.insert(key.to_owned());
            }
            cx.notify();
        }
    }

    /// Selects `node`, and adds it to database `id`'s Query graph, with
    /// `also` and `relationships`, when the graph does not hold them: a click
    /// on a neighbour or on a relationship's end.
    pub(super) fn inspector_go_to(
        &mut self,
        id: DatabaseId,
        node: &result::Node,
        also: &[result::Node],
        relationships: &[result::Relationship],
        cx: &mut Context<Self>,
    ) {
        let mut nodes = also.to_vec();
        nodes.push(node.clone());
        self.add_to_query_graph(id, &nodes, relationships, cx);
        if let Some(db) = self.route.workspace_mut().get_mut(id) {
            db.select(Some(Selected::Node(node.id.to_string())));
        }
        cx.notify();
    }

    /// Adds the nodes and relationships database `id`'s Query graph does not
    /// hold, and shows them on its surface when it shows the Query graph.
    /// Once the Query tab has a result they are recorded in its exploration
    /// (issue #33), so a restyle or hiding a label keeps them; before that
    /// they are added to the graph as it is.
    pub(in crate::shell) fn add_to_query_graph(
        &mut self,
        id: DatabaseId,
        nodes: &[result::Node],
        relationships: &[result::Relationship],
        cx: &mut Context<Self>,
    ) {
        if crate::shell::tabs::query::views::graph::add_to_view(self, id, nodes, relationships, cx)
        {
            return;
        }
        let shows_query = self.surfaces.tab_of(id) == Some(DatabaseTab::Query);
        let Some(model) = self
            .route
            .workspace_mut()
            .get_mut(id)
            .and_then(|db| db.graph_mut(DatabaseTab::Query))
        else {
            return;
        };
        let (new_nodes, new_relationships) = missing_from(model, nodes, relationships);
        if new_nodes.is_empty() && new_relationships.is_empty() {
            return;
        }
        if let Err(err) = model.add(new_nodes.clone(), new_relationships.clone()) {
            log::warn!("inspector: could not add to the graph: {err}");
            return;
        }
        if shows_query && let Some(surface) = self.surfaces.get(id).cloned() {
            surface.update(cx, |surface, _| {
                if let Err(err) = surface.add(new_nodes, new_relationships) {
                    log::warn!("inspector: could not add to the graph page: {err}");
                }
            });
        }
    }

    /// Copies `text` and says on the status bar what was copied.
    pub(super) fn inspector_copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let message = StatusMessage {
            text: format!("Copied {what}").into(),
            icon: Icon::Copy,
            tone: PillTone::Neutral,
        };
        self.update_status_bar(cx, |bar| bar.set_message(Some(message)));
    }

    /// Copy as JSON: the element the inspector shows, in the typed form.
    pub(super) fn inspector_copy_json(&mut self, cx: &mut Context<Self>) {
        if let Some((text, what)) = self.inspector_json(cx) {
            self.inspector_copy(text, &what, cx);
        }
    }

    /// Copy Cypher: a statement that matches the element by id, with the id
    /// written in by the core so that it runs as pasted. The app never runs it.
    pub(super) fn inspector_copy_cypher(&mut self, cx: &mut Context<Self>) {
        let Some((_, Some(selected))) = target(self) else {
            return;
        };
        if let Some(text) = inspect::cypher_to_copy(&selected) {
            let what = format!(
                "a statement that matches the {}",
                selected.kind().to_lowercase()
            );
            self.inspector_copy(text, &what, cx);
        }
    }

    /// Open in Query (issue #243): loads a statement that matches the element
    /// by id into the Query tab, the id the `$id` parameter in the Params
    /// panel, never written into the text. Runs nothing.
    pub(in crate::shell) fn inspector_open_in_query(&mut self, cx: &mut Context<Self>) {
        let Some((id, Some(selected))) = target(self) else {
            return;
        };
        if let Some((statement, params)) = inspect::query_to_open(&selected) {
            self.open_in_query(id, statement.to_owned(), params, cx);
        }
    }

    /// The JSON Copy as JSON gives, and words for what it is.
    pub(super) fn inspector_json(&self, _cx: &gpui::App) -> Option<(String, String)> {
        let (id, selected) = target(self)?;
        let selected = selected?;
        let state = self.inspector.get(id)?;
        let value = match (&selected, &state.details) {
            (_, Details::Node(d)) => Value::Node(d.node.clone()),
            (_, Details::Relationship(d)) => Value::Relationship(d.relationship.clone()),
            (_, Details::Loading { node: Some(n), .. }) => Value::Node(n.clone()),
            (
                _,
                Details::Loading {
                    relationship: Some(r),
                    ..
                },
            ) => Value::Relationship(r.clone()),
            (Selected::Label(_) | Selected::RelationshipType(_), _) => {
                let catalog = self.route.workspace().get(id)?.catalog().catalog()?;
                let details = inspect::type_details(catalog, &selected)?;
                return Some((
                    inspect::type_json(&details),
                    format!("the {} as JSON", selected.kind().to_lowercase()),
                ));
            }
            _ => return None,
        };
        Some((
            inspect::element_json(&value),
            format!("the {} as JSON", selected.kind().to_lowercase()),
        ))
    }
}

/// The nodes and relationships of `nodes` and `relationships` that `model`
/// does not hold, as the surface draws them, each once. A relationship whose
/// ends will not both be in the graph is left out.
pub fn missing_from(
    model: &mut GraphModel,
    nodes: &[result::Node],
    relationships: &[result::Relationship],
) -> (Vec<GraphNode>, Vec<GraphRelationship>) {
    let mut new_nodes: Vec<GraphNode> = Vec::new();
    for node in nodes {
        let key = node.id.to_string();
        if model.node(&key).is_none() && !new_nodes.iter().any(|n| n.id == key) {
            let drawn = model.node_from_result(node);
            new_nodes.push(drawn);
        }
    }
    let present = |key: &str, model: &GraphModel| {
        model.node(key).is_some() || new_nodes.iter().any(|n| n.id == key)
    };
    let mut new_relationships: Vec<GraphRelationship> = Vec::new();
    for rel in relationships {
        let drawn = GraphModel::relationship_from_result(rel);
        if model.relationship(&drawn.id).is_none()
            && !new_relationships.iter().any(|r| r.id == drawn.id)
            && present(&drawn.from, model)
            && present(&drawn.to, model)
        {
            new_relationships.push(drawn);
        }
    }
    (new_nodes, new_relationships)
}
