//! The Operate tab's logic, with no UI (ADR-0040): one module per panel.
//!
//! - [`clone`]: back up and convert (issue #56), on the embedded engine's
//!   clone, the API behind `relate clone`.
//!
//! Serve (#332) runs the installed `relate` CLI through [`crate::cli`]
//! (ADR-0046) and will add its own module here.

pub mod clone;
