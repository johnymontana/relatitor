//! The Relate engine, embedded in process (ADR-0005).
//!
//! The engine is the `relate` crate from crates.io, pinned to an exact
//! version in `Cargo.toml`. Cold store metadata (what `relate info` prints)
//! comes from `relate-storage`, pinned to the same version. The entry points
//! this crate uses, and the gaps against the CLI, are listed in
//! `docs/architecture.md`, "Engine". Sessions are built on top of this in a
//! later issue; `tests/engine_spike.rs` proves each entry point.
//!
//! [`convert`] turns the engine's results into the app's result model,
//! [`crate::result`].

pub mod convert;

// The cold metadata read comes with the fleet issues. Until then this keeps
// the dependency counted as used.
use relate_storage as _;

/// The engine version compiled into this build. The status bar shows it, and
/// a store written by a newer engine is reported against it (ADR-0005).
///
/// The `relate` crate exposes no version constant, so this is kept equal to
/// the pin in `Cargo.toml`. A test fails if `Cargo.lock` resolves another
/// version.
pub const ENGINE_VERSION: &str = "1.6.0";
