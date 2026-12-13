//! Each graph tab's viewport, kept across tab switches (issue #165).
//!
//! A database has one graph surface, shared by its graph tabs (ADR-0047). When the
//! user moves to another tab, the surface is reloaded with that tab's graph, and the
//! page would fit it afresh. [`Viewports`] keeps the zoom and pan the page last
//! reported for each tab, so that coming back to a tab restores the view it was left
//! with instead of fitting again.
//!
//! The record is keyed by [`DatabaseTab`], so any tab that shows a graph has its own
//! viewport. It is kept in memory only, for as long as the database is open; nothing
//! is saved between runs (issue #137).
//!
//! Which tab a report belongs to. The page reports its viewport some time after the
//! zoom or pan changed (it waits for the gesture to end), so a report can arrive after
//! Rust has already sent the page another tab's graph. Messages from the page arrive in
//! order, and the page acknowledges each command when it has run it, so a report that
//! comes before the page acknowledges a tab switch's `setGraph` is about the graph of
//! the tab being left, and one that comes after it is about the new tab's graph.
//! [`Viewports::switched`] notes the switch and the `setGraph`'s request id,
//! [`Viewports::acked`] notes the acknowledgement, and [`Viewports::record`] files each
//! report under the tab whose graph the page was showing when it sent it.

use std::collections::{HashMap, VecDeque};

use super::DatabaseTab;

/// The page's zoom and pan: NVL's scale (1 is its natural size) and the point, in
/// layout coordinates, shown at the centre of the graph view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub zoom: f64,
    pub pan_x: f64,
    pub pan_y: f64,
}

impl Viewport {
    /// Whether the page could be given this viewport: every number finite and the
    /// zoom above zero.
    pub fn is_usable(&self) -> bool {
        self.zoom.is_finite() && self.zoom > 0. && self.pan_x.is_finite() && self.pan_y.is_finite()
    }
}

/// A tab switch the page has not acknowledged yet: until it does, it shows `from`'s
/// graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Switch {
    from: DatabaseTab,
    /// The request id of the `setGraph` that carried the new tab's graph.
    set_graph: u64,
}

/// The viewport of each graph tab of one database. See the module documentation.
#[derive(Debug, Default, Clone)]
pub struct Viewports {
    by_tab: HashMap<DatabaseTab, Viewport>,
    /// Switches sent to the page and not yet acknowledged, oldest first.
    switches: VecDeque<Switch>,
}

impl Viewports {
    /// Records a viewport the page reported while the surface holds `showing`'s
    /// graph. The report is filed under the tab whose graph the page was showing when
    /// it sent it: the tab being left while a switch is not yet acknowledged, else
    /// `showing`. Returns that tab, or none when the viewport is refused (a number
    /// that is not finite, or a zoom of zero or less).
    pub fn record(&mut self, showing: DatabaseTab, viewport: Viewport) -> Option<DatabaseTab> {
        if !viewport.is_usable() {
            return None;
        }
        let tab = self.switches.front().map_or(showing, |switch| switch.from);
        self.by_tab.insert(tab, viewport);
        Some(tab)
    }

    /// The viewport `tab` was last left with, if the page reported one.
    pub fn get(&self, tab: DatabaseTab) -> Option<Viewport> {
        self.by_tab.get(&tab).copied()
    }

    /// Forgets `tab`'s viewport, as when its graph changed while another tab held the
    /// surface: the old view no longer fits it, so the new graph is fitted.
    pub fn forget(&mut self, tab: DatabaseTab) {
        self.by_tab.remove(&tab);
    }

    /// The surface, showing `from`'s graph, was sent another tab's graph by the
    /// `setGraph` with request id `set_graph`.
    pub fn switched(&mut self, from: DatabaseTab, set_graph: u64) {
        self.switches.push_back(Switch { from, set_graph });
    }

    /// The page acknowledged the command with request id `req_id`. Request ids rise,
    /// so every switch up to it has been run.
    pub fn acked(&mut self, req_id: u64) {
        while self
            .switches
            .front()
            .is_some_and(|switch| switch.set_graph <= req_id)
        {
            self.switches.pop_front();
        }
    }

