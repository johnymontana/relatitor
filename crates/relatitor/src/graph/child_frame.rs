//! Where a child web view goes and whether it is shown: the decisions of the
//! Windows and Linux hosts ([`super::child_host`]), with no platform code, so they are
//! unit-tested on every platform.
//!
//! On macOS GPUI owns the web view's frame through `NativeView` and hides it when it
//! is not painted. gpui 0.3.0 has no `NativeView` on Windows or Linux, so the web view there
//! is a child window of the GPUI window, and the host does both by hand:
//!
//! - Each frame the surface is painted, its slot's bounds and the window's scale
//!   factor are given to [`ChildFrame::paint`]. The child window is moved only when
//!   either changed, in physical pixels computed with GPUI's own scale factor, so it
//!   lines up with what GPUI draws around it.
//! - The shell tells the surface when a frame was drawn without it
//!   ([`ChildFrame::hide`]), as when its tab or its database is not showing. A
//!   child window stays on screen until it is hidden, unlike a `NativeView`.

// The child hosts use it; it is compiled everywhere for its tests.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use gpui::{Bounds, Pixels};

/// A rectangle in physical pixels, relative to the parent window's client area.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// `bounds`, in window-relative logical pixels, in physical pixels at `scale`.
/// Each edge is rounded on its own, so two slots that share an edge in logical
/// pixels share it in physical pixels too, with no gap or overlap.
pub fn physical(bounds: Bounds<Pixels>, scale: f32) -> PhysicalRect {
    let edge = |logical: Pixels| (f32::from(logical) * scale).round() as i32;
    let (left, top) = (edge(bounds.origin.x), edge(bounds.origin.y));
    let right = edge(bounds.origin.x + bounds.size.width);
    let bottom = edge(bounds.origin.y + bounds.size.height);
    PhysicalRect {
        x: left,
        y: top,
        width: (right - left).max(0),
        height: (bottom - top).max(0),
    }
}

/// What the host must do to the child window after a paint.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Move and size it here.
    pub bounds: Option<PhysicalRect>,
    /// Show it.
    pub show: bool,
}

/// The last bounds and visibility applied to a child web view. See the module
/// documentation.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChildFrame {
    /// The last slot and scale factor applied. The scale factor is part of it
    /// because the same logical bounds are other physical bounds after a DPI
    /// change.
    last: Option<(Bounds<Pixels>, f32)>,
    /// Whether the child window was last shown.
    shown: bool,
}

impl ChildFrame {
    #[cfg(target_os = "linux")]
    pub fn scale(&self) -> Option<f32> {
        self.last.map(|(_, scale)| scale)
    }

    /// The surface was painted in `bounds` at `scale`: what to apply.
    pub fn paint(&mut self, bounds: Bounds<Pixels>, scale: f32) -> Change {
        let key = (bounds, scale);
        let moved = self.last != Some(key);
        self.last = Some(key);
        let show = !self.shown;
        self.shown = true;
        Change {
            bounds: moved.then(|| physical(bounds, scale)),
            show,
        }
    }

    /// A frame was drawn without the surface: whether to hide the child window
    /// now (false when it is hidden already).
    pub fn hide(&mut self) -> bool {
        std::mem::replace(&mut self.shown, false)
    }

    /// Whether the child window was last shown.
    pub fn shown(&self) -> bool {
        self.shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn slot(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn logical_bounds_scale_to_physical_pixels() {
        assert_eq!(
            physical(slot(10., 20., 300., 200.), 1.0),
            PhysicalRect {
                x: 10,
                y: 20,
                width: 300,
                height: 200
            }
        );
        assert_eq!(
            physical(slot(10., 20., 300., 200.), 1.5),
            PhysicalRect {
                x: 15,
                y: 30,
                width: 450,
                height: 300
            }
        );
    }

    #[test]
    fn edges_round_on_their_own_so_neighbours_meet() {
        // At 125 % a slot from 0.5 to 101.3 has edges at 0.625 and 126.625.
        let left = physical(slot(0., 0., 0.5, 10.), 1.25);
        let right = physical(slot(0.5, 0., 100.8, 10.), 1.25);
        assert_eq!(left.x + left.width, right.x);
        assert_eq!(right.x, 1);
        assert_eq!(right.x + right.width, 127);
    }

    #[test]
    fn an_empty_or_inverted_slot_has_no_size() {
        let empty = physical(slot(5., 5., 0., 0.), 2.0);
        assert_eq!((empty.width, empty.height), (0, 0));
        let inverted = physical(slot(5., 5., -3., -3.), 2.0);
        assert_eq!((inverted.width, inverted.height), (0, 0));
    }

    #[test]
    fn the_first_paint_places_and_shows_the_view() {
        let mut frame = ChildFrame::default();
        assert!(!frame.shown());
        let change = frame.paint(slot(0., 40., 800., 600.), 1.0);
        assert_eq!(
            change,
            Change {
                bounds: Some(PhysicalRect {
                    x: 0,
                    y: 40,
                    width: 800,
                    height: 600
                }),
                show: true
            }
        );
        assert!(frame.shown());
    }

    #[test]
    fn unchanged_paints_touch_nothing() {
        let mut frame = ChildFrame::default();
        frame.paint(slot(0., 40., 800., 600.), 1.0);
        for _ in 0..3 {
            assert_eq!(
                frame.paint(slot(0., 40., 800., 600.), 1.0),
                Change::default()
            );
        }
    }

    #[test]
    fn a_resize_or_a_scale_change_moves_the_view() {
        let mut frame = ChildFrame::default();
        frame.paint(slot(0., 40., 800., 600.), 1.0);
        let resized = frame.paint(slot(0., 40., 640., 600.), 1.0);
        assert_eq!(resized.bounds.map(|r| r.width), Some(640));
        assert!(!resized.show);
        // Moved to a 150 % monitor: the same logical slot, other physical pixels.
        let rescaled = frame.paint(slot(0., 40., 640., 600.), 1.5);
        assert_eq!(
            rescaled.bounds,
            Some(PhysicalRect {
                x: 0,
                y: 60,
                width: 960,
                height: 900
            })
        );
    }

    #[test]
    fn hidden_once_then_shown_again_by_the_next_paint() {
        let mut frame = ChildFrame::default();
        assert!(!frame.hide(), "never shown: nothing to hide");
        frame.paint(slot(0., 40., 800., 600.), 1.0);
        assert!(frame.hide());
        assert!(!frame.hide(), "hidden already");
        assert!(!frame.shown());
        // Its tab shows again in the same slot: shown, not moved.
        assert_eq!(
            frame.paint(slot(0., 40., 800., 600.), 1.0),
            Change {
                bounds: None,
                show: true
            }
        );
    }
}
