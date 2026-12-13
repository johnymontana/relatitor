//! The reader of RBT1 tier files, layout version 1 (ADR-0055). Std only.
//!
//! One file holds one tier. Every layer of the tier shares one table of arcs,
//! so a border two features (or two layers) share is stored once. All numbers
//! are LEB128 varints; signed ones are zigzag encoded.
//!
//! ```text
//! magic "RBT1", version u8 (1)
//! grid  f64 little-endian: the coordinate step in degrees; a coordinate is
//!       (lon + 180) / grid and (lat + 90) / grid, rounded to an integer
//! strings: count, then each as byte length and UTF-8 bytes
//! arcs: count, then each as a point count and that many (dx, dy) pairs;
//!       deltas run on from the previous point, across arcs
//! layers: count, then each:
//!   name (string index), kind u8 (0 point, 1 line, 2 polygon)
//!   columns: count, then each as name (string index) and type u8
//!            (0 string, 1 integer, 2 tenths)
//!   features: count, then each feature's geometry:
//!     point:   count, then (dx, dy) pairs running on through the layer
//!     line:    part count; each part: arc count, then arc references
//!     polygon: polygon count; each: ring count; each ring: arc count, refs
//!     An arc reference r means arc r forwards, or arc !r (that is -r - 1)
//!     backwards; each is stored as the difference from the layer's previous
//!     reference.
//!   then each column's value for every feature: 0 is null; otherwise a
//!   string index + 1, zigzag(integer) + 1, or zigzag(round(value * 10)) + 1
//! ```
//!
//! The file comes from the app bundle, but the reader treats it as untrusted:
//! it never panics, never allocates for a count the rest of the file cannot
//! hold, checks every arc reference and string index, and refuses bytes after
//! the last layer.

use std::fmt;

use super::model::{Feature, Kind, Layer, Tier, bbox_of};
use super::varint::{Cursor, unzigzag};

/// The first four bytes of every tier file.
pub const MAGIC: &[u8; 4] = b"RBT1";
/// The layout version this reader reads. A file of another version is refused
/// with [`ReadError::Version`].
pub const VERSION: u8 = 1;

/// How a column's values are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    /// An index into the string table.
    Str = 0,
    /// A signed integer.
    Int = 1,
    /// A number to one decimal place, stored as tenths.
    Tenths = 2,
}

/// One feature's geometry, still topological.
#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    /// Points in grid units.
    Points(Vec<[i32; 2]>),
    /// Each part of a (multi)line, as arc references.
    Lines(Vec<Vec<i64>>),
    /// Each polygon's rings, as arc references.
    Polygons(Vec<Vec<Vec<i64>>>),
}

/// One attribute column of a layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    /// Index of the column's name in [`Topology::strings`].
    pub name: u32,
    pub ty: ColumnType,
    /// Raw stored values, one per feature: 0 is null. [`Topology::value`]
    /// decodes one.
    pub values: Vec<u64>,
}

/// One layer of a decoded file.
#[derive(Debug, Clone, PartialEq)]
pub struct TopoLayer {
    /// Index of the layer's name in [`Topology::strings`].
    pub name: u32,
    pub kind: Kind,
    pub columns: Vec<Column>,
    /// One per feature. Every geometry has the layer's kind.
    pub geometries: Vec<Geometry>,
}

/// A decoded file, still topological: arcs in grid units, features as arc
/// references.
#[derive(Debug, Clone, PartialEq)]
pub struct Topology {
    /// The coordinate step in degrees.
    pub grid: f64,
    pub strings: Vec<String>,
    /// Every arc's points, end to end; arc `i` is
    /// `points[starts[i]..starts[i + 1]]`.
    pub points: Vec<[i32; 2]>,
    /// One more entry than there are arcs; `[0]` when there are none.
    pub starts: Vec<u32>,
    pub layers: Vec<TopoLayer>,
}

/// One decoded column value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value<'a> {
    Str(&'a str),
    Int(i64),
    /// The stored tenths, divided by ten.
    Tenths(f64),
}

/// What a bad reference pointed past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reference {
    /// An arc reference past the arc table.
    Arc,
    /// A string index past the string table.
    String,
}

