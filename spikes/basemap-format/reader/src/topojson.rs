//! Candidate (b): TopoJSON as mapshaper writes it, quantized or not, read
//! with serde_json (and flate2 when gzipped).
use serde_json::Value;

use crate::model::{Feature, Kind, Layer, Tier, bbox_of};

pub type Arcs = Vec<Vec<[f64; 2]>>;

/// A quantized file's transform: scale, then translate.
pub type Scale = ([f64; 2], [f64; 2]);

fn xy(v: &Value) -> Result<[f64; 2], String> {
    let a = v.as_array().ok_or("position is not an array")?;
    match (
        a.first().and_then(Value::as_f64),
        a.get(1).and_then(Value::as_f64),
    ) {
        (Some(x), Some(y)) => Ok([x, y]),
        _ => Err("position is not two numbers".into()),
    }
}

/// The transform of a quantized file: scale and translate.
pub fn transform(topo: &Value) -> Result<Option<Scale>, String> {
    match topo.get("transform") {
        None | Some(Value::Null) => Ok(None),
        Some(t) => Ok(Some((xy(&t["scale"])?, xy(&t["translate"])?))),
    }
}

/// Every arc in absolute coordinates (degrees).
pub fn arcs(topo: &Value) -> Result<Arcs, String> {
    let tf = transform(topo)?;
    let list = topo["arcs"].as_array().ok_or("no arcs")?;
    let mut out = Vec::with_capacity(list.len());
    for arc in list {
        let pts = arc.as_array().ok_or("arc is not an array")?;
        let mut v = Vec::with_capacity(pts.len());
        let (mut x, mut y) = (0.0, 0.0);
        for p in pts {
            let [a, b] = xy(p)?;
            match tf {
                // Quantized arcs are delta encoded.
                Some((s, t)) => {
                    x += a;
                    y += b;
                    v.push([x * s[0] + t[0], y * s[1] + t[1]]);
                }
                None => v.push([a, b]),
            }
        }
        out.push(v);
    }
    Ok(out)
}

/// A point's coordinates (not delta encoded, even when quantized).
pub fn point(topo_tf: Option<Scale>, v: &Value) -> Result<[f64; 2], String> {
    let [a, b] = xy(v)?;
    Ok(match topo_tf {
        Some((s, t)) => [a * s[0] + t[0], b * s[1] + t[1]],
        None => [a, b],
    })
}

pub fn arc_refs(v: &Value) -> Result<Vec<i64>, String> {
    v.as_array()
        .ok_or("arc list is not an array")?
        .iter()
        .map(|r| {
            r.as_i64()
                .ok_or_else(|| "arc reference is not an integer".to_string())
        })
        .collect()
}

pub fn join(arcs: &Arcs, refs: &[i64]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for (k, &r) in refs.iter().enumerate() {
        let skip = usize::from(k > 0);
        if r >= 0 {
            out.extend(arcs[r as usize].iter().skip(skip).copied());
        } else {
            out.extend(arcs[!r as usize].iter().rev().skip(skip).copied());
        }
    }
    out
}

pub fn kind_of(geometry_type: &str) -> Option<Kind> {
    match geometry_type {
        "Point" | "MultiPoint" => Some(Kind::Point),
        "LineString" | "MultiLineString" => Some(Kind::Line),
        "Polygon" | "MultiPolygon" => Some(Kind::Polygon),
        _ => None,
    }
}

pub fn min_zoom(props: &Value) -> f32 {
    props.get("mz").and_then(Value::as_f64).unwrap_or(0.0) as f32
}

pub fn name(props: &Value) -> Option<String> {
    props
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Parses a TopoJSON document into plain features.
pub fn load(bytes: &[u8]) -> Result<Tier, String> {
    let topo: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let arcs = arcs(&topo)?;
    let tf = transform(&topo)?;
    let objects = topo["objects"].as_object().ok_or("no objects")?;
    let mut layers = Vec::new();
    for (lname, obj) in objects {
        let geoms = obj["geometries"]
            .as_array()
            .ok_or("object has no geometries")?;
        let mut kind = None;
        let mut features = Vec::with_capacity(geoms.len());
        for g in geoms {
            let ty = g["type"].as_str().unwrap_or("");
            let parts: Vec<Vec<[f64; 2]>> = match ty {
                "Point" => vec![vec![point(tf, &g["coordinates"])?]],
                "MultiPoint" => g["coordinates"]
                    .as_array()
                    .ok_or("bad MultiPoint")?
                    .iter()
                    .map(|p| point(tf, p).map(|p| vec![p]))
                    .collect::<Result<_, _>>()?,
                "LineString" => vec![join(&arcs, &arc_refs(&g["arcs"])?)],
                "MultiLineString" | "Polygon" => g["arcs"]
                    .as_array()
                    .ok_or("bad arcs")?
                    .iter()
                    .map(|p| arc_refs(p).map(|r| join(&arcs, &r)))
                    .collect::<Result<_, _>>()?,
                "MultiPolygon" => {
                    let mut rings = Vec::new();
                    for poly in g["arcs"].as_array().ok_or("bad arcs")? {
                        for ring in poly.as_array().ok_or("bad polygon")? {
                            rings.push(join(&arcs, &arc_refs(ring)?));
                        }
                    }
                    rings
                }
                _ => Vec::new(),
            };
            kind = kind.or(kind_of(ty));
            let props = &g["properties"];
            features.push(Feature {
                bbox: bbox_of(&parts),
                parts,
                min_zoom: min_zoom(props),
                name: name(props),
            });
        }
        layers.push(Layer {
            name: lname.clone(),
            kind: kind.unwrap_or(Kind::Polygon),
            features,
        });
    }
    Ok(Tier { layers })
}
