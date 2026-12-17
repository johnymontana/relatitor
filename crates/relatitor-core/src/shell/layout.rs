//! The sizes of the window and its panels: what is saved in the app settings, and
//! the maths that keeps the layout intact when the window is small or a saved
//! position is no longer on any screen.
//!
//! All sizes are logical pixels.

use serde::{Deserialize, Serialize};

/// The width of the rail of icons at the far left.
pub const RAIL_WIDTH: f32 = 48.;

/// The narrowest the main content between the panels may be.
pub const MIN_CENTRE_WIDTH: f32 = 540.;

/// How wide a side panel may be.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanelLimits {
    pub default: f32,
    pub min: f32,
    pub max: f32,
}

impl PanelLimits {
    /// `width` kept inside the limits. A width that is not a positive number, as
    /// in a settings file that has none, gives the default.
    pub fn resolve(self, width: f32) -> f32 {
        if width.is_finite() && width > 0. {
            width.clamp(self.min, self.max)
        } else {
            self.default
        }
    }
}

/// The left sidebar inside Query. The design brief draws it 204 wide.
pub const SIDEBAR: PanelLimits = PanelLimits {
    default: 204.,
    min: 160.,
    max: 420.,
};

/// The right panel: the inspector, or the Ask panel in its place. The design brief
/// draws it 292 wide.
pub const INSPECTOR: PanelLimits = PanelLimits {
    default: 292.,
    min: 220.,
    max: 520.,
};

/// The height of the status bar along the bottom of the window (ADR-0049). It is
/// fixed and not saved.
pub const STATUS_BAR_HEIGHT: f32 = 24.;

/// The size a window opens at the first time.
pub const DEFAULT_WINDOW: (f32, f32) = (1280., 800.);

/// The smallest window: the rail, both panels at their narrowest and the narrowest
/// main content side by side; 560 down for the title bar, header, tabs and room
/// under them, and the status bar below.
pub const MIN_WINDOW: (f32, f32) = (
    RAIL_WIDTH + SIDEBAR.min + INSPECTOR.min + MIN_CENTRE_WIDTH,
    560. + STATUS_BAR_HEIGHT,
);

/// How much of a saved window must be on a screen, across and down from its top
/// edge, for the window to reopen there. Enough to grab its title bar.
const VISIBLE_WIDTH: f32 = 120.;
const VISIBLE_HEIGHT: f32 = 24.;

/// A rectangle on the desktop, from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    fn is_finite(&self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|v| v.is_finite())
    }

    /// The width and height of the overlap with `other`, or zero.
    fn overlap(&self, other: &Rect) -> (f32, f32) {
        let width = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let height = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        (width.max(0.), height.max(0.))
    }
}

/// Where the window was and whether it filled the screen.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowPlacement {
    /// The window's bounds; when maximized, the bounds it returns to.
    pub bounds: Rect,
    #[serde(default)]
    pub maximized: bool,
}

/// One side panel: how wide it is and whether it is collapsed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelState {
    /// The width when open. Zero means not set: the panel's default is used.
    pub width: f32,
    pub collapsed: bool,
}

/// The window and panel sizes, kept in the app settings so they survive a restart.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellLayout {
    /// Where the window was when it last moved or resized. None until then.
    pub window: Option<WindowPlacement>,
    pub sidebar: PanelState,
    pub inspector: PanelState,
}

impl Default for ShellLayout {
    fn default() -> Self {
        Self {
            window: None,
            sidebar: PanelState {
                width: SIDEBAR.default,
                collapsed: false,
            },
            inspector: PanelState {
                width: INSPECTOR.default,
                collapsed: false,
            },
        }
    }
}

impl ShellLayout {
    /// The same layout with each panel width inside its limits, as after loading a
    /// file that was edited by hand or written by another version.
    pub fn sanitized(mut self) -> Self {
        self.sidebar.width = SIDEBAR.resolve(self.sidebar.width);
        self.inspector.width = INSPECTOR.resolve(self.inspector.width);
        if let Some(window) = self.window
            && !window.bounds.is_finite()
        {
            self.window = None;
        }
        self
    }
}