/// Why a file was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    /// The file does not start with [`MAGIC`].
    BadMagic,
    /// The file is of a layout version this reader does not read.
    Version(u8),
    /// The file ends early, or a count is larger than the rest of the file.
    Truncated,
    /// A varint is longer than a 64-bit number allows.
    BadVarint,
    /// The grid is not a finite number above zero.
    BadGrid,
    /// A string is not valid UTF-8.
    BadUtf8,
    /// An arc reference or string index points past its table.
    BadReference(Reference),
    /// A coordinate does not fit in 32 bits.
    CoordinateOverflow,
    /// The arcs hold more points than a 32-bit start can address.
    TooManyPoints,
    /// A layer kind other than 0, 1 or 2.
    BadKind(u8),
    /// A column type other than 0, 1 or 2.
    BadColumnType(u8),
    /// Bytes follow the last layer.
    TrailingBytes,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::BadMagic => write!(f, "not an RBT1 tier file"),
            ReadError::Version(v) => write!(f, "unsupported tier layout version {v}"),
            ReadError::Truncated => write!(f, "the tier file ends early"),
            ReadError::BadVarint => write!(f, "a number in the tier file is too long"),
            ReadError::BadGrid => write!(f, "the tier file's grid is not a positive number"),
            ReadError::BadUtf8 => write!(f, "a string in the tier file is not UTF-8"),
            ReadError::BadReference(Reference::Arc) => {
                write!(f, "an arc reference in the tier file is out of range")
            }
            ReadError::BadReference(Reference::String) => {
                write!(f, "a string index in the tier file is out of range")
            }
            ReadError::CoordinateOverflow => {
                write!(f, "a coordinate in the tier file is out of range")
            }
            ReadError::TooManyPoints => write!(f, "the tier file has too many points"),
            ReadError::BadKind(k) => write!(f, "unknown layer kind {k} in the tier file"),
            ReadError::BadColumnType(t) => {
                write!(f, "unknown column type {t} in the tier file")
            }
            ReadError::TrailingBytes => write!(f, "bytes follow the last layer of the tier file"),
        }
    }
}

impl std::error::Error for ReadError {}

/// Adds a delta to a running coordinate, refusing overflow.
fn step(at: &mut i64, delta: i64) -> Result<i32, ReadError> {
    *at = at.checked_add(delta).ok_or(ReadError::CoordinateOverflow)?;
    i32::try_from(*at).map_err(|_| ReadError::CoordinateOverflow)
}

fn point(c: &mut Cursor, x: &mut i64, y: &mut i64) -> Result<[i32; 2], ReadError> {
    let dx = c.i()?;
    let dy = c.i()?;
    Ok([step(x, dx)?, step(y, dy)?])
}

fn start(points: &[[i32; 2]]) -> Result<u32, ReadError> {
    u32::try_from(points.len()).map_err(|_| ReadError::TooManyPoints)
}

/// The arc an arc reference names, if it is below `arc_count`.
fn arc_index(r: i64, arc_count: usize) -> Option<usize> {
    let index = if r >= 0 { r } else { !r };
    usize::try_from(index).ok().filter(|&i| i < arc_count)
}

