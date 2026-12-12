//! The app shell's state, with no UI: what is showing ([`Route`]), the databases
//! open in it ([`Workspace`]), and how big the window and its panels are
//! ([`ShellLayout`]).
//!
//! The interface crate draws the shell from these. Keeping them here means the
//! routing rules and the layout maths are tested without a window (ADR-0004).
//! See `docs/design/screens.md`, "Shell".

mod layout;
mod route;
mod workspace;

pub use layout::{
    DEFAULT_WINDOW, INSPECTOR, MIN_CENTRE_WIDTH, MIN_WINDOW, PanelLimits, PanelState, RAIL_WIDTH,
    Rect, SIDEBAR, STATUS_BAR_HEIGHT, ShellLayout, WindowPlacement, default_size, fit_panels,
    initial_placement,
};
pub use route::{
    DatabaseRef, DatabaseTab, Milestone, Mode, Panels, RightPanel, Route, Scope, Selected,
};
pub use workspace::{DatabaseId, OpenDatabase, OpenState, ResultSlot, Workspace, open_session};
