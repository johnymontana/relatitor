//! The app shell's state, with no UI: what is showing ([`Route`]), the databases
//! open in it ([`Workspace`]), and how big the window and its panels are
//! ([`ShellLayout`]), how the command palette ranks what it lists
//! ([`palette`]), and each graph tab's viewport ([`Viewports`]).
//!
//! The interface crate draws the shell from these. Keeping them here means the
//! routing rules and the layout maths are tested without a window (ADR-0004).
//! See `docs/design/screens.md`, "Shell".

mod layout;
mod notices;
mod opening;
pub mod palette;
mod quit;
mod route;
mod selection;
mod start;
mod viewports;
mod workspace;

pub use layout::{
    DEFAULT_WINDOW, INSPECTOR, MIN_CENTRE_WIDTH, MIN_WINDOW, PanelLimits, PanelState, RAIL_WIDTH,
    Rect, SIDEBAR, STATUS_BAR_HEIGHT, ShellLayout, WindowPlacement, default_size, fit_panels,
    initial_placement,
};
pub use notices::{NoticeId, SessionNotices};
#[cfg(not(target_arch = "wasm32"))]
pub use opening::{DocumentRefusal, document_store};
pub use opening::{STORE_FILE_EXTENSION, absolute, is_document_store, store_candidates};
pub use quit::{QuitCheck, check_quit};
pub use route::{
    DatabaseRef, DatabaseTab, ElementKey, Milestone, Mode, Panels, RightPanel, Route, Scope,
    Selected,
};
pub use selection::{SelectedElements, selected_from_page};
pub use start::{
    MAX_START_WAIT, StartError, StartLayout, StartMapTool, StartPopover, StartSelect, StartView,
    StartWord, parse_start,
};
pub use viewports::{Viewport, Viewports};
pub use workspace::{
    DatabaseId, OpenDatabase, OpenState, PreferencesState, ResultSlot, Workspace, open_session,
    open_session_as, open_session_with, open_session_with_limits,
};
