//! The plain basemap a tier resolves into: layers of features in degrees, with
//! no arcs left to follow. Std only.

/// What a layer's features are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Single points, such as populated places.
    Point,
    /// Lines, such as rivers, roads and borders.
    Line,
    /// Polygons, such as countries, lakes and admin 1 regions.
    Polygon,
}

/// One feature of a layer, resolved into degrees.
#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    /// Rings of a (multi)polygon, paths of a (multi)line, or single points,
    /// each a list of `[longitude, latitude]` in degrees.
    pub parts: Vec<Vec<[f64; 2]>>,
    /// `[min lon, min lat, max lon, max lat]`; [`EMPTY_BBOX`] when the
    /// feature has no points.
    pub bbox: [f64; 4],
    /// Natural Earth's `min_zoom`, from the `mz` column; 0 when absent.
    pub min_zoom: f32,
    /// The `name` column, when the layer has one and the value is not null.
    pub name: Option<String>,
}

/// One layer of a tier.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub kind: Kind,
    pub features: Vec<Feature>,
}

/// A whole tier: every layer, in file order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tier {
    pub layers: Vec<Layer>,
}

impl Tier {
    /// The layer of this name, if the tier has it.
    pub fn layer(&self, name: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.name == name)
    }

    /// The number of points in every part of every feature.
    pub fn vertex_count(&self) -> usize {
        self.layers
            .iter()
            .flat_map(|l| &l.features)
            .flat_map(|f| &f.parts)
            .map(Vec::len)
            .sum()
    }
}

/// The bounding box of nothing: every point widens it.
pub const EMPTY_BBOX: [f64; 4] = [
    f64::INFINITY,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
];

/// The bounding box of every point of `parts`.
pub fn bbox_of(parts: &[Vec<[f64; 2]>]) -> [f64; 4] {
    let mut b = EMPTY_BBOX;
    for p in parts.iter().flatten() {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bbox_of_nothing_is_empty() {
        assert_eq!(bbox_of(&[]), EMPTY_BBOX);
        assert_eq!(bbox_of(&[vec![]]), EMPTY_BBOX);
    }

    #[test]
    fn bbox_covers_every_part() {
        let parts = vec![vec![[1.0, 2.0], [-3.0, 4.0]], vec![[0.5, -6.0]]];
        assert_eq!(bbox_of(&parts), [-3.0, -6.0, 1.0, 4.0]);
    }

    #[test]
    fn tier_finds_layers_and_counts_vertices() {
        let feature = |n: usize| Feature {
            parts: vec![vec![[0.0, 0.0]; n]],
            bbox: EMPTY_BBOX,
            min_zoom: 0.0,
            name: None,
        };
        let tier = Tier {
            layers: vec![
                Layer {
                    name: "a".into(),
                    kind: Kind::Line,
                    features: vec![feature(2), feature(3)],
                },
                Layer {
                    name: "b".into(),
                    kind: Kind::Point,
                    features: vec![feature(1)],
                },
            ],
        };
        assert_eq!(tier.layer("b").map(|l| l.kind), Some(Kind::Point));
        assert!(tier.layer("c").is_none());
        assert_eq!(tier.vertex_count(), 6);
    }
}
