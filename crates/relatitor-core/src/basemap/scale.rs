//! The map's scale bar: a round distance and how many pixels it takes at the
//! middle of the view.
//!
//! Web Mercator stretches distances by 1 / cos(latitude), so the scale holds
//! only near the latitude it was measured at; the bar measures at the view's
//! centre. Lengths are 1, 2 or 5 times a power of ten, in kilometres from 1 km
//! up and in metres below. Metric only, for now (provisional).

use super::viewport::Viewport;

/// The Earth's equatorial radius in metres (WGS 84), the sphere Web Mercator
/// is drawn on.
pub const MERCATOR_RADIUS_M: f64 = 6_378_137.0;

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

/// The longest round length (1, 2 or 5 times a power of ten metres) that
/// fits in `max_px` pixels at `metres_per_pixel`, or `None` when nothing
/// sensible fits.
pub fn scale_bar(metres_per_pixel: f64, max_px: f64) -> Option<ScaleBar> {
    if !(metres_per_pixel.is_finite() && metres_per_pixel > 0. && max_px.is_finite() && max_px > 0.)
    {
        return None;
    }
    let max_m = metres_per_pixel * max_px;
    let power = 10f64.powf(max_m.log10().floor());
    let metres = [5., 2., 1.]
        .into_iter()
        .map(|step| step * power)
        .find(|&m| m <= max_m)?;
    Some(ScaleBar {
        px: metres / metres_per_pixel,
        label: distance_label(metres),
    })
}

/// "500 m", "1 km", "2,000 km".
fn distance_label(metres: f64) -> String {
    if metres >= 1000. {
        format!("{} km", group(metres / 1000.))
    } else {
        format!("{} m", group(metres))
    }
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

    #[test]
    fn the_bar_picks_a_round_length_that_fits() {
        // 1 km a pixel and 120 pixels: 100 km fits, 200 km does not.
        let bar = scale_bar(1000., 120.).expect("a bar");
        assert_eq!(bar.label, "100 km");
        assert!((bar.px - 100.).abs() < 1e-9);
        assert_eq!(scale_bar(1000., 250.).unwrap().label, "200 km");
        assert_eq!(scale_bar(1000., 600.).unwrap().label, "500 km");
        assert_eq!(scale_bar(10., 120.).unwrap().label, "1 km");
        assert_eq!(scale_bar(4., 120.).unwrap().label, "200 m");
        assert_eq!(scale_bar(40_000., 120.).unwrap().label, "2,000 km");
        assert_eq!(scale_bar(0., 120.), None);
        assert_eq!(scale_bar(f64::NAN, 120.), None);
        assert_eq!(scale_bar(1., 0.), None);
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
            scale_bar(metres_per_pixel(&world), 100.).unwrap().label,
            "10,000 km"
        );
        // Lisbon at zoom 8: a few kilometres.
        let mut lisbon = Viewport::new(640., 360.);
        lisbon.fit(GeoBox::new(-9.2, 38.7, -9.1, 38.75), 0.);
        lisbon.zoom_about(320., 180., 8. - lisbon.zoom());
        let mpp = metres_per_pixel(&lisbon);
        assert!((mpp - 156_543.033_928 / 256. * 38.72_f64.to_radians().cos()).abs() < 1.);
        assert_eq!(scale_bar(mpp, 100.).unwrap().label, "20 km");
    }
}
