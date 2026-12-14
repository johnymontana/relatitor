//! A single live neighbour refresh. All automatic reads share one row
//! budget, including retries of stale groups. Manual pages are independent.

use relatitor_core::inspect;

use super::{GroupView, NeighbourRead};

/// Up to ten pages across all groups per live round, in addition to the
/// first pages read with the node. Explicit reads do not spend this limit.
pub(in crate::shell::inspector) const LIVE_RELOAD_ROWS: usize = 10 * inspect::NEIGHBOUR_PAGE;

#[derive(Default)]
pub(super) struct RefreshRound {
    remaining: usize,
    stale: std::vec::IntoIter<usize>,
    checks: std::vec::IntoIter<usize>,
}

impl RefreshRound {
    pub(super) fn new(groups: &[GroupView], first_pages: usize, busy: Option<usize>) -> Self {
        // The two lists are disjoint and consumed once. Failed checks
        // stay stale for the next round without rejoining this queue.
        let stale = groups
            .iter()
            .enumerate()
            .filter_map(|(g, view)| view.stale.then_some(g))
            .collect::<Vec<_>>();
        let mut checks = groups_to_check(groups, first_pages);
        checks.retain(|g| Some(*g) != busy);
        Self {
            remaining: LIVE_RELOAD_ROWS,
            checks: checks.into_iter(),
            stale: stale.into_iter(),
        }
    }

    #[cfg(test)]
    pub(super) fn remaining(&self) -> usize {
        self.remaining
    }

    /// Reserve the whole read. Replacing a group with a partial read would
    /// silently discard the remaining pages that the user already opened.
    pub(super) fn next(&mut self, groups: &mut [GroupView]) -> Option<NeighbourRead> {
        // A manual reload may have brought a queued stale group up to date.
        while let Some(g) = self
            .stale
            .find(|&g| groups[g].stale)
            .or_else(|| self.checks.next())
        {
            let view = &mut groups[g];
            if view.loaded.is_empty() {
                continue;
            }
            let count = reload_count(view.loaded.len(), view.group.count);
            let Some(left) = self.remaining.checked_sub(count) else {
                view.stale = true;
                continue;
            };
            self.remaining = left;
            return Some(if view.stale {
                NeighbourRead::Reload { g, count }
            } else {
                NeighbourRead::Check {
                    g,
                    count,
                    pending: None,
                }
            });
        }
        None
    }
}

/// The groups a live round reads again quietly, in order (issue #309): those
/// with rows the node's read again does not cover, because they read more
/// than one page or are not among the `first_pages` groups read with the
/// node, and that are not out of date (those are read again anyway).
pub(in crate::shell::inspector) fn groups_to_check(
    groups: &[GroupView],
    first_pages: usize,
) -> Vec<usize> {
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

/// How many rows a group that has read `loaded` reads again when it has
/// `count`: to the end of the last page it read, so a group that grows shows
/// the new rows that page has room for, and never more than it has (issue
/// #271).
pub(in crate::shell::inspector) fn reload_count(loaded: usize, count: u64) -> usize {
    let pages = loaded.div_ceil(inspect::NEIGHBOUR_PAGE).max(1);
    let count = usize::try_from(count).unwrap_or(usize::MAX);
    (pages * inspect::NEIGHBOUR_PAGE).min(count).max(1)
}
