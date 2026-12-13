//! Which tier serves a zoom, and which features of it show (ADR-0022,
//! ADR-0055, `docs/design/basemap.md` "Defaults").
//!
//! Tier A serves zooms below 3, tier B zooms 3 to below 6 and tier C zoom 6
//! and above. Each feature shows from its own Natural Earth `min_zoom`; roads
//! are held back until zoom 5 whatever their `min_zoom` says.

use super::model::Feature;

/// One of the three shipped tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TierId {
    A,
    B,
    C,
}

impl TierId {
    /// Every tier, coarsest first.
    pub const ALL: [TierId; 3] = [TierId::A, TierId::B, TierId::C];

    /// The tier's position in [`TierId::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// The tier's file in `assets/basemap/`.
    pub fn file_name(self) -> &'static str {
        match self {
            TierId::A => "tier-a.rbt",
            TierId::B => "tier-b.rbt",
            TierId::C => "tier-c.rbt",
        }
    }

    /// The tier's letter, as the manifest writes it.
    pub fn letter(self) -> &'static str {
        match self {
            TierId::A => "A",
            TierId::B => "B",
            TierId::C => "C",
        }
    }

    /// The next coarser tier, drawn while this one loads.
    pub fn coarser(self) -> Option<TierId> {
        match self {
            TierId::A => None,
            TierId::B => Some(TierId::A),
            TierId::C => Some(TierId::B),
        }
    }
}

/// The zoom at which tier B takes over from tier A.
pub const TIER_B_FROM_ZOOM: f64 = 3.0;
/// The zoom at which tier C takes over from tier B.
pub const TIER_C_FROM_ZOOM: f64 = 6.0;
/// Roads show from this zoom, whatever their `min_zoom` (ADR-0022).
pub const ROADS_FROM_ZOOM: f32 = 5.0;
/// The name of the roads layer in the tiers.
pub const ROADS: &str = "roads";

/// The tier that serves `zoom`: A below 3, B from 3 to below 6, C from 6. A
/// zoom that is not a number gets tier A.
pub fn tier_for_zoom(zoom: f64) -> TierId {
    if zoom >= TIER_C_FROM_ZOOM {
        TierId::C
    } else if zoom >= TIER_B_FROM_ZOOM {
        TierId::B
    } else {
        TierId::A
    }
}

/// The zoom from which a feature of `layer` with this `min_zoom` shows.
pub fn shows_from(layer: &str, min_zoom: f32) -> f32 {
    if layer == ROADS {
        min_zoom.max(ROADS_FROM_ZOOM)
    } else {
        min_zoom
    }
}

/// Whether a feature of `layer` with this `min_zoom` shows at `zoom`.
pub fn visible_from(layer: &str, min_zoom: f32, zoom: f64) -> bool {
    f64::from(shows_from(layer, min_zoom)) <= zoom
}

/// Whether `feature`, of `layer`, shows at `zoom`.
pub fn visible(feature: &Feature, layer: &str, zoom: f64) -> bool {
    visible_from(layer, feature.min_zoom, zoom)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basemap::model::EMPTY_BBOX;

    fn feature(min_zoom: f32) -> Feature {
        Feature {
            parts: Vec::new(),
            bbox: EMPTY_BBOX,
            min_zoom,
            name: None,
        }
    }

    #[test]
    fn the_tier_changes_at_three_and_six() {
        assert_eq!(tier_for_zoom(0.), TierId::A);
        assert_eq!(tier_for_zoom(2.999), TierId::A);
        assert_eq!(tier_for_zoom(3.), TierId::B);
        assert_eq!(tier_for_zoom(5.999), TierId::B);
        assert_eq!(tier_for_zoom(6.), TierId::C);
        assert_eq!(tier_for_zoom(8.), TierId::C);
        assert_eq!(tier_for_zoom(-1.), TierId::A);
        assert_eq!(tier_for_zoom(f64::NAN), TierId::A);
    }

    #[test]
    fn tiers_know_their_files_and_the_coarser_tier() {
        assert_eq!(
            TierId::ALL.map(TierId::file_name),
            ["tier-a.rbt", "tier-b.rbt", "tier-c.rbt"]
        );
        assert_eq!(TierId::C.coarser(), Some(TierId::B));
        assert_eq!(TierId::B.coarser(), Some(TierId::A));
        assert_eq!(TierId::A.coarser(), None);
        assert_eq!(TierId::ALL.map(TierId::index), [0, 1, 2]);
        assert_eq!(TierId::B.letter(), "B");
    }

    #[test]
    fn a_feature_shows_from_its_min_zoom() {
        assert!(!visible(&feature(2.5), "places", 2.4));
        assert!(visible(&feature(2.5), "places", 2.5));
        assert!(visible(&feature(0.), "countries", 0.));
    }

    #[test]
    fn roads_are_held_to_zoom_five() {
        assert!(!visible(&feature(3.), ROADS, 3.));
        assert!(!visible(&feature(3.), ROADS, 4.99));
        assert!(visible(&feature(3.), ROADS, 5.));
        assert!(!visible(&feature(7.), ROADS, 6.));
        assert!(visible(&feature(7.), ROADS, 7.));
        assert_eq!(shows_from(ROADS, 3.), 5.);
        assert_eq!(shows_from("rivers", 3.), 3.);
    }
}
