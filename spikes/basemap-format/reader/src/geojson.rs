//! Candidate (a): one GeoJSON FeatureCollection per layer, read with
//! serde_json (and flate2 when gzipped). The trial's format.
use serde_json::Value;

use crate::model::{Feature, Kind, Layer, Tier, bbox_of};
use crate::topojson::{kind_of, min_zoom, name};

fn pos(v: &Value) -> Result<[f64; 2], String> {
    let a = v.as_array().ok_or("position is not an array")?;
    match (
        a.first().and_then(Value::as_f64),
        a.get(1).and_then(Value::as_f64),
    ) {
        (Some(x), Some(y)) => Ok([x, y]),
        _ => Err("position is not two numbers".into()),
    }
}

fn line(v: &Value) -> Result<Vec<[f64; 2]>, String> {
    v.as_array()
        .ok_or("line is not an array")?
        .iter()
        .map(pos)
        .collect()
}

fn lines(v: &Value) -> Result<Vec<Vec<[f64; 2]>>, String> {
    v.as_array()
        .ok_or("lines are not an array")?
        .iter()
        .map(line)
        .collect()
}

/// Parses one layer's FeatureCollection.
pub fn load_layer(layer_name: &str, bytes: &[u8]) -> Result<Layer, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let feats = doc["features"].as_array().ok_or("no features")?;
    let mut kind = None;
    let mut features = Vec::with_capacity(feats.len());
    for f in feats {
        let g = &f["geometry"];
        let ty = g["type"].as_str().unwrap_or("");
        let c = &g["coordinates"];
        let parts = match ty {
            "Point" => vec![vec![pos(c)?]],
            "MultiPoint" => line(c)?.into_iter().map(|p| vec![p]).collect(),
            "LineString" => vec![line(c)?],
            "MultiLineString" | "Polygon" => lines(c)?,
            "MultiPolygon" => {
                let mut rings = Vec::new();
                for p in c.as_array().ok_or("bad MultiPolygon")? {
                    rings.extend(lines(p)?);
                }
                rings
            }
            _ => Vec::new(),
        };
        kind = kind.or(kind_of(ty));
        let props = &f["properties"];
        features.push(Feature {
            bbox: bbox_of(&parts),
            parts,
            min_zoom: min_zoom(props),
            name: name(props),
        });
    }
    Ok(Layer {
        name: layer_name.to_owned(),
        kind: kind.unwrap_or(Kind::Polygon),
        features,
    })
}

/// Parses a tier from (layer name, bytes) pairs.
pub fn load(files: &[(String, Vec<u8>)]) -> Result<Tier, String> {
    let layers = files
        .iter()
        .map(|(n, b)| load_layer(n, b))
        .collect::<Result<_, _>>()?;
    Ok(Tier { layers })
}
