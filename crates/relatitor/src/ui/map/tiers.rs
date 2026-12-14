//! The Natural Earth tiers, embedded in the binary as fonts and icons are
//! (ADR-0055: committed under `assets/basemap/`, read with the core's reader).
//!
//! A tier is decoded at most once per process, on the background executor:
//! tier A when a map first paints, B and C when a zoom first needs them. Each
//! is kept in a process-wide `OnceLock`, shared by every map. Until a tier has
//! loaded the map draws a coarser one, or only the sea and the graticule.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use relatitor_core::basemap::outline::{DrawTier, decode};
use relatitor_core::basemap::tiers::TierId;

static TIER_A: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/basemap/tier-a.rbt"
));
static TIER_B: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/basemap/tier-b.rbt"
));
static TIER_C: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/basemap/tier-c.rbt"
));
static MANIFEST: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/basemap/manifest.json"
));

/// The credit the map shows when the manifest cannot be read.
const DEFAULT_CREDIT: &str = "Made with Natural Earth";

static LOADED: [OnceLock<Arc<DrawTier>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];

/// Region assignment always uses full-detail outlines, independent of zoom.
pub fn regions(
    level: relatitor_core::basemap::regions::Level,
) -> Option<Arc<relatitor_core::basemap::regions::Index>> {
    use relatitor_core::basemap::regions::{Index, Level};
    static COUNTRIES: OnceLock<Option<Arc<Index>>> = OnceLock::new();
    static STATES: OnceLock<Option<Arc<Index>>> = OnceLock::new();
    let cache = match level {
        Level::Country => &COUNTRIES,
        Level::State => &STATES,
    };
    cache
        .get_or_init(|| Index::new(load(TierId::C), level).map(Arc::new))
        .clone()
}

/// The tier file's bytes.
pub fn bytes(id: TierId) -> &'static [u8] {
    match id {
        TierId::A => TIER_A,
        TierId::B => TIER_B,
        TierId::C => TIER_C,
    }
}

/// The credit line, from the manifest's `source.credit`.
pub fn credit() -> &'static str {
    static CREDIT: OnceLock<String> = OnceLock::new();
    CREDIT.get_or_init(|| {
        serde_json::from_slice::<serde_json::Value>(MANIFEST)
            .ok()
            .and_then(|m| m["source"]["credit"].as_str().map(str::to_owned))
            .unwrap_or_else(|| DEFAULT_CREDIT.to_owned())
    })
}

/// The tier, if it has been decoded.
pub fn get(id: TierId) -> Option<Arc<DrawTier>> {
    LOADED[id.index()].get().cloned()
}

/// Decodes the tier, once per process, and returns it: a second caller
/// while it decodes waits for the first. Slow for tier C (a
/// few hundred milliseconds in a debug build): call it on the background
/// executor. A tier that fails to decode is kept empty, so the map draws the
/// sea and is not asked to decode it again; the committed tiers always decode
/// (`crates/relatitor-core/tests/basemap_tiers.rs`).
pub fn load(id: TierId) -> Arc<DrawTier> {
    LOADED[id.index()]
        .get_or_init(|| {
            let start = Instant::now();
            let tier = match decode(bytes(id)) {
                Ok(tier) => tier,
                Err(err) => {
                    log::error!("basemap: tier {} did not decode: {err}", id.letter());
                    crate::log_file::notice(&format!(
                        "basemap: tier {} did not decode: {err}",
                        id.letter()
                    ));
                    DrawTier::default()
                }
            };
            let ms = start.elapsed().as_secs_f64() * 1e3;
            crate::log_file::notice(&format!(
                "basemap: tier {} decoded in {ms:.0} ms",
                id.letter()
            ));
            Arc::new(tier)
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_tiers_are_rbt1_files() {
        for id in TierId::ALL {
            assert_eq!(&bytes(id)[..4], relatitor_core::basemap::MAGIC);
        }
        assert!(bytes(TierId::A).len() < bytes(TierId::B).len());
        assert!(bytes(TierId::B).len() < bytes(TierId::C).len());
    }

    #[test]
    fn the_credit_comes_from_the_manifest() {
        assert_eq!(credit(), "Made with Natural Earth");
    }

    #[test]
    fn a_tier_is_decoded_once() {
        let first = load(TierId::A);
        let again = load(TierId::A);
        assert!(Arc::ptr_eq(&first, &again));
        assert!(get(TierId::A).is_some());
        assert!(!first.admin0.is_empty());
    }
}