/// The widths to draw the open panels at in a window `window_width` wide.
///
/// Each panel keeps its chosen width while there is room. When the main content
/// would be narrower than [`MIN_CENTRE_WIDTH`], the panels give up width in
/// proportion to how far each is above its minimum, and never go below it. The
/// chosen widths are not changed, so the panels grow back when the window does.
pub fn fit_panels(
    window_width: f32,
    sidebar: Option<f32>,
    right: Option<f32>,
) -> (Option<f32>, Option<f32>) {
    let sidebar = sidebar.map(|w| SIDEBAR.resolve(w));
    let right = right.map(|w| INSPECTOR.resolve(w));
    let room = window_width - RAIL_WIDTH - MIN_CENTRE_WIDTH;
    let wanted = sidebar.unwrap_or(0.) + right.unwrap_or(0.);
    if wanted <= room {
        return (sidebar, right);
    }
    let spare = |width: Option<f32>, limits: PanelLimits| width.map_or(0., |w| w - limits.min);
    let (sidebar_spare, right_spare) = (spare(sidebar, SIDEBAR), spare(right, INSPECTOR));
    let total_spare = sidebar_spare + right_spare;
    let overflow = (wanted - room).min(total_spare);
    let give = |width: Option<f32>, own_spare: f32| {
        width.map(|w| {
            if total_spare > 0. {
                w - overflow * own_spare / total_spare
            } else {
                w
            }
        })
    };
    (give(sidebar, sidebar_spare), give(right, right_spare))
}

/// Minimum widths for Schema's owner, property, types, mandatory, marks
/// and profile columns. They fit beside the widest inspector at 1280 px.
const SCHEMA_MIN_WIDTHS: [f32; 6] = [125., 90., 80., 95., 150., 172.];

/// Property, Types and Profile share the space left after reserving room
/// for the headings, marks and profile actions. Below the minimum the
/// whole table scrolls horizontally.
pub fn schema_widths(available: f32) -> [f32; 6] {
    let mut widths = SCHEMA_MIN_WIDTHS;
    let spare = (available - widths.iter().sum::<f32>()).max(0.);
    for i in [1, 2, 5] {
        widths[i] += spare / 3.;
    }
    widths
}

/// Where to reopen the window, given where it was and the screens there are now.
///
/// Returns the saved placement, with its size kept between [`MIN_WINDOW`] and the
/// size of its screen, if enough of its top edge is on a screen to grab it.
/// Returns `None` when there is no saved placement or it would open off every
/// screen, as after a monitor is unplugged: the caller then centres a window of
/// [`default_size`] on the main screen.
pub fn initial_placement(
    saved: Option<&WindowPlacement>,
    displays: &[Rect],
) -> Option<WindowPlacement> {
    let saved = saved?;
    let bounds = saved.bounds;
    if !bounds.is_finite() || bounds.width <= 0. || bounds.height <= 0. {
        return None;
    }
    let title_strip = Rect::new(bounds.x, bounds.y, bounds.width, VISIBLE_HEIGHT);
    let display = displays
        .iter()
        .filter(|display| {
            let (w, h) = title_strip.overlap(display);
            w >= VISIBLE_WIDTH && h >= VISIBLE_HEIGHT
        })
        .max_by(|a, b| {
            let area = |d: &Rect| {
                let (w, h) = bounds.overlap(d);
                w * h
            };
            area(a).total_cmp(&area(b))
        })?;
    let fit = |value: f32, min: f32, screen: f32| value.min(screen).max(min);
    Some(WindowPlacement {
        bounds: Rect::new(
            bounds.x,
            bounds.y,
            fit(bounds.width, MIN_WINDOW.0, display.width),
            fit(bounds.height, MIN_WINDOW.1, display.height),
        ),
        maximized: saved.maximized,
    })
}

