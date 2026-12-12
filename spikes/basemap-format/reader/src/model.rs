//! The in-memory basemap every candidate format decodes into, so that load
//! and draw timings compare like with like. Std only.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Point,
    Line,
    Polygon,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Feature {
    /// Rings of a (multi)polygon, paths of a (multi)line, or single points,
    /// each a list of [longitude, latitude] in degrees.
    pub parts: Vec<Vec<[f64; 2]>>,
    /// [min lon, min lat, max lon, max lat]
    pub bbox: [f64; 4],
    /// Natural Earth's min_zoom.
    pub min_zoom: f32,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub kind: Kind,
    pub features: Vec<Feature>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tier {
    pub layers: Vec<Layer>,
}

impl Tier {
    pub fn layer(&self, name: &str) -> Option<&Layer> {
        self.layers.iter().find(|l| l.name == name)
    }

    pub fn vertex_count(&self) -> usize {
        self.layers
            .iter()
            .flat_map(|l| &l.features)
            .flat_map(|f| &f.parts)
            .map(Vec::len)
            .sum()
    }
}

pub const EMPTY_BBOX: [f64; 4] = [
    f64::INFINITY,
    f64::INFINITY,
    f64::NEG_INFINITY,
    f64::NEG_INFINITY,
];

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
