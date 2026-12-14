//! The map's scale bar: a round distance and how many pixels it takes at the
//! middle of the view.
//!
//! Web Mercator stretches distances by 1 / cos(latitude), so the scale holds
//! only near the latitude it was measured at; the bar measures at the view's
//! centre. The app supplies the system's distance units (#393).

use super::viewport::Viewport;

/// The Earth's equatorial radius in metres (WGS 84), the sphere Web Mercator
/// is drawn on.
pub const MERCATOR_RADIUS_M: f64 = 6_378_137.0;

/// Units for the scale bar only. Map calculations stay in metres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleUnits {
    Metric,
    Imperial,
}

/// A scale bar: its length in pixels and its label, such as "500 km".
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleBar {
    pub px: f64,
    pub label: String,
}

/// How many metres on the ground one pixel covers at `latitude` (degrees)
/// when the world is `world_size` pixels wide.
pub fn metres_per_pixel_at(latitude: f64, world_size: f64) -> f64 {
    let lat = latitude.clamp(-89.9, 89.9).to_radians();
    2. * std::f64::consts::PI * MERCATOR_RADIUS_M * lat.cos() / world_size
}

/// How many metres on the ground one pixel covers at the centre of the view.
pub fn metres_per_pixel(viewport: &Viewport) -> f64 {
    metres_per_pixel_at(viewport.center_lonlat().lat, viewport.world_size())
}

/// The longest round distance (1, 2 or 5 times a power of ten) that fits
/// in `max_px` pixels. Round in display units, then convert back to metres
/// for the line, so its length always matches its label.
pub fn scale_bar(metres_per_pixel: f64, max_px: f64, units: ScaleUnits) -> Option<ScaleBar> {
    if metres_per_pixel <= 0. || max_px <= 0. {
        return None;
    }
    let max_m = metres_per_pixel * max_px;
    let (metres_per_unit, suffix) = match units {
        ScaleUnits::Metric if max_m >= 1000. => (1000., "km"),
        ScaleUnits::Metric => (1., "m"),
        ScaleUnits::Imperial if max_m >= 1609.344 => (1609.344, "mi"),
        ScaleUnits::Imperial => (0.3048, "ft"),
    };
    // Take whole units before the logarithm. Just below a power of ten,
    // log10 alone can round up and leave us with no step that fits.
    let max_units = (max_m / metres_per_unit).floor();
    if !max_units.is_finite() || max_units < 1. {
        return None;
    }
    let power = 10f64.powf(max_units.log10().floor());
    let distance = [5., 2., 1.]
        .into_iter()
        .map(|step| step * power)
        .find(|&length| length <= max_units)?;
    Some(ScaleBar {
        px: distance * metres_per_unit / metres_per_pixel,
        label: format!("{} {suffix}", group(distance)),
    })
}

/// A whole number with a comma every three digits.
fn group(n: f64) -> String {
    let digits = format!("{}", n.round() as u64);
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basemap::projection::GeoBox;

    use ScaleUnits::{Imperial, Metric};

    #[test]
    fn the_bar_picks_a_round_length_that_fits() {
        for (units, mpp, max_px, label, metres) in [
            (Metric, 1000., 120., "100 km", 100_000.),
            (Metric, 1000., 250., "200 km", 200_000.),
            (Metric, 1000., 600., "500 km", 500_000.),
            (Metric, 40_000., 120., "2,000 km", 2_000_000.),
            (Metric, 4., 120., "200 m", 200.),
            (Metric, 1., 1000_f64.next_down(), "500 m", 500.),
            (Metric, 10., 100., "1 km", 1000.),
            (Imperial, 4., 120., "1,000 ft", 304.8),
            (Imperial, 1., 1609.344_f64.next_down(), "5,000 ft", 1524.),
            (Imperial, 16.09344, 100., "1 mi", 1609.344),
            (Imperial, 40., 100., "2 mi", 3218.688),
            (Imperial, 1000., 120., "50 mi", 80_467.2),
            (Imperial, 40_000., 120., "2,000 mi", 3_218_688.),
        ] {
            let bar = scale_bar(mpp, max_px, units).expect("a bar");
            assert_eq!(bar.label, label);
            assert!((bar.px * mpp - metres).abs() < 1e-8, "{bar:?}");
            assert!(bar.px <= max_px, "{bar:?}");
        }
    }

    #[test]
    fn no_bar_when_a_whole_unit_cannot_fit() {
        for units in [Metric, Imperial] {
            assert_eq!(scale_bar(0., 120., units), None);
            assert_eq!(scale_bar(f64::NAN, 120., units), None);
            assert_eq!(scale_bar(1., 0., units), None);
            assert_eq!(scale_bar(0.001, 120., units), None);
        }
    }

    #[test]
    fn a_pixel_covers_less_ground_away_from_the_equator() {
        let equator = metres_per_pixel_at(0., 256.);
        assert!((equator - 156_543.033_928).abs() < 1e-3, "{equator}");
        let sixty = metres_per_pixel_at(60., 256.);
        assert!((sixty - equator / 2.).abs() < 1e-6);
    }

    #[test]
    fn the_scale_follows_the_viewport() {
        // The world at zoom 0 in a 256-pixel view.
        let world = Viewport::new(256., 256.);
        assert_eq!(
            scale_bar(metres_per_pixel(&world), 100., Metric)
                .unwrap()
                .label,
            "10,000 km"
        );
        // Lisbon at zoom 8: a few kilometres.
        let mut lisbon = Viewport::new(640., 360.);
        lisbon.fit(GeoBox::new(-9.2, 38.7, -9.1, 38.75), 0.);
        lisbon.zoom_about(320., 180., 8. - lisbon.zoom());
        let mpp = metres_per_pixel(&lisbon);
        assert!((mpp - 156_543.033_928 / 256. * 38.72_f64.to_radians().cos()).abs() < 1.);
        assert_eq!(scale_bar(mpp, 100., Metric).unwrap().label, "20 km");
    }
}