    /// The page loaded again and was sent the graph the surface holds: no switch is
    /// waiting any more.
    pub fn reloaded(&mut self) {
        self.switches.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use DatabaseTab::{Explore, Overview, Query};

    fn at(zoom: f64) -> Viewport {
        Viewport {
            zoom,
            pan_x: zoom * 10.,
            pan_y: -zoom,
        }
    }

    #[test]
    fn a_tab_gets_back_the_viewport_it_reported_last() {
        let mut v = Viewports::default();
        assert_eq!(v.get(Query), None);
        assert_eq!(v.record(Query, at(1.5)), Some(Query));
        assert_eq!(v.record(Query, at(2.5)), Some(Query));
        assert_eq!(v.get(Query), Some(at(2.5)));
        assert_eq!(v.get(Overview), None);
    }

    #[test]
    fn three_graph_tabs_keep_their_own_viewports() {
        let mut v = Viewports::default();
        v.record(Overview, at(0.5));
        v.record(Query, at(2.));
        v.record(Explore, at(3.));
        assert_eq!(v.get(Overview), Some(at(0.5)));
        assert_eq!(v.get(Query), Some(at(2.)));
        assert_eq!(v.get(Explore), Some(at(3.)));
        v.record(Explore, at(4.));
        assert_eq!(v.get(Query), Some(at(2.)));
        assert_eq!(v.get(Explore), Some(at(4.)));
    }

    #[test]
    fn a_report_before_the_switch_is_acknowledged_belongs_to_the_tab_left() {
        let mut v = Viewports::default();
        v.record(Query, at(1.));
        // The user zoomed the Query graph, then switched to the Overview before the
        // page's report of that zoom went out.
        v.switched(Query, 7);
        assert_eq!(v.record(Overview, at(2.5)), Some(Query));
        assert_eq!(v.get(Query), Some(at(2.5)));
        assert_eq!(v.get(Overview), None);
        // An acknowledgement of an earlier command changes nothing.
        v.acked(6);
        assert_eq!(v.record(Overview, at(2.6)), Some(Query));
        v.acked(7);
        assert_eq!(v.record(Overview, at(0.8)), Some(Overview));
        assert_eq!(v.get(Query), Some(at(2.6)));
        assert_eq!(v.get(Overview), Some(at(0.8)));
    }

    #[test]
    fn switches_in_quick_succession_are_taken_in_order() {
        let mut v = Viewports::default();
        v.switched(Query, 3);
        v.switched(Overview, 5);
        assert_eq!(v.record(Query, at(2.)), Some(Query));
        v.acked(3);
        assert_eq!(v.record(Query, at(0.5)), Some(Overview));
        v.acked(5);
        assert_eq!(v.record(Query, at(1.25)), Some(Query));
        assert_eq!(v.get(Overview), Some(at(0.5)));
        assert_eq!(v.get(Query), Some(at(1.25)));

        // One acknowledgement of a later command settles every switch before it.
        v.switched(Query, 8);
        v.switched(Overview, 9);
        v.acked(10);
        assert_eq!(v.record(Query, at(3.)), Some(Query));
    }

    #[test]
    fn a_reload_of_the_page_ends_a_switch_it_never_acknowledged() {
        let mut v = Viewports::default();
        v.switched(Query, 4);
        v.reloaded();
        assert_eq!(v.record(Overview, at(1.)), Some(Overview));
        assert_eq!(v.get(Query), None);
    }

    #[test]
    fn a_forgotten_tab_has_no_viewport_and_the_others_keep_theirs() {
        let mut v = Viewports::default();
        v.record(Query, at(2.));
        v.record(Overview, at(0.5));
        v.forget(Query);
        assert_eq!(v.get(Query), None);
        assert_eq!(v.get(Overview), Some(at(0.5)));
        v.forget(Explore);
        assert_eq!(v.get(Overview), Some(at(0.5)));
    }

    #[test]
    fn a_viewport_the_page_could_not_be_given_is_refused() {
        let mut v = Viewports::default();
        v.record(Query, at(2.));
        for bad in [
            at(0.),
            at(-1.),
            at(f64::NAN),
            at(f64::INFINITY),
            Viewport {
                zoom: 1.,
                pan_x: f64::NAN,
                pan_y: 0.,
            },
            Viewport {
                zoom: 1.,
                pan_x: 0.,
                pan_y: f64::NEG_INFINITY,
            },
        ] {
            assert_eq!(v.record(Query, bad), None, "{bad:?}");
        }
        assert_eq!(v.get(Query), Some(at(2.)));
    }
}
