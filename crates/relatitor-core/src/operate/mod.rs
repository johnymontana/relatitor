//! The Operate tab's logic, with no UI (ADR-0040): one module per panel.
//!
//! - [`clone`]: back up and convert (issue #56), on the embedded engine's
//!   clone, the API behind `relate clone`.
//!
//! Serve (issue #332) runs the installed `relate` CLI through [`crate::cli`]
//! (ADR-0046); its logic is in [`crate::serve`].

pub mod clone;

pub mod extensions;
pub mod import;
pub mod navigation;
pub mod sync;
