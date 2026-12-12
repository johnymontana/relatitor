//! Vectors drawn as pictures (issue #32, ADR-0019, `docs/design/screens.md`,
//! "Vector pictures").
//!
//! - [`VectorStripe`]: one column per dimension, coloured on the cyan to amber
//!   scale around the canvas colour ([`vector_colour`]), 16 pixels tall. Used
//!   in table cells and inspector rows. Hover reads out the dimension and its
//!   value; a click opens the quilt.
//! - The quilt: the same values folded into a grid ([`quilt_grid`]: 24 by 16
//!   for 384 values, 48 by 32 for 1,536), in a popover, where single cells can
//!   be hovered. It has Copy.
//! - [`VectorProfile`]: 96 buckets as bars above and below zero, with a second
//!   vector overlaid in outline and the shared non-zero count and similarity.
//! - The type line and health badges ([`badge_pill`]), and a note when two
//!   vector properties on one node hold the same values ([`identical_note`]).
//!
//! Both `VECTOR<type>(n)` and `LIST<FLOAT>` are drawn; which lists count is
//! the core's rule ([`VectorData::from_value`]). The numbers behind the
//! pictures (summary, scaling, badges, grid, buckets, similarity, Copy text)
//! are in `relatitor_core::vectors` and tested there. Vectors are read-only:
//! nothing here edits one.
//!
//! The stripe is one canvas, not an element per column: when the stripe is
//! narrower than the vector has values, each pixel column shows the value of
//! largest magnitude in its share, and runs of equal colour are painted as
//! one rectangle ([`stripe_runs`]).
//!
//! [`quilt_grid`]: relatitor_core::vectors::quilt_grid

mod badges;
mod colour;
mod profile;
mod quilt;
mod stripe;

use std::rc::Rc;

use gpui::{AnyElement, App, ClipboardItem, ElementId, div, prelude::*, px};
use relatitor_core::vectors::{self, VectorData, VectorSummary};

use crate::icons::Icon;
use crate::theme::Theme;
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;

use super::Variant;

pub use badges::{badge_pill, identical_note};
pub use colour::vector_colour;
pub use profile::VectorProfile;
pub use stripe::VectorStripe;

/// A vector and its summary, computed once and shared by its pictures.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub data: VectorData,
    pub summary: VectorSummary,
}

impl Picture {
    pub fn new(data: VectorData) -> Rc<Self> {
        let summary = vectors::summary(&data.values);
        Rc::new(Self { data, summary })
    }

    /// The type line: storage, dimension, non-zero count and norm.
    pub fn type_line(&self) -> String {
        vectors::type_line(&self.data, &self.summary)
    }
}

/// What a stripe remembers between frames: the value under the pointer, in
/// the stripe and in its quilt, and whether the quilt is open.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct VectorState {
    pub hovered: Option<usize>,
    pub quilt_hovered: Option<usize>,
    pub quilt_open: bool,
}

/// The id of a part of the element `parent`.
fn child_id(parent: &ElementId, name: &'static str) -> ElementId {
    ElementId::NamedChild(std::sync::Arc::new(parent.clone()), name.into())
}

/// Puts the raw array of `picture` on the clipboard.
pub fn copy_raw_array(picture: &Picture, cx: &mut App) {
    cx.write_to_clipboard(ClipboardItem::new_string(vectors::raw_array(&picture.data)));
}

/// The Copy button: an icon that puts the raw array on the clipboard.
pub fn copy_button(id: impl Into<ElementId>, picture: Rc<Picture>) -> Button {
    Button::icon_only(id, Icon::Copy, "Copy the raw array")
        .on_click(move |_, _, cx| copy_raw_array(&picture, cx))
}

/// The type line in the mono face, cut when it does not fit.
pub fn type_line_view(text: impl Into<gpui::SharedString>, theme: &Theme) -> gpui::Div {
    SMALL
        .apply(div())
        .font_family(MONO.face.family())
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .whitespace_nowrap()
        .text_color(theme.muted)
        .child(text.into())
}

/// A vector in a typed value. Compact, for a table cell: the stripe and the
/// dimension. Expanded, for an inspector row: the type line and badges, then
/// the stripe with Copy. A click on the stripe opens the quilt either way.
pub fn vector_view(data: VectorData, variant: Variant, theme: &Theme) -> AnyElement {
    let picture = Picture::new(data);
    let stripe = VectorStripe::new("vector-stripe", picture.clone());
    match variant {
        Variant::Compact => div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .child(div().flex_1().min_w_0().child(stripe))
            .child(
                SMALL
                    .apply(div())
                    .flex_none()
                    .font_family(MONO.face.family())
                    .text_color(theme.muted)
                    .child(picture.data.dimension().to_string()),
            )
            .into_any_element(),
        Variant::Expanded => {
            let badges = vectors::badges(&picture.summary, None);
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .w_full()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(type_line_view(picture.type_line(), theme))
                        .children(
                            badges
                                .iter()
                                .enumerate()
                                .map(|(i, badge)| badge_pill(("vector-badge", i), badge)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().flex_1().min_w_0().child(stripe))
                        .child(copy_button("vector-copy", picture)),
                )
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests;