/// Decodes a file into its topology.
pub fn read(bytes: &[u8]) -> Result<Topology, ReadError> {
    let mut c = Cursor::new(bytes);
    if c.take(4)? != MAGIC {
        return Err(ReadError::BadMagic);
    }
    let version = c.u8()?;
    if version != VERSION {
        return Err(ReadError::Version(version));
    }
    let grid = f64::from_le_bytes(c.array::<8>()?);
    if !(grid.is_finite() && grid > 0.0) {
        return Err(ReadError::BadGrid);
    }

    let n = c.count()?;
    let mut strings = Vec::with_capacity(n);
    for _ in 0..n {
        let len = c.count()?;
        let s = std::str::from_utf8(c.take(len)?).map_err(|_| ReadError::BadUtf8)?;
        strings.push(s.to_owned());
    }
    let string_count = strings.len();
    let string_index = |v: u64| -> Result<u32, ReadError> {
        match u32::try_from(v) {
            Ok(i) if (i as usize) < string_count => Ok(i),
            _ => Err(ReadError::BadReference(Reference::String)),
        }
    };

    let arc_count = c.count()?;
    let mut starts = Vec::with_capacity(arc_count + 1);
    let mut points = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    for _ in 0..arc_count {
        starts.push(start(&points)?);
        let n = c.count()?;
        points.reserve(n);
        for _ in 0..n {
            points.push(point(&mut c, &mut x, &mut y)?);
        }
    }
    starts.push(start(&points)?);

    let arc_refs = |prev: &mut i64, c: &mut Cursor| -> Result<Vec<i64>, ReadError> {
        let n = c.count()?;
        let mut refs = Vec::with_capacity(n);
        for _ in 0..n {
            *prev = prev
                .checked_add(c.i()?)
                .ok_or(ReadError::BadReference(Reference::Arc))?;
            if arc_index(*prev, arc_count).is_none() {
                return Err(ReadError::BadReference(Reference::Arc));
            }
            refs.push(*prev);
        }
        Ok(refs)
    };

    let layer_count = c.count()?;
    let mut layers = Vec::with_capacity(layer_count);
    for _ in 0..layer_count {
        let name = string_index(c.u()?)?;
        let kind = match c.u8()? {
            0 => Kind::Point,
            1 => Kind::Line,
            2 => Kind::Polygon,
            k => return Err(ReadError::BadKind(k)),
        };
        let ncols = c.count()?;
        let mut columns = Vec::with_capacity(ncols);
        for _ in 0..ncols {
            let name = string_index(c.u()?)?;
            let ty = match c.u8()? {
                0 => ColumnType::Str,
                1 => ColumnType::Int,
                2 => ColumnType::Tenths,
                t => return Err(ReadError::BadColumnType(t)),
            };
            columns.push(Column {
                name,
                ty,
                values: Vec::new(),
            });
        }
        let nfeat = c.count()?;
        let mut geometries = Vec::with_capacity(nfeat);
        let mut prev_ref = 0i64;
        let (mut px, mut py) = (0i64, 0i64);
        for _ in 0..nfeat {
            let g = match kind {
                Kind::Point => {
                    let n = c.count()?;
                    let mut pts = Vec::with_capacity(n);
                    for _ in 0..n {
                        pts.push(point(&mut c, &mut px, &mut py)?);
                    }
                    Geometry::Points(pts)
                }
                Kind::Line => {
                    let nparts = c.count()?;
                    let mut parts = Vec::with_capacity(nparts);
                    for _ in 0..nparts {
                        parts.push(arc_refs(&mut prev_ref, &mut c)?);
                    }
                    Geometry::Lines(parts)
                }
                Kind::Polygon => {
                    let npolys = c.count()?;
                    let mut polys = Vec::with_capacity(npolys);
                    for _ in 0..npolys {
                        let nrings = c.count()?;
                        let mut rings = Vec::with_capacity(nrings);
                        for _ in 0..nrings {
                            rings.push(arc_refs(&mut prev_ref, &mut c)?);
                        }
                        polys.push(rings);
                    }
                    Geometry::Polygons(polys)
                }
            };
            geometries.push(g);
        }
        for col in &mut columns {
            // Every value takes at least one byte.
            if nfeat > c.remaining() {
                return Err(ReadError::Truncated);
            }
            col.values.reserve(nfeat);
            for _ in 0..nfeat {
                let v = c.u()?;
                if col.ty == ColumnType::Str && v != 0 {
                    string_index(v - 1)?;
                }
                col.values.push(v);
            }
        }
        layers.push(TopoLayer {
            name,
            kind,
            columns,
            geometries,
        });
    }
    if !c.at_end() {
        return Err(ReadError::TrailingBytes);
    }
    Ok(Topology {
        grid,
        strings,
        points,
        starts,
        layers,
    })
}

impl Topology {
    /// The number of arcs.
    pub fn arc_count(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }

    /// Arc `index`'s points in grid units, or `None` past the arc table.
    pub fn arc(&self, index: usize) -> Option<&[[i32; 2]]> {
        let from = *self.starts.get(index)? as usize;
        let to = *self.starts.get(index.checked_add(1)?)? as usize;
        self.points.get(from..to)
    }

