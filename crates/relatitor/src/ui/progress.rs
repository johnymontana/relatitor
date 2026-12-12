//! Inline progress: a slim bar with a few words, for work that runs in place,
//! such as a query, an index build or a checkpoint.
//!
//! ```ignore
//! InlineProgress::new("index", "Building vector index").fraction(0.42)
//! InlineProgress::new("query", "Running query")          // no fraction: indeterminate
//! InlineProgress::new("ckpt", "Checkpoint written").status(ProgressStatus::Done)
//! ```
//!
//! A known fraction draws a filled bar and a percentage; an unknown one draws a
//! short segment sliding along the track. Done and failed carry an icon and a word
//! as well as their colour. Progress is not a control and has no interactive
//! states.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, ElementId, Rgba, SharedString, Window, div, ease_in_out,
    prelude::*, px, relative,
};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};

/// The width of the bar, in logical pixels.
pub const BAR_WIDTH: f32 = 120.;

/// Where the work stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressStatus {
    Running,
    Done,
    Failed,
}

impl ProgressStatus {
    /// The bar's colour and the icon shown before the words, if any.
    pub fn style(self, theme: &Theme) -> (Rgba, Option<Icon>) {
        match self {
            ProgressStatus::Running => (theme.accent, None),
            ProgressStatus::Done => (theme.ok, Some(Icon::Check)),
            ProgressStatus::Failed => (theme.danger, Some(Icon::Error)),
        }
    }
}

/// A fraction as a whole percentage, clamped to 0 to 100.
pub fn percent(fraction: f32) -> u32 {
    (fraction.clamp(0., 1.) * 100.).round() as u32
}

/// Inline progress. See the module documentation for examples.
#[derive(IntoElement)]
pub struct InlineProgress {
    id: ElementId,
    label: SharedString,
    fraction: Option<f32>,
    status: ProgressStatus,
}

impl InlineProgress {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            fraction: None,
            status: ProgressStatus::Running,
        }
    }

    /// How much is done, from 0 to 1. Without it the bar is indeterminate.
    pub fn fraction(mut self, fraction: f32) -> Self {
        self.fraction = Some(fraction.clamp(0., 1.));
        self
    }

    pub fn status(mut self, status: ProgressStatus) -> Self {
        self.status = status;
        self
    }
}

impl RenderOnce for InlineProgress {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (colour, status_icon) = self.status.style(theme);
        // Finished work shows a full bar.
        let fraction = match self.status {
            ProgressStatus::Running => self.fraction,
            ProgressStatus::Done | ProgressStatus::Failed => Some(1.),
        };
        let track = div()
            .relative()
            .w(px(BAR_WIDTH))
            .h(px(4.))
            .flex_none()
            .rounded_full()
            .overflow_hidden()
            .bg(theme.raised_2);
        let track = match fraction {
            Some(fraction) => track.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .h_full()
                    .w(relative(fraction))
                    .rounded_full()
                    .bg(colour),
            ),
            None => track.child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.3))
                    .rounded_full()
                    .bg(colour)
                    .with_animation(
                        self.id.clone(),
                        Animation::new(Duration::from_millis(1400))
                            .repeat()
                            .with_easing(ease_in_out),
                        |bar, delta| bar.left(relative(-0.3 + 1.3 * delta)),
                    ),
            ),
        };
        let words_colour = match self.status {
            ProgressStatus::Running => theme.muted,
            _ => colour,
        };
        div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(8.))
            .child(track)
            .child(
                SMALL
                    .apply(div())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_color(words_colour)
                    .when_some(status_icon, |this, each| {
                        this.child(icon(each).size(px(13.)))
                    })
                    .child(self.label),
            )
            .when(self.status == ProgressStatus::Running, |this| {
                this.when_some(self.fraction, |this, fraction| {
                    this.child(
                        MONO.apply(div())
                            .text_color(theme.muted)
                            .child(format!("{}%", percent(fraction))),
                    )
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentages_are_whole_and_clamped() {
        assert_eq!(percent(0.), 0);
        assert_eq!(percent(0.424), 42);
        assert_eq!(percent(0.995), 100);
        assert_eq!(percent(1.7), 100);
        assert_eq!(percent(-1.), 0);
    }

    #[test]
    fn finished_work_carries_an_icon() {
        for theme in [Theme::dark(), Theme::light()] {
            assert_eq!(ProgressStatus::Running.style(&theme), (theme.accent, None));
            assert_eq!(ProgressStatus::Done.style(&theme).1, Some(Icon::Check));
            assert_eq!(ProgressStatus::Failed.style(&theme).0, theme.danger);
        }
    }
}
