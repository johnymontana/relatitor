//! Basemap: the Natural Earth tiers the Map lens draws under its points, read
//! and chosen by zoom, with no UI (`docs/design/basemap.md`).
//!
//! A tier is one file in the project's own RBT1 format, layout version 1
//! (ADR-0055): every layer of the tier shares one table of arcs, so a border
//! two features share is stored once; coordinates are integers on a fixed
//! grid in degrees, stored as zigzag varint deltas; attributes are columns.
//! The files are not compressed, so the reader needs only the standard
//! library. [`rbt`] defines the byte layout and reads each tier. The private
//! `varint` module provides its byte cursor and decodes LEB128 and zigzag
//! integers. [`model`] holds the layers and features a tier resolves into.
//! In test builds, `tests` checks the reader against the encoder in `write`.
//!
//! [`projection`] and [`viewport`] are the Web Mercator projection and the
//! map's viewport (#48).
//! [`tiers`], [`cull`], [`simplify`], [`outline`], [`geometry`], [`labels`]
//! and [`scale`] are what the map element needs to draw the tiers (#333):
//! the tier for a zoom, culling to the view, simplifying in screen space, the
//! border lines, the cached geometry and its frame, label placement and the
//! scale bar.
pub mod cull;
pub mod geometry;
pub mod labels;
pub mod model;
pub mod names;
pub mod outline;
pub mod projection;
pub mod rbt;
pub mod regions;
pub mod scale;
pub mod simplify;
pub mod tiers;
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
