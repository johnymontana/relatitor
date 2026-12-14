//! Relatitor's core: everything that is not drawn on screen.
//!
//! This crate has no dependency on GPUI, wry or any windowing crate (ADR-0004).
//! The interface crate, `relatitor`, asks it for data and for parameterized
//! statements. Services are added here as modules, one per area: see the
//! "Layers" section of `docs/architecture.md`.

pub mod about;
pub mod ask;
pub mod basemap;
pub mod catalog;
pub mod cli;
pub mod cypher;
pub mod edit;
pub mod engine;
pub mod explore;
pub mod fleet;
pub mod geo;
pub mod graph;
pub mod inspect;
pub mod model;
pub mod ontology;
pub mod operate;
pub mod provider;
pub mod query;
pub mod result;
pub mod search;
pub mod serve;
pub mod session;
pub mod settings;
pub mod shell;
mod vault;
pub mod vectors;