    /// A point in grid units, in degrees.
    pub fn lon_lat(&self, p: [i32; 2]) -> [f64; 2] {
        [
            f64::from(p[0]) * self.grid - 180.0,
            f64::from(p[1]) * self.grid - 90.0,
        ]
    }

    /// Joins arc references into one path of degrees. Each arc after the
    /// first starts where the previous ended, so its first point is skipped.
    /// `None` if a reference is past the arc table.
    pub fn path(&self, refs: &[i64]) -> Option<Vec<[f64; 2]>> {
        let mut out = Vec::new();
        for (k, &r) in refs.iter().enumerate() {
            let skip = usize::from(k > 0);
            let a = self.arc(arc_index(r, self.arc_count())?)?;
            if r >= 0 {
                out.extend(a.iter().skip(skip).map(|&p| self.lon_lat(p)));
            } else {
                out.extend(a.iter().rev().skip(skip).map(|&p| self.lon_lat(p)));
            }
        }
        Some(out)
    }

    /// The name of a layer or column, from its string index.
    pub fn string(&self, index: u32) -> Option<&str> {
        self.strings.get(index as usize).map(String::as_str)
    }

    /// The layer's column of this name, if it has one.
    pub fn column<'a>(&self, layer: &'a TopoLayer, name: &str) -> Option<&'a Column> {
        layer
            .columns
            .iter()
            .find(|c| self.string(c.name) == Some(name))
    }

    /// Feature `feature`'s value in `column`: `None` when null, or when the
    /// feature or the string it names does not exist.
    pub fn value<'a>(&'a self, column: &Column, feature: usize) -> Option<Value<'a>> {
        let raw = column.values.get(feature)?.checked_sub(1)?;
        Some(match column.ty {
            ColumnType::Str => Value::Str(self.string(u32::try_from(raw).ok()?)?),
            ColumnType::Int => Value::Int(unzigzag(raw)),
            ColumnType::Tenths => Value::Tenths(unzigzag(raw) as f64 / 10.0),
        })
    }

    /// Resolves the topology into plain features in degrees. Fails only for a
    /// topology built or changed by hand whose references are out of range;
    /// one from [`read`] always resolves.
    pub fn to_tier(&self) -> Result<Tier, ReadError> {
        let bad_arc = ReadError::BadReference(Reference::Arc);
        let mut layers = Vec::with_capacity(self.layers.len());
        for l in &self.layers {
            let names = self.column(l, "name").filter(|c| c.ty == ColumnType::Str);
            let zooms = self.column(l, "mz").filter(|c| c.ty == ColumnType::Tenths);
            let mut features = Vec::with_capacity(l.geometries.len());
            for (i, g) in l.geometries.iter().enumerate() {
                let parts: Vec<Vec<[f64; 2]>> = match g {
                    Geometry::Points(pts) => pts.iter().map(|&p| vec![self.lon_lat(p)]).collect(),
                    Geometry::Lines(parts) => parts
                        .iter()
                        .map(|refs| self.path(refs).ok_or(bad_arc))
                        .collect::<Result<_, _>>()?,
                    Geometry::Polygons(polys) => polys
                        .iter()
                        .flatten()
                        .map(|refs| self.path(refs).ok_or(bad_arc))
                        .collect::<Result<_, _>>()?,
                };
                let name = match names.and_then(|c| self.value(c, i)) {
                    Some(Value::Str(s)) => Some(s.to_owned()),
                    _ => None,
                };
                let min_zoom = zooms
                    .and_then(|c| c.values.get(i))
                    .and_then(|v| v.checked_sub(1))
                    .map_or(0.0, |v| unzigzag(v) as f32 / 10.0);
                features.push(Feature {
                    bbox: bbox_of(&parts),
                    parts,
                    min_zoom,
                    name,
                });
            }
            layers.push(Layer {
                name: self
                    .string(l.name)
                    .ok_or(ReadError::BadReference(Reference::String))?
                    .to_owned(),
                kind: l.kind,
                features,
            });
        }
        Ok(Tier { layers })
    }
}

/// Decodes a file straight into plain features.
pub fn load(bytes: &[u8]) -> Result<Tier, ReadError> {
    read(bytes)?.to_tier()
}