/// The size of a new window on a screen of `display` size: [`DEFAULT_WINDOW`], made
/// smaller to fit a small screen, but never below [`MIN_WINDOW`].
pub fn default_size(display: Option<(f32, f32)>) -> (f32, f32) {
    let (width, height) = DEFAULT_WINDOW;
    match display {
        // Leave a margin round the window on a screen too small for the default.
        Some((screen_w, screen_h)) => (
            width.min(screen_w * 0.9).max(MIN_WINDOW.0),
            height.min(screen_h * 0.9).max(MIN_WINDOW.1),
        ),
        None => (width, height),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0.,
        y: 0.,
        width: 1728.,
        height: 1117.,
    };

    fn placement(x: f32, y: f32, width: f32, height: f32) -> WindowPlacement {
        WindowPlacement {
            bounds: Rect::new(x, y, width, height),
            maximized: false,
        }
    }

    #[test]
    fn the_minimum_window_holds_both_panels_and_the_content() {
        assert_eq!(
            MIN_WINDOW.0,
            RAIL_WIDTH + SIDEBAR.min + INSPECTOR.min + MIN_CENTRE_WIDTH
        );
        assert_eq!(MIN_WINDOW, (968., 584.));
        assert_eq!(MIN_WINDOW.1, 560. + STATUS_BAR_HEIGHT);
        assert!(MIN_WINDOW.0 <= DEFAULT_WINDOW.0 && MIN_WINDOW.1 <= DEFAULT_WINDOW.1);
        let (sidebar, right) = fit_panels(MIN_WINDOW.0, Some(SIDEBAR.max), Some(INSPECTOR.max));
        let (sidebar, right) = (sidebar.unwrap(), right.unwrap());
        assert!((sidebar - SIDEBAR.min).abs() < 1e-3, "{sidebar}");
        assert!((right - INSPECTOR.min).abs() < 1e-3, "{right}");
    }

    #[test]
    fn the_defaults_are_the_design_brief_widths() {
        let layout = ShellLayout::default();
        assert_eq!(layout.sidebar.width, 204.);
        assert_eq!(layout.inspector.width, 292.);
        assert!(!layout.sidebar.collapsed && !layout.inspector.collapsed);
        assert!(layout.window.is_none());
    }

    #[test]
    fn widths_resolve_inside_their_limits() {
        assert_eq!(SIDEBAR.resolve(0.), SIDEBAR.default);
        assert_eq!(SIDEBAR.resolve(-5.), SIDEBAR.default);
        assert_eq!(SIDEBAR.resolve(f32::NAN), SIDEBAR.default);
        assert_eq!(SIDEBAR.resolve(10.), SIDEBAR.min);
        assert_eq!(SIDEBAR.resolve(9_000.), SIDEBAR.max);
        assert_eq!(INSPECTOR.resolve(300.), 300.);
    }

    #[test]
    fn panels_keep_their_width_while_there_is_room() {
        assert_eq!(
            fit_panels(1280., Some(250.), Some(300.)),
            (Some(250.), Some(300.))
        );
        assert_eq!(fit_panels(1280., None, Some(300.)), (None, Some(300.)));
        assert_eq!(fit_panels(1280., None, None), (None, None));
    }

    #[test]
    fn schema_widths_follow_the_inspector_and_preserve_the_actions() {
        assert_eq!(schema_widths(MIN_CENTRE_WIDTH), SCHEMA_MIN_WIDTHS);
        let mut previous = [0.; 6];
        for inspector in [INSPECTOR.max, INSPECTOR.default, INSPECTOR.min, 0.] {
            let available = DEFAULT_WINDOW.0 - RAIL_WIDTH - inspector;
            let widths = schema_widths(available);
            assert!((widths.iter().sum::<f32>() - available).abs() < 1e-3);
            for i in [1, 2, 5] {
                assert!(widths[i] > previous[i]);
                assert!(widths[i] >= SCHEMA_MIN_WIDTHS[i]);
            }
            for i in [0, 3, 4] {
                assert_eq!(widths[i], SCHEMA_MIN_WIDTHS[i]);
            }
            previous = widths;
        }
    }

    #[test]
    fn panels_shrink_in_proportion_when_the_window_is_narrow() {
        // Room for panels: 1080 - 48 - 540 = 492. Wanted 300 + 320 = 620.
        let (sidebar, right) = fit_panels(1080., Some(300.), Some(320.));
        let (sidebar, right) = (sidebar.unwrap(), right.unwrap());
        assert!((sidebar + right - 492.).abs() < 1e-3);
        // Each gave up in proportion to its spare: 140 and 100 of 240.
        assert!((sidebar - (300. - 128. * 140. / 240.)).abs() < 1e-3);
        assert!(sidebar >= SIDEBAR.min && right >= INSPECTOR.min);
    }

    #[test]
    fn panels_never_go_below_their_minimum() {
        let (sidebar, right) = fit_panels(400., Some(300.), Some(300.));
        assert_eq!(sidebar, Some(SIDEBAR.min));
        assert_eq!(right, Some(INSPECTOR.min));
        let (_, right) = fit_panels(400., None, Some(INSPECTOR.min));
        assert_eq!(right, Some(INSPECTOR.min));
    }

    #[test]
    fn a_saved_window_on_screen_reopens_where_it_was() {
        let saved = placement(100., 80., 1200., 760.);
        assert_eq!(initial_placement(Some(&saved), &[SCREEN]), Some(saved));
        let maximized = WindowPlacement {
            maximized: true,
            ..saved
        };
        assert_eq!(
            initial_placement(Some(&maximized), &[SCREEN]),
            Some(maximized)
        );
    }

    #[test]
    fn a_window_off_every_screen_is_centred_instead() {
        assert_eq!(initial_placement(None, &[SCREEN]), None);
        let unplugged = placement(3000., 100., 1200., 760.);
        assert_eq!(initial_placement(Some(&unplugged), &[SCREEN]), None);
        // Only a corner showing, too little to grab.
        let corner = placement(SCREEN.width - 40., 200., 1200., 760.);
        assert_eq!(initial_placement(Some(&corner), &[SCREEN]), None);
        // Title bar above the top of the screen.
        let above = placement(100., -500., 1200., 400.);
        assert_eq!(initial_placement(Some(&above), &[SCREEN]), None);
        let broken = placement(f32::NAN, 0., 1200., 760.);
        assert_eq!(initial_placement(Some(&broken), &[SCREEN]), None);
        assert_eq!(
            initial_placement(Some(&placement(100., 80., 1200., 760.)), &[]),
            None
        );
    }

    #[test]
    fn a_window_on_a_second_screen_reopens_there() {
        let second = Rect::new(1728., 0., 2560., 1440.);
        let saved = placement(2000., 100., 1600., 1000.);
        assert_eq!(
            initial_placement(Some(&saved), &[SCREEN, second]),
            Some(saved)
        );
    }

    #[test]
    fn a_saved_size_is_kept_between_the_minimum_and_the_screen() {
        let tiny = placement(100., 100., 300., 200.);
        let restored = initial_placement(Some(&tiny), &[SCREEN]).unwrap();
        assert_eq!((restored.bounds.width, restored.bounds.height), MIN_WINDOW);
        let huge = placement(0., 0., 5000., 4000.);
        let restored = initial_placement(Some(&huge), &[SCREEN]).unwrap();
        assert_eq!(
            (restored.bounds.width, restored.bounds.height),
            (SCREEN.width, SCREEN.height)
        );
    }

    #[test]
    fn the_default_size_fits_a_small_screen() {
        assert_eq!(default_size(None), DEFAULT_WINDOW);
        assert_eq!(default_size(Some((2560., 1440.))), DEFAULT_WINDOW);
        let (w, h) = default_size(Some((1024., 700.)));
        assert!(w < DEFAULT_WINDOW.0 && h < DEFAULT_WINDOW.1);
        assert!(w >= MIN_WINDOW.0 && h >= MIN_WINDOW.1);
    }

    #[test]
    fn sanitizing_fixes_widths_and_drops_a_broken_window() {
        let layout = ShellLayout {
            window: Some(placement(f32::INFINITY, 0., 1., 1.)),
            sidebar: PanelState {
                width: 0.,
                collapsed: true,
            },
            inspector: PanelState {
                width: 4_000.,
                collapsed: false,
            },
        }
        .sanitized();
        assert_eq!(layout.window, None);
        assert_eq!(layout.sidebar.width, SIDEBAR.default);
        assert!(layout.sidebar.collapsed);
        assert_eq!(layout.inspector.width, INSPECTOR.max);
    }

    #[test]
    fn a_partial_layout_takes_defaults_for_the_rest() {
        let layout: ShellLayout =
            serde_json::from_str(r#"{"sidebar": {"collapsed": true}}"#).unwrap();
        let layout = layout.sanitized();
        assert!(layout.sidebar.collapsed);
        assert_eq!(layout.sidebar.width, SIDEBAR.default);
        assert_eq!(layout.inspector, ShellLayout::default().inspector);
        assert_eq!(layout.window, None);
    }

    #[test]
    fn the_layout_round_trips_through_json() {
        let layout = ShellLayout {
            window: Some(WindowPlacement {
                bounds: Rect::new(10.5, 20., 1300., 820.),
                maximized: true,
            }),
            sidebar: PanelState {
                width: 250.,
                collapsed: false,
            },
            inspector: PanelState {
                width: 310.,
                collapsed: true,
            },
        };
        let json = serde_json::to_string(&layout).unwrap();
        assert_eq!(serde_json::from_str::<ShellLayout>(&json).unwrap(), layout);
    }
}
