//! The Relate engine, embedded in process (ADR-0005).
//!
//! The engine is the `relate` crate from crates.io, pinned to an exact
//! version in `Cargo.toml`. Cold store metadata (what `relate info` prints)
//! comes from `relate-storage`, pinned to the same version. The entry points
//! this crate uses, and the gaps against the CLI, are listed in
//! `docs/architecture.md`, "Engine". Sessions are built on top of this in a
//! later issue; `tests/engine_spike.rs` proves each entry point.

// The library links the engine now; the session code that calls it comes with
// the sessions issue. Until then these keep the dependencies counted as used.
use relate as _;
use relate_storage as _;

/// The engine version compiled into this build. The status bar shows it, and
/// a store written by a newer engine is reported against it (ADR-0005).
///
/// The `relate` crate exposes no version constant, so this is kept equal to
/// the pin in `Cargo.toml`. A test fails if `Cargo.lock` resolves another
/// version.
pub const ENGINE_VERSION: &str = "1.6.0";
