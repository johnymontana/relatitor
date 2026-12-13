//! Basemap: the Natural Earth tiers the Map lens draws under its points, read
//! and chosen by zoom, with no UI (`docs/design/basemap.md`).
//!
//! A tier is one file in the project's own RBT1 format, layout version 1
//! (ADR-0055): every layer of the tier shares one table of arcs, so a border
//! two features share is stored once; coordinates are integers on a fixed
//! grid in degrees, stored as zigzag varint deltas; attributes are columns.
//! The files are not compressed, so the reader needs only the standard
//! library. [`rbt`] has the byte layout and the reader, and [`model`] the
//! plain layers and features a tier resolves into. [`projection`] and
//! [`viewport`] are the Web Mercator projection and the map's viewport (#48).
pub mod model;
pub mod projection;
pub mod rbt;
mod varint;
pub mod viewport;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod write;

pub use model::{Feature, Kind, Layer, Tier};
pub use rbt::{
    Column, ColumnType, Geometry, MAGIC, ReadError, Reference, TopoLayer, Topology, VERSION, Value,
    load, read,
};
