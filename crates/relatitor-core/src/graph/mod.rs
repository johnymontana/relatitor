//! The graph Rust owns and the messages that drive the graph page (ADR-0009).
//!
//! [`GraphModel`] holds what the graph surface shows: nodes and relationships by id,
//! each with its label, caption, colour slot and size, the selection and the pinned
//! positions. Every change goes through the model first; the model answers with the
//! [`bridge::ToPage`] command that shows the change, so the page never holds state that
//! Rust does not.
//!
//! [`bridge`] is the message set in both directions, versioned by
//! [`bridge::BRIDGE_VERSION`]. The page's copy of the schema is
//! `crates/relatitor/web/src/bridge.ts`; `bridge::samples` writes one example of every
//! message, and tests on both sides check the two agree.
//!
//! Element ids are strings. Relate's ids are 64-bit integers, and JavaScript numbers
//! lose precision above 2^53, so an id never travels as a number.
//!
//! This module has no UI dependency (ADR-0004). The transport, a web view, lives in
//! the app crate.

pub mod bridge;
#[cfg(not(target_arch = "wasm32"))]
pub mod explore;
mod model;
#[cfg(not(target_arch = "wasm32"))]
pub mod provenance;
#[cfg(not(target_arch = "wasm32"))]
pub mod result_view;
#[cfg(not(target_arch = "wasm32"))]
pub mod schema_view;
#[cfg(not(target_arch = "wasm32"))]
pub mod style;

pub use model::{
    DEFAULT_NODE_SIZE, GraphModel, GraphNode, GraphRelationship, LABEL_SLOTS, LabelSlots,
    ModelError, NodePosition, Point, Selection,
};
