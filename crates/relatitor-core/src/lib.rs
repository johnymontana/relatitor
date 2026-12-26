//! Relatitor's core: everything that is not drawn on screen.
//!
//! This crate has no dependency on GPUI, wry or any windowing crate (ADR-0004).
//! The interface crate, `relatitor`, asks it for data and for parameterized
//! statements. Services are added here as modules, one per area: see the
//! "Layers" section of `docs/architecture.md`.

#[cfg(not(target_arch = "wasm32"))]
pub mod about;
pub mod across;
#[cfg(not(target_arch = "wasm32"))]
pub mod ask;
#[cfg(not(target_arch = "wasm32"))]
pub mod basemap;
#[cfg(not(target_arch = "wasm32"))]
pub mod catalog;
#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
#[cfg(not(target_arch = "wasm32"))]
pub mod cypher;
#[cfg(not(target_arch = "wasm32"))]
pub mod edit;
pub mod engine;
#[cfg(not(target_arch = "wasm32"))]
pub mod explore;
#[cfg(not(target_arch = "wasm32"))]
pub mod fleet;
pub mod geo;
pub mod graph;
#[cfg(not(target_arch = "wasm32"))]
pub mod images;
#[cfg(not(target_arch = "wasm32"))]
pub mod inspect;
mod matrix;
#[cfg(not(target_arch = "wasm32"))]
pub mod model;
#[cfg(not(target_arch = "wasm32"))]
pub mod ontology;
#[cfg(not(target_arch = "wasm32"))]
pub mod operate;
#[cfg(not(target_arch = "wasm32"))]
pub mod provider;
#[cfg(not(target_arch = "wasm32"))]
pub mod query;
pub mod result;
#[cfg(not(target_arch = "wasm32"))]
pub mod search;
#[cfg(not(target_arch = "wasm32"))]
pub mod serve;
pub mod session;
#[cfg(not(target_arch = "wasm32"))]
pub mod settings;
#[cfg(not(target_arch = "wasm32"))]
pub mod shell;
#[cfg(not(target_arch = "wasm32"))]
mod store;
#[cfg(not(target_arch = "wasm32"))]
mod vault;
pub mod vectors;

#[cfg(target_arch = "wasm32")]
pub mod cypher {
    mod quote;
    mod tokenize;
    pub use quote::quote_name;
    pub use tokenize::*;
}
#[cfg(target_arch = "wasm32")]
pub mod explore {
    pub mod projection;
}

#[cfg(target_arch = "wasm32")]
pub mod inspect {
    pub mod statements;
}

pub mod viewer;

// Only the three read-only tabs are built for the browser. A surface keeps
// its per-tab viewport and settled node positions exactly as on desktop.
#[cfg(target_arch = "wasm32")]
pub mod shell {
    mod viewports;
    pub use viewports::{Viewport, Viewports};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
    pub enum DatabaseTab {
        #[default]
        Overview,
        Query,
        Explore,
    }
}

#[cfg(target_arch = "wasm32")]
#[path = "settings/guardrails.rs"]
pub mod settings;

#[cfg(target_arch = "wasm32")]
#[path = "catalog/browser.rs"]
pub mod catalog;

#[cfg(target_arch = "wasm32")]
pub mod query {
    mod params;
    pub use params::*;
}
