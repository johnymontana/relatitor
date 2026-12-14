//! Resolve place captions to Natural Earth outlines without altering the data.
//! A tier C index is loaded only on demand, on the same worker as the map read.
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use super::{
    geometry::{Shape, shape},
    labels::label_point,
    projection::{LonLat, distance_m},
    regions::{Index, Level, Rings, WORLD, project_shape},
    viewport::Viewport,
};

pub type AreaMatches = BTreeMap<String, AreaMatch>;
pub type IndexFor = fn(Level) -> Option<Arc<Index>>;

#[derive(Debug, Clone, PartialEq)]
pub struct AreaMatch {
    /// Place caption, unchanged. The outline may have a different name.
    pub caption: String,
    pub name: &'static str,
    pub alternate: bool,
    pub level: Level,
    pub label: LonLat,
    pub feature: usize,
    /// The main part of the outline for fitting a view. The label lies here.
    pub corners: [LonLat; 2],
    drawing: Arc<Shape>,
}

impl AreaMatch {
    pub fn frame(&self, viewport: &Viewport) -> Rings {
        let mut rings = Vec::new();
        project_shape(&self.drawing, viewport, &mut rings);
        rings
    }
}

#[derive(Clone, Copy)]
struct Entry {
    level: Level,
    feature: usize,
    primary: &'static str,
    alternate: bool,
}

impl Entry {
    fn rank(self) -> (bool, bool) {
        (self.alternate, self.level == Level::State)
    }
}

type Names = HashMap<&'static str, Vec<Entry>>;

fn names() -> &'static Names {
    static NAMES: OnceLock<Names> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = Names::new();
        for row in include_str!("../../../../assets/basemap/aliases.tsv").lines() {
            let mut cells = row.split('\t');
            let level = match cells.next() {
                Some("countries") => Level::Country,
                Some("admin1") => Level::State,
                _ => continue,
            };
            let Some(feature) = cells.next().and_then(|v| v.parse().ok()) else {
                continue;
            };
            let Some(primary) = cells.next() else {
                continue;
            };
            let entry = Entry {
                level,
                feature,
                primary,
                alternate: false,
            };
            names.entry(primary).or_default().push(entry);
            for alias in cells {
                names.entry(alias).or_default().push(Entry {
                    alternate: true,
                    ..entry
                });
            }
        }
        names
    })
}

struct Resolved {
    corners: [LonLat; 2],
    label: LonLat,
    drawing: Arc<Shape>,
}

/// Use the first eligible level in each round (exact, then alternate),
/// then prefer the nearest label for ambiguous names within the same level.
/// The city layer has points only. They remain dots if no outline matches.
pub fn match_places<'a>(
    places: impl IntoIterator<Item = (&'a str, &'a str, LonLat)>,
    index: IndexFor,
) -> AreaMatches {
    let mut hits = AreaMatches::new();
    let mut cache = HashMap::new();
    for (id, caption, at) in places {
        if hits.contains_key(id) {
            continue;
        }
        let Some(entries) = names().get(caption.trim()) else {
            continue;
        };
        let mut best = None;
        for e in entries {
            // Check the name as well as the index so a stale sidecar cannot
            // put a place on an unrelated outline after a basemap rebuild.
            let hit = cache.entry((e.level, e.feature)).or_insert_with(|| {
                let source = index(e.level)?;
                let feature = source.features().get(e.feature)?;
                if feature.name.as_deref() != Some(e.primary) {
                    return None;
                }
                let [x, y] = label_point(&feature.parts)?;
                let main = feature.parts.iter().max_by(|a, b| {
                    super::labels::ring_area(a)
                        .abs()
                        .total_cmp(&super::labels::ring_area(b).abs())
                })?;
                let [west, south, east, north] = super::model::bbox_of(std::slice::from_ref(main));
                Some(Resolved {
                    corners: [LonLat::new(west, south), LonLat::new(east, north)],
                    label: LonLat::new(x, y),
                    drawing: Arc::new(shape(&feature.parts, true, 0., WORLD)?),
                })
            });
            let Some(outline) = hit else {
                continue;
            };
            let distance = distance_m(at, outline.label);
            let rank = (e.rank(), distance);
            if best.as_ref().is_none_or(|(prev, _)| rank < *prev) {
                best = Some((
                    rank,
                    AreaMatch {
                        caption: caption.to_owned(),
                        name: e.primary,
                        alternate: e.alternate,
                        level: e.level,
                        label: outline.label,
                        feature: e.feature,
                        corners: outline.corners,
                        drawing: outline.drawing.clone(),
                    },
                ));
            }
        }
        if let Some((_, area)) = best {
            hits.insert(id.to_owned(), area);
        }
    }
    hits
}
