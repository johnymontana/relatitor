//! The converter: mapshaper's TopoJSON in, an RBT1 file out (see rbt.rs for
//! the layout). Build time only, so it may use serde_json.
use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use crate::model::Kind;
use crate::rbt::{ColumnType, MAGIC, VERSION};
use crate::topojson::{self, Scale, kind_of};
use crate::varint::{put_i, put_u, zigzag};

#[derive(Debug, Clone)]
pub struct Options {
    /// Coordinate step in degrees.
    pub grid: f64,
    /// Only these layers, in this order; all layers when None.
    pub layers: Option<Vec<String>>,
}

#[derive(Debug, Default, Clone)]
pub struct Report {
    pub header_and_strings: usize,
    pub arcs: usize,
    pub arc_count: usize,
    pub point_count: usize,
    /// (layer, features, bytes of geometry and attributes)
    pub layers: Vec<(String, usize, usize)>,
    pub total: usize,
}

struct Strings {
    list: Vec<String>,
    index: HashMap<String, u32>,
}

impl Strings {
    fn id(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.index.get(s) {
            return i;
        }
        let i = self.list.len() as u32;
        self.list.push(s.to_owned());
        self.index.insert(s.to_owned(), i);
        i
    }
}

enum Geom {
    Points(Vec<[f64; 2]>),
    Lines(Vec<Vec<i64>>),
    Polygons(Vec<Vec<Vec<i64>>>),
    Empty,
}

fn refs_of(v: &Value) -> Result<Vec<Vec<i64>>, String> {
    v.as_array()
        .ok_or("bad arcs")?
        .iter()
        .map(topojson::arc_refs)
        .collect()
}

fn geometry(tf: Option<Scale>, g: &Value) -> Result<Geom, String> {
    Ok(match g["type"].as_str().unwrap_or("") {
        "Point" => Geom::Points(vec![topojson::point(tf, &g["coordinates"])?]),
        "MultiPoint" => Geom::Points(
            g["coordinates"]
                .as_array()
                .ok_or("bad MultiPoint")?
                .iter()
                .map(|p| topojson::point(tf, p))
                .collect::<Result<_, _>>()?,
        ),
        "LineString" => Geom::Lines(vec![topojson::arc_refs(&g["arcs"])?]),
        "MultiLineString" => Geom::Lines(refs_of(&g["arcs"])?),
        "Polygon" => Geom::Polygons(vec![refs_of(&g["arcs"])?]),
        "MultiPolygon" => Geom::Polygons(
            g["arcs"]
                .as_array()
                .ok_or("bad MultiPolygon")?
                .iter()
                .map(refs_of)
                .collect::<Result<_, _>>()?,
        ),
        _ => Geom::Empty,
    })
}

fn quantize(p: [f64; 2], grid: f64) -> [i64; 2] {
    [
        ((p[0] + 180.0) / grid).round() as i64,
        ((p[1] + 90.0) / grid).round() as i64,
    ]
}

fn column_type(name: &str, values: &[&Value]) -> ColumnType {
    if name == "mz" {
        return ColumnType::Tenths;
    }
    let all_int = values
        .iter()
        .all(|v| v.is_null() || v.as_f64().is_some_and(|f| f.fract() == 0.0));
    let any = values.iter().any(|v| !v.is_null());
    if any && all_int {
        ColumnType::Int
    } else {
        ColumnType::Str
    }
}

fn value_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        other => Some(other.to_string()),
    }
}

