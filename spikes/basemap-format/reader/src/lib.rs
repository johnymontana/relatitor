//! Basemap tier format spike (issue #46).
//!
//! - `varint`, `model`, `rbt`: the custom format's reader. Std only.
//! - `write`: the converter from mapshaper's TopoJSON to the custom format.
//! - `geojson`, `topojson`: readers of the other candidates (serde_json).
//! - `draw`: the drawing proxy (tiny-skia).
pub mod draw;
pub mod geojson;
pub mod model;
pub mod rbt;
pub mod topojson;
pub mod varint;
pub mod write;

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::model::Kind;
    use crate::rbt::{self, ReadError};
    use crate::write::{Options, convert};

    /// Two squares sharing one edge (arc 1), a line that reuses that edge
    /// backwards, and a point layer. Unquantized, as mapshaper writes it.
    fn sample() -> serde_json::Value {
        json!({
            "type": "Topology",
            "arcs": [
                [[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]],
                [[1.0, 0.0], [1.0, 1.0]],
                [[1.0, 0.0], [2.0, 0.0], [2.0, 1.0], [1.0, 1.0]]
            ],
            "objects": {
                "areas": {"type": "GeometryCollection", "geometries": [
                    {"type": "Polygon", "arcs": [[0, 1]], "properties": {"name": "West", "mz": 1.7, "code": "W"}},
                    {"type": "Polygon", "arcs": [[2, -2]], "properties": {"name": "East", "mz": 3, "code": null}},
                    {"type": null, "properties": {"name": "", "mz": null, "code": "X"}}
                ]},
                "border": {"type": "GeometryCollection", "geometries": [
                    {"type": "LineString", "arcs": [-2], "properties": {"mz": 2}}
                ]},
                "towns": {"type": "GeometryCollection", "geometries": [
                    {"type": "Point", "coordinates": [0.5, 0.5], "properties": {"name": "A", "pop": 1200}},
                    {"type": "MultiPoint", "coordinates": [[1.5, 0.5], [-179.99, -89.99]], "properties": {"name": "B", "pop": -3}}
                ]}
            }
        })
    }

    #[test]
    fn round_trip_keeps_geometry_and_attributes() {
        let (bytes, report) = convert(
            &sample(),
            &Options {
                grid: 0.01,
                layers: None,
            },
        )
        .unwrap();
        assert_eq!(report.total, bytes.len());
        assert_eq!(report.arc_count, 3);
        let topo = rbt::read(&bytes).unwrap();
        let tier = topo.to_tier();
        assert_eq!(
            tier.layers
                .iter()
                .map(|l| l.name.as_str())
                .collect::<Vec<_>>(),
            ["areas", "border", "towns"]
        );

        let areas = tier.layer("areas").unwrap();
        assert_eq!(areas.kind, Kind::Polygon);
        assert_eq!(areas.features.len(), 3);
        let west = &areas.features[0];
        assert_eq!(west.name.as_deref(), Some("West"));
        assert!((west.min_zoom - 1.7).abs() < 1e-6);
        let ring = &west.parts[0];
        assert_eq!(ring.len(), 5);
        assert!((ring[0][0] - 1.0).abs() < 1e-9 && (ring[4][1] - 1.0).abs() < 1e-9);
        // The shared edge, walked backwards by the east square.
        let east = &areas.features[1].parts[0];
        assert_eq!(east.len(), 5);
        assert!((east[3][0] - 1.0).abs() < 1e-9 && (east[3][1] - 1.0).abs() < 1e-9);
        assert!((east[4][0] - 1.0).abs() < 1e-9 && east[4][1].abs() < 1e-9);
        assert!(areas.features[2].parts.is_empty());
        assert_eq!(areas.features[2].name, None);
        assert_eq!(areas.features[2].min_zoom, 0.0);

        let border = tier.layer("border").unwrap();
        assert_eq!(border.kind, Kind::Line);
        assert_eq!(border.features[0].parts[0].len(), 2);
        assert!((border.features[0].parts[0][0][1] - 1.0).abs() < 1e-9);

        let towns = tier.layer("towns").unwrap();
        assert_eq!(towns.kind, Kind::Point);
        assert_eq!(towns.features[1].parts.len(), 2);
        assert!((towns.features[1].parts[1][0][0] + 179.99).abs() < 1e-9);
        assert!((towns.features[1].parts[1][0][1] + 89.99).abs() < 1e-9);

        // Integer and string columns survive, nulls included.
        let tl = &topo.layers[2];
        let pop = tl
            .columns
            .iter()
            .find(|c| topo.strings[c.name as usize] == "pop")
            .unwrap();
        assert_eq!(pop.ty, rbt::ColumnType::Int);
        assert_eq!(
            pop.values,
            [
                crate::varint::zigzag(1200) + 1,
                crate::varint::zigzag(-3) + 1
            ]
        );
        let al = &topo.layers[0];
        let code = al
            .columns
            .iter()
            .find(|c| topo.strings[c.name as usize] == "code")
            .unwrap();
        assert_eq!(code.values[1], 0);
    }

    #[test]
    fn a_chosen_layer_keeps_only_its_arcs() {
        let opts = Options {
            grid: 0.01,
            layers: Some(vec!["border".into()]),
        };
        let (bytes, report) = convert(&sample(), &opts).unwrap();
        assert_eq!(report.arc_count, 1);
        let tier = rbt::load(&bytes).unwrap();
        assert_eq!(tier.layers.len(), 1);
        assert_eq!(tier.layers[0].features[0].parts[0].len(), 2);
    }

    #[test]
    fn quantized_topojson_matches_unquantized() {
        // The same squares as mapshaper would quantize them: delta-encoded
        // integer arcs plus a transform.
        let q = json!({
            "type": "Topology",
            "transform": {"scale": [0.5, 0.5], "translate": [0.0, 0.0]},
            "arcs": [[[2, 2], [-2, 0], [0, -2], [2, 0]], [[2, 0], [0, 2]], [[2, 0], [2, 0], [0, 2], [-2, 0]]],
            "objects": {"areas": {"type": "GeometryCollection", "geometries": [
                {"type": "Polygon", "arcs": [[0, 1]], "properties": {"mz": 1}},
                {"type": "Polygon", "arcs": [[2, -2]], "properties": {"mz": 1}}
            ]}}
        });
        let a = crate::topojson::load(q.to_string().as_bytes()).unwrap();
        let (bytes, _) = convert(
            &q,
            &Options {
                grid: 0.5,
                layers: None,
            },
        )
        .unwrap();
        let b = rbt::load(&bytes).unwrap();
        assert_eq!(a.layers[0].features[1].parts, b.layers[0].features[1].parts);
    }

    #[test]
    fn repeated_points_after_rounding_are_dropped() {
        let t = json!({
            "type": "Topology",
            "arcs": [[[0.0, 0.0], [0.001, 0.001], [1.0, 0.0]]],
            "objects": {"l": {"type": "GeometryCollection", "geometries": [{"type": "LineString", "arcs": [0], "properties": {}}]}}
        });
        let (bytes, report) = convert(
            &t,
            &Options {
                grid: 0.1,
                layers: None,
            },
        )
        .unwrap();
        assert_eq!(report.point_count, 2);
        assert_eq!(
            rbt::load(&bytes).unwrap().layers[0].features[0].parts[0].len(),
            2
        );
    }

    #[test]
    fn damaged_files_are_refused() {
        let (bytes, _) = convert(
            &sample(),
            &Options {
                grid: 0.01,
                layers: None,
            },
        )
        .unwrap();
        assert_eq!(rbt::read(b"NOPE"), Err(ReadError::BadMagic));
        let mut v = bytes.clone();
        v[4] = 9;
        assert_eq!(rbt::read(&v), Err(ReadError::Version(9)));
        for cut in [5, 20, bytes.len() / 2, bytes.len() - 1] {
            assert!(rbt::read(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut long = bytes.clone();
        long.push(0);
        assert!(rbt::read(&long).is_err());
    }
}
