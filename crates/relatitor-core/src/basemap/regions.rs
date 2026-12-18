//! Count points against the full-detail Natural Earth boundaries (#96).
//! The index groups edges by latitude, padded by the near-miss radius.
//! All rings of a feature use even-odd parity, so holes are respected.
//! On a shared edge or an overlap the first feature in the file wins.

use super::{
    cull::{WorldRect, is_seam, world_copies},
    geometry::{CLIP_MARGIN_PX, Shape, ToScreen, clip_ring, shape},
    outline::DrawTier,
    projection::{EARTH_RADIUS_M, LonLat, distance_m, wrap_lon},
    viewport::{TILE, Viewport},
};
use std::{fmt, sync::Arc};

pub const NEAR_METRES: f64 = 5_000.;
pub const BANDS: [&str; 5] = ["0", "1–4", "5–19", "20–99", "100+"];
const ROWS: usize = 720;
// Retain subpixel accuracy through zoom 7. The hit test always uses tier C.
pub(super) const WORLD: f64 = TILE * 128.;

pub fn band(count: usize) -> usize {
    match count {
        0 => 0,
        1..=4 => 1,
        5..=19 => 2,
        20..=99 => 3,
        _ => 4,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Level {
    Country,
    State,
}

impl Level {
    pub fn name(self) -> &'static str {
        match self {
            Self::Country => "Countries",
            Self::State => "States and provinces",
        }
    }
    fn layer(self) -> &'static str {
        match self {
            Self::Country => "countries",
            Self::State => "admin1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Assigned {
    pub feature: usize,
    pub near: bool,
}

#[derive(Clone, Copy)]
struct Segment {
    feature: u32,
    ring: u32,
    start: u32,
}

fn strip(lat: f64) -> usize {
    (((lat + 90.) * 4.) as usize).min(ROWS - 1)
}

/// The indexed geometry is shared across databases and clicks. Keep indices
/// into the decoded file so the full coordinates need no second copy.
pub struct Index {
    source: Arc<DrawTier>,
    level: Level,
    strips: Vec<Vec<Segment>>,
}

impl fmt::Debug for Index {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Index")
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

impl Index {
    pub fn new(source: Arc<DrawTier>, level: Level) -> Option<Self> {
        let layer = source.tier.layer(level.layer())?;
        let mut strips = vec![Vec::new(); ROWS];
        let pad = (NEAR_METRES / EARTH_RADIUS_M).to_degrees();
        for (feature, f) in layer.features.iter().enumerate() {
            for (ring, points) in f.parts.iter().enumerate() {
                if points.len() < 3 {
                    continue;
                }
                for (start, a) in points.iter().enumerate() {
                    let b = points[(start + 1) % points.len()];
                    if *a == b {
                        continue;
                    }
                    let seg = Segment {
                        feature: feature as u32,
                        ring: ring as u32,
                        start: start as u32,
                    };
                    let lo = strip(a[1].min(b[1]) - pad);
                    let hi = strip(a[1].max(b[1]) + pad);
                    for row in &mut strips[lo..=hi] {
                        row.push(seg)
                    }
                }
            }
        }
        Some(Self {
            source,
            level,
            strips,
        })
    }

    pub(super) fn features(&self) -> &[super::Feature] {
        &self
            .source
            .tier
            .layer(self.level.layer())
            .expect("indexed layer")
            .features
    }

    pub fn name(&self, i: usize) -> &str {
        self.features()
            .get(i)
            .and_then(|f| f.name.as_deref())
            .unwrap_or("Unnamed region")
    }

    /// Drawing and hit testing require containment. Near misses count only
    /// for region shading and its shared filter.
    pub(super) fn containing(&self, p: LonLat) -> Option<usize> {
        self.assign(p).filter(|a| !a.near).map(|a| a.feature)
    }

    pub fn assign(&self, p: LonLat) -> Option<Assigned> {
        if !p.lon.is_finite() || !(-90. ..=90.).contains(&p.lat) {
            return None;
        }
        let features = self.features();
        let mut best = NEAR_METRES;
        let mut answer = None;
        let cos = p.lat.to_radians().cos();
        let pad = (NEAR_METRES / EARTH_RADIUS_M).to_degrees();
        let extent = pad / cos.max(1e-12);
        for group in self.strips[strip(p.lat)].chunk_by(|a, b| a.feature == b.feature) {
            let feature = group[0].feature as usize;
            let mut inside = false;
            for edge in group {
                let ring = &features[feature].parts[edge.ring as usize];
                let start = edge.start as usize;
                let a = ring[start];
                let b = ring[(start + 1) % ring.len()];
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                if (a[1] > p.lat) != (b[1] > p.lat) && p.lon < a[0] + dx * (p.lat - a[1]) / dy {
                    inside = !inside
                }
                if p.lat < a[1].min(b[1]) - pad || p.lat > a[1].max(b[1]) + pad {
                    continue;
                }
                // Project to a local tangent plane to find the closest point
                // on this short segment. Verify distance on the sphere.
                let x = wrap_lon(p.lon - (a[0] + b[0]) * 0.5);
                if x.abs() > dx.abs() * 0.5 + extent {
                    continue;
                }
                let dxp = dx * cos;
                let t = (((x + dx * 0.5) * cos * dxp + (p.lat - a[1]) * dy)
                    / (dxp * dxp + dy * dy))
                    .clamp(0., 1.);
                let near = LonLat::new(a[0] + t * dx, a[1] + t * dy);
                let distance = distance_m(p, near);
                if distance <= 1e-6 {
                    return Some(Assigned {
                        feature,
                        near: false,
                    });
                }
                // The artificial cuts at the map seam are not coastline.
                if !is_seam(a, b) && (distance < best || (answer.is_none() && distance <= best)) {
                    answer = Some(Assigned {
                        feature,
                        near: true,
                    });
                    best = distance;
                }
            }
            if inside {
                return Some(Assigned {
                    feature,
                    near: false,
                });
            }
        }
        answer
    }
}

/// Select by outline and near-miss rule, not by materializing a set of
/// stale element ids. All lenses re-evaluate this region in their snapshot.
#[derive(Debug, Clone)]
pub struct Region {
    index: Arc<Index>,
    feature: usize,
}
impl PartialEq for Region {
    fn eq(&self, other: &Self) -> bool {
        self.feature == other.feature && Arc::ptr_eq(&self.index, &other.index)
    }
}
impl Region {
    pub fn name(&self) -> &str {
        self.index.name(self.feature)
    }
    pub fn contains(&self, p: LonLat) -> bool {
        self.index
            .assign(p)
            .is_some_and(|a| a.feature == self.feature)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Count {
    pub total: usize,
    pub near: usize,
}

pub struct Tally {
    index: Arc<Index>,
    counts: Vec<Count>,
    pub total: usize,
    pub near: usize,
    pub unassigned: usize,
}

impl Tally {
    pub fn new(index: Arc<Index>) -> Self {
        Self {
            counts: vec![Count::default(); index.features().len()],
            index,
            total: 0,
            near: 0,
            unassigned: 0,
        }
    }
    pub fn add(&mut self, p: LonLat) {
        self.total += 1;
        if let Some(hit) = self.index.assign(p) {
            let count = &mut self.counts[hit.feature];
            count.total += 1;
            if hit.near {
                self.near += 1;
                count.near += 1;
            }
        } else {
            self.unassigned += 1
        }
    }

    /// Build the drawing paths once off the UI thread. Empty areas use
    /// the empty step as the land fill, leaving only positive counts here.
    pub fn finish(self) -> Shading {
        let shapes = self
            .counts
            .iter()
            .enumerate()
            .filter(|(_, n)| n.total > 0)
            .filter_map(|(i, n)| {
                Some((
                    band(n.total),
                    shape(&self.index.features()[i].parts, true, 0., WORLD)?,
                ))
            })
            .collect();
        Shading {
            index: self.index,
            counts: self.counts,
            total: self.total,
            near: self.near,
            unassigned: self.unassigned,
            shapes,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Shading {
    index: Arc<Index>,
    counts: Vec<Count>,
    pub total: usize,
    pub near: usize,
    pub unassigned: usize,
    shapes: Vec<(usize, Shape)>,
}

impl PartialEq for Index {
    fn eq(&self, other: &Self) -> bool {
        self.level == other.level && Arc::ptr_eq(&self.source, &other.source)
    }
}

pub type Rings = Vec<Vec<[f64; 2]>>;
impl Shading {
    pub fn level(&self) -> Level {
        self.index.level
    }
    pub fn hit(&self, p: LonLat) -> Option<usize> {
        self.index.containing(p)
    }
    pub fn region(&self, feature: usize) -> Option<Region> {
        self.counts.get(feature)?;
        Some(Region {
            index: self.index.clone(),
            feature,
        })
    }
    pub fn count(&self, feature: usize) -> Option<Count> {
        self.counts.get(feature).copied()
    }

    pub fn frame(&self, viewport: &Viewport) -> [Rings; 5] {
        let mut bands = std::array::from_fn(|_| Rings::new());
        for (band, shape) in &self.shapes {
            project_shape(shape, viewport, &mut bands[*band]);
        }
        bands
    }
}

pub(super) fn project_shape(shape: &Shape, viewport: &Viewport, rings: &mut Rings) {
    let to = ToScreen::new(WORLD, viewport);
    let margin = CLIP_MARGIN_PX;
    let rect = [
        -margin,
        -margin,
        viewport.width() + margin,
        viewport.height() + margin,
    ];
    for copy in world_copies(&WorldRect::of_view(viewport, margin)) {
        if !to.box_in(shape.bbox, copy, rect) {
            continue;
        }
        for part in &shape.parts {
            let screen = part.iter().map(|&p| to.apply(p, copy)).collect::<Vec<_>>();
            rings.extend(clip_ring(&screen, rect));
        }
    }
}
