//! The vector value scale: cyan for negative, amber for positive, around the
//! canvas colour (ADR-0018, `docs/design/tokens.md`, "Scales").

use gpui::Rgba;

use crate::theme::{Theme, mix};

/// The colour of a value at `t` on the scale: -1 is `--dv-n3`, 0 is `--dv-mid`
/// and 1 is `--dv-p3`, with the steps between evenly spaced and mixed in sRGB.
/// A `t` outside [-1, 1] is clamped; one that is not a number is 0.
pub fn vector_colour(t: f32, theme: &Theme) -> Rgba {
    let stops = [
        theme.dv_n3,
        theme.dv_n2,
        theme.dv_n1,
        theme.dv_mid,
        theme.dv_p1,
        theme.dv_p2,
        theme.dv_p3,
    ];
    let t = if t.is_nan() { 0. } else { t.clamp(-1., 1.) };
    // 0 to 6 along the seven stops.
    let position = (t + 1.) * 3.;
    let index = position.floor() as usize;
    let fraction = position - index as f32;
    if fraction == 0. || index >= stops.len() - 1 {
        return stops[index.min(stops.len() - 1)];
    }
    mix(stops[index], stops[index + 1], fraction)
}
