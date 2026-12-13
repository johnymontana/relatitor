//! Reader for the spike's custom tier format, "RBT1". Std only.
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
use crate::model::{Feature, Kind, Layer, Tier, bbox_of};
use crate::varint::{Cursor, Truncated, unzigzag};

pub const MAGIC: &[u8; 4] = b"RBT1";
pub const VERSION: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    Str = 0,
    Int = 1,
    Tenths = 2,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Geometry {
    Points(Vec<[i32; 2]>),
    Lines(Vec<Vec<i64>>),
    Polygons(Vec<Vec<Vec<i64>>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: u32,
    pub ty: ColumnType,
    /// Raw stored values: 0 is null.
    pub values: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TopoLayer {
    pub name: u32,
    pub kind: Kind,
    pub columns: Vec<Column>,
    pub geometries: Vec<Geometry>,
}

/// A decoded file, still topological: arcs in grid units, features as arc
/// references.
#[derive(Debug, Clone, PartialEq)]
pub struct Topology {
    pub grid: f64,
    pub strings: Vec<String>,
    /// Every arc's points, end to end; arc i is points[starts[i]..starts[i+1]].
    pub points: Vec<[i32; 2]>,
    pub starts: Vec<u32>,
    pub layers: Vec<TopoLayer>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    BadMagic,
    Version(u8),
    Truncated,
    Invalid(&'static str),
}

impl From<Truncated> for ReadError {
    fn from(_: Truncated) -> Self {
        ReadError::Truncated
    }
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadError::BadMagic => write!(f, "not an RBT1 file"),
            ReadError::Version(v) => write!(f, "unsupported version {v}"),
            ReadError::Truncated => write!(f, "file ends early"),
            ReadError::Invalid(why) => write!(f, "invalid file: {why}"),
        }
    }
}

impl std::error::Error for ReadError {}

fn coord(v: i64) -> Result<i32, ReadError> {
    i32::try_from(v).map_err(|_| ReadError::Invalid("coordinate out of range"))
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
    let grid = f64::from_le_bytes(c.take(8)?.try_into().expect("8 bytes"));
    if !(grid.is_finite() && grid > 0.0) {
        return Err(ReadError::Invalid("grid"));
    }

    let n = c.count()?;
    let mut strings = Vec::with_capacity(n);
    for _ in 0..n {
        let len = c.count()?;
        let s = std::str::from_utf8(c.take(len)?)
            .map_err(|_| ReadError::Invalid("string is not UTF-8"))?;
        strings.push(s.to_owned());
    }
    let string_index = |v: u64| -> Result<u32, ReadError> {
        match u32::try_from(v) {
            Ok(i) if (i as usize) < strings.len() => Ok(i),
            _ => Err(ReadError::Invalid("string index")),
        }
    };

    let arc_count = c.count()?;
    let mut starts = Vec::with_capacity(arc_count + 1);
    let mut points = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    for _ in 0..arc_count {
        starts
            .push(u32::try_from(points.len()).map_err(|_| ReadError::Invalid("too many points"))?);
        let n = c.count()?;
        points.reserve(n);
        for _ in 0..n {
            x += c.i()?;
            y += c.i()?;
            points.push([coord(x)?, coord(y)?]);
        }
    }
    starts.push(u32::try_from(points.len()).map_err(|_| ReadError::Invalid("too many points"))?);

    let arc_ref = |prev: &mut i64, c: &mut Cursor| -> Result<i64, ReadError> {
        *prev += c.i()?;
        let index = if *prev >= 0 { *prev } else { !*prev };
        if index as usize >= arc_count {
            return Err(ReadError::Invalid("arc reference"));
        }
        Ok(*prev)
    };

    let layer_count = c.count()?;
    let mut layers = Vec::with_capacity(layer_count);
    for _ in 0..layer_count {
        let name = string_index(c.u()?)?;
        let kind = match c.u8()? {
            0 => Kind::Point,
            1 => Kind::Line,
            2 => Kind::Polygon,
            _ => return Err(ReadError::Invalid("layer kind")),
        };
        let ncols = c.count()?;
        let mut columns = Vec::with_capacity(ncols);
        for _ in 0..ncols {
            let name = string_index(c.u()?)?;
            let ty = match c.u8()? {
                0 => ColumnType::Str,
                1 => ColumnType::Int,
                2 => ColumnType::Tenths,
                _ => return Err(ReadError::Invalid("column type")),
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
                        px += c.i()?;
                        py += c.i()?;
                        pts.push([coord(px)?, coord(py)?]);
                    }
                    Geometry::Points(pts)
                }
                Kind::Line => {
                    let nparts = c.count()?;
                    let mut parts = Vec::with_capacity(nparts);
                    for _ in 0..nparts {
                        let n = c.count()?;
                        let mut refs = Vec::with_capacity(n);
                        for _ in 0..n {
                            refs.push(arc_ref(&mut prev_ref, &mut c)?);
                        }
                        parts.push(refs);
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
                            let n = c.count()?;
                            let mut refs = Vec::with_capacity(n);
                            for _ in 0..n {
                                refs.push(arc_ref(&mut prev_ref, &mut c)?);
                            }
                            rings.push(refs);
                        }
                        polys.push(rings);
                    }
                    Geometry::Polygons(polys)
                }
            };
            geometries.push(g);
        }
        for col in &mut columns {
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
        return Err(ReadError::Invalid("bytes after the last layer"));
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
    pub fn arc(&self, index: usize) -> &[[i32; 2]] {
        &self.points[self.starts[index] as usize..self.starts[index + 1] as usize]
    }

    fn lon_lat(&self, p: [i32; 2]) -> [f64; 2] {
        [
            f64::from(p[0]) * self.grid - 180.0,
            f64::from(p[1]) * self.grid - 90.0,
        ]
    }

    /// Joins arc references into one path of degrees. Each arc after the
    /// first starts where the previous ended, so its first point is skipped.
    pub fn path(&self, refs: &[i64]) -> Vec<[f64; 2]> {
        let mut out = Vec::new();
        for (k, &r) in refs.iter().enumerate() {
            let skip = usize::from(k > 0);
            if r >= 0 {
                let a = self.arc(r as usize);
                out.extend(a.iter().skip(skip).map(|&p| self.lon_lat(p)));
            } else {
                let a = self.arc(!r as usize);
                out.extend(a.iter().rev().skip(skip).map(|&p| self.lon_lat(p)));
            }
        }
        out
    }

    fn column<'a>(&self, layer: &'a TopoLayer, name: &str) -> Option<&'a Column> {
        layer
            .columns
            .iter()
            .find(|c| self.strings[c.name as usize] == name)
    }

    /// Resolves the topology into plain features in degrees.
    pub fn to_tier(&self) -> Tier {
        let mut layers = Vec::with_capacity(self.layers.len());
        for l in &self.layers {
            let names = self.column(l, "name").filter(|c| c.ty == ColumnType::Str);
            let zooms = self.column(l, "mz").filter(|c| c.ty == ColumnType::Tenths);
            let mut features = Vec::with_capacity(l.geometries.len());
            for (i, g) in l.geometries.iter().enumerate() {
                let parts: Vec<Vec<[f64; 2]>> = match g {
                    Geometry::Points(pts) => pts.iter().map(|&p| vec![self.lon_lat(p)]).collect(),
                    Geometry::Lines(parts) => parts.iter().map(|refs| self.path(refs)).collect(),
                    Geometry::Polygons(polys) => {
                        polys.iter().flatten().map(|refs| self.path(refs)).collect()
                    }
                };
                let name = names
                    .map(|c| c.values[i])
                    .filter(|&v| v != 0)
                    .map(|v| self.strings[v as usize - 1].clone());
                let min_zoom = zooms
                    .map(|c| c.values[i])
                    .filter(|&v| v != 0)
                    .map(|v| unzigzag(v - 1) as f32 / 10.0)
                    .unwrap_or(0.0);
                features.push(Feature {
                    bbox: bbox_of(&parts),
                    parts,
                    min_zoom,
                    name,
                });
            }
            layers.push(Layer {
                name: self.strings[l.name as usize].clone(),
                kind: l.kind,
                features,
            });
        }
        Tier { layers }
    }
}

/// Decodes a file straight into plain features.
pub fn load(bytes: &[u8]) -> Result<Tier, ReadError> {
    Ok(read(bytes)?.to_tier())
}
