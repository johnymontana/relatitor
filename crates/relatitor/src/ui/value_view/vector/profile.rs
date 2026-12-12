//! The profile: buckets of a vector as bars above and below zero, with a
//! second vector overlaid for comparison.

use std::rc::Rc;

use gpui::{
    App, BorderStyle, Bounds, ElementId, Pixels, Window, canvas, div, fill, point, prelude::*, px,
    quad, size,
};
use relatitor_core::result::group_thousands;
use relatitor_core::vectors::{self, Comparison};

use crate::theme::{ActiveTheme, Theme, with_alpha};
use crate::typography::{MONO, SMALL};

use super::Picture;

/// The profile's height in logical pixels.
pub const PROFILE_HEIGHT: f32 = 72.;

/// The narrowest a profile is drawn: two pixels a bar.
const MIN_WIDTH: f32 = 2. * vectors::PROFILE_BUCKETS as f32;

/// What the line under an overlaid profile says.
pub fn comparison_text(a: &Picture, b: &Picture) -> String {
    match vectors::compare(&a.data.values, &b.data.values) {
        None => format!(
            "dimensions differ · {} and {}",
            group_thousands(a.data.dimension()),
            group_thousands(b.data.dimension())
        ),
        Some(Comparison {
            shared_non_zero,
            similarity,
        }) => {
            let similarity = match similarity {
                Some(s) => format!("similarity {s:.2}"),
                None => "no similarity: a vector is all zero".to_owned(),
            };
            format!(
                "shared non-zero {} · {similarity}",
                group_thousands(shared_non_zero)
            )
        }
    }
}

/// The bars of a profile, and of its overlay when the dimensions match, on
/// one scale.
fn paint_profile(
    bounds: Bounds<Pixels>,
    bars: &[f64],
    overlay: Option<&[f64]>,
    theme: &Theme,
    window: &mut Window,
) {
    let scale = bars
        .iter()
        .chain(overlay.into_iter().flatten())
        .fold(0f64, |m, b| m.max(b.abs()));
    let scale = if scale > 0. { scale } else { 1. };
    let half = bounds.size.height / 2.;
    let middle = bounds.origin.y + half;
    let count = bars.len().max(1) as f32;
    let width = bounds.size.width / count;
    let bar = |i: usize, value: f64| {
        let height = half * (value.abs() / scale) as f32;
        let top = if value >= 0. { middle - height } else { middle };
        Bounds::new(
            point(bounds.origin.x + width * i as f32, top),
            size(width, height),
        )
    };
    for (i, &value) in bars.iter().enumerate() {
        let colour = if value >= 0. {
            theme.dv_p2
        } else {
            theme.dv_n2
        };
        window.paint_quad(fill(bar(i, value), colour));
    }
    for (i, &value) in overlay.into_iter().flatten().enumerate() {
        window.paint_quad(quad(
            bar(i, value),
            px(0.),
            with_alpha(theme.text, 0.),
            px(1.),
            theme.text,
            BorderStyle::Solid,
        ));
    }
    window.paint_quad(fill(
        Bounds::new(
            point(bounds.origin.x, middle),
            size(bounds.size.width, px(1.)),
        ),
        theme.line_strong,
    ));
}

/// A vector's profile, optionally with a second vector overlaid in outline
/// and a line with the shared non-zero count and the similarity.
#[derive(IntoElement)]
pub struct VectorProfile {
    id: ElementId,
    picture: Rc<Picture>,
    overlay: Option<Rc<Picture>>,
}

impl VectorProfile {
    pub fn new(id: impl Into<ElementId>, picture: Rc<Picture>) -> Self {
        Self {
            id: id.into(),
            picture,
            overlay: None,
        }
    }

    /// A second vector to compare with, drawn in outline.
    pub fn overlay(mut self, other: Rc<Picture>) -> Self {
        self.overlay = Some(other);
        self
    }
}

impl RenderOnce for VectorProfile {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let bars = vectors::profile(&self.picture.data.values);
        let same_dimension = self
            .overlay
            .as_ref()
            .is_some_and(|o| o.data.dimension() == self.picture.data.dimension());
        let overlay_bars = self
            .overlay
            .as_ref()
            .filter(|_| same_dimension)
            .map(|o| vectors::profile(&o.data.values));
        let caption = self
            .overlay
            .as_ref()
            .map(|o| comparison_text(&self.picture, o));
        let paint_theme = theme.clone();
        div()
            .id(self.id)
            .flex()
            .flex_col()
            .gap(px(4.))
            .w_full()
            .min_w(px(MIN_WIDTH))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        paint_profile(bounds, &bars, overlay_bars.as_deref(), &paint_theme, window)
                    },
                )
                .w_full()
                .h(px(PROFILE_HEIGHT)),
            )
            .when_some(caption, |this, caption| {
                this.child(
                    SMALL
                        .apply(div())
                        .font_family(MONO.face.family())
                        .text_color(theme.muted)
                        .child(caption),
                )
            })
    }
}