/// Converts a TopoJSON document.
pub fn convert(topo: &Value, opts: &Options) -> Result<(Vec<u8>, Report), String> {
    let arcs = topojson::arcs(topo)?;
    let tf = topojson::transform(topo)?;
    let objects = topo["objects"].as_object().ok_or("no objects")?;
    let names: Vec<String> = match &opts.layers {
        Some(l) => l.clone(),
        None => objects.keys().cloned().collect(),
    };

    // Geometry of each chosen layer, and the arcs they use, numbered in the
    // order first used so that references stay close together.
    let mut layers = Vec::new();
    let mut remap: HashMap<usize, i64> = HashMap::new();
    let mut order: Vec<usize> = Vec::new();
    let mut use_arc = |r: i64| -> i64 {
        let old = if r >= 0 { r as usize } else { !r as usize };
        let new = *remap.entry(old).or_insert_with(|| {
            order.push(old);
            order.len() as i64 - 1
        });
        if r >= 0 { new } else { !new }
    };
    for lname in &names {
        let obj = objects
            .get(lname)
            .ok_or_else(|| format!("no layer {lname}"))?;
        let gs = obj["geometries"]
            .as_array()
            .ok_or("layer has no geometries")?;
        let mut kind = None;
        let mut geoms = Vec::with_capacity(gs.len());
        let mut props = Vec::with_capacity(gs.len());
        for g in gs {
            kind = kind.or(kind_of(g["type"].as_str().unwrap_or("")));
            let mut geom = geometry(tf, g)?;
            match &mut geom {
                Geom::Lines(parts) => parts.iter_mut().flatten().for_each(|r| *r = use_arc(*r)),
                Geom::Polygons(polys) => polys
                    .iter_mut()
                    .flatten()
                    .flatten()
                    .for_each(|r| *r = use_arc(*r)),
                _ => {}
            }
            geoms.push(geom);
            props.push(&g["properties"]);
        }
        layers.push((lname.clone(), kind.unwrap_or(Kind::Polygon), geoms, props));
    }
    let mut out = Vec::new();
    let mut report = Report::default();
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&opts.grid.to_le_bytes());

    // Strings: layer names, column names, string values.
    let mut strings = Strings {
        list: Vec::new(),
        index: HashMap::new(),
    };
    let mut layer_columns = Vec::new();
    for (lname, _, _, props) in &layers {
        strings.id(lname);
        let keys: BTreeSet<&str> = props
            .iter()
            .filter_map(|p| p.as_object())
            .flat_map(|o| o.keys().map(String::as_str))
            .collect();
        let mut cols = Vec::new();
        for k in keys {
            let vals: Vec<&Value> = props
                .iter()
                .map(|p| p.get(k).unwrap_or(&Value::Null))
                .collect();
            let ty = column_type(k, &vals);
            strings.id(k);
            if ty == ColumnType::Str {
                for v in &vals {
                    if let Some(s) = value_text(v) {
                        strings.id(&s);
                    }
                }
            }
            cols.push((k.to_owned(), ty, vals));
        }
        layer_columns.push(cols);
    }
    put_u(&mut out, strings.list.len() as u64);
    for s in &strings.list {
        put_u(&mut out, s.len() as u64);
        out.extend_from_slice(s.as_bytes());
    }
    report.header_and_strings = out.len();

    // Arcs, quantized, with repeated points dropped.
    let start = out.len();
    put_u(&mut out, order.len() as u64);
    let (mut px, mut py) = (0i64, 0i64);
    for &old in &order {
        let mut q: Vec<[i64; 2]> = Vec::with_capacity(arcs[old].len());
        for &p in &arcs[old] {
            let p = quantize(p, opts.grid);
            if q.last() != Some(&p) {
                q.push(p);
            }
        }
        if q.len() == 1 {
            q.push(q[0]);
        }
        put_u(&mut out, q.len() as u64);
        for p in &q {
            put_i(&mut out, p[0] - px);
            put_i(&mut out, p[1] - py);
            px = p[0];
            py = p[1];
        }
        report.point_count += q.len();
    }
    report.arc_count = order.len();
    report.arcs = out.len() - start;

    // Layers.
    put_u(&mut out, layers.len() as u64);
    for ((lname, kind, geoms, _), cols) in layers.iter().zip(&layer_columns) {
        let start = out.len();
        put_u(&mut out, u64::from(strings.id(lname)));
        out.push(match kind {
            Kind::Point => 0,
            Kind::Line => 1,
            Kind::Polygon => 2,
        });
        put_u(&mut out, cols.len() as u64);
        for (k, ty, _) in cols {
            put_u(&mut out, u64::from(strings.id(k)));
            out.push(*ty as u8);
        }
        put_u(&mut out, geoms.len() as u64);
        let mut prev = 0i64;
        let (mut px, mut py) = (0i64, 0i64);
        let mut put_refs = |out: &mut Vec<u8>, refs: &[i64]| {
            put_u(out, refs.len() as u64);
            for &r in refs {
                put_i(out, r - prev);
                prev = r;
            }
        };
        for g in geoms {
            match (kind, g) {
                (Kind::Point, Geom::Points(pts)) => {
                    put_u(&mut out, pts.len() as u64);
                    for &p in pts {
                        let q = quantize(p, opts.grid);
                        put_i(&mut out, q[0] - px);
                        put_i(&mut out, q[1] - py);
                        px = q[0];
                        py = q[1];
                    }
                }
                (Kind::Line, Geom::Lines(parts)) => {
                    put_u(&mut out, parts.len() as u64);
                    for p in parts {
                        put_refs(&mut out, p);
                    }
                }
                (Kind::Polygon, Geom::Polygons(polys)) => {
                    put_u(&mut out, polys.len() as u64);
                    for rings in polys {
                        put_u(&mut out, rings.len() as u64);
                        for ring in rings {
                            put_refs(&mut out, ring);
                        }
                    }
                }
                (_, Geom::Empty) => put_u(&mut out, 0),
                _ => return Err(format!("layer {lname} mixes geometry kinds")),
            }
        }
        for (_, ty, vals) in cols {
            for v in vals {
                let raw = match ty {
                    ColumnType::Str => value_text(v).map_or(0, |s| u64::from(strings.id(&s)) + 1),
                    ColumnType::Int => v.as_f64().map_or(0, |f| zigzag(f as i64) + 1),
                    ColumnType::Tenths => v
                        .as_f64()
                        .map_or(0, |f| zigzag((f * 10.0).round() as i64) + 1),
                };
                put_u(&mut out, raw);
            }
        }
        report
            .layers
            .push((lname.clone(), geoms.len(), out.len() - start));
    }
    report.total = out.len();
    Ok((out, report))
}
