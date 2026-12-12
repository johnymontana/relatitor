//! Vectors in a typed value. For now only the type line, such as
//! `VECTOR<FLOAT32>(1536)`. The vector pictures issue (#32) replaces this
//! file; the rest of the value view calls only [`vector_view`].

use gpui::{AnyElement, div, prelude::*};
use relatitor_core::result::Vector;

use crate::theme::Theme;
use crate::typography::MONO;

use super::Variant;

/// A vector's type and dimensions, in the mono face.
pub fn vector_view(v: &Vector, variant: Variant, theme: &Theme) -> AnyElement {
    let line = MONO
        .apply(div())
        .min_w_0()
        .overflow_hidden()
        .text_ellipsis()
        .text_color(theme.text)
        .child(v.type_name());
    match variant {
        Variant::Compact | Variant::Expanded => line.into_any_element(),
    }
}
