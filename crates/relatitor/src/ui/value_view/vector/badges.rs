//! Health badges and the note for identical vector properties.

use gpui::{AnyElement, ElementId, div, prelude::*, px};
use relatitor_core::vectors::VectorBadge;

use crate::icons::{Icon, icon};
use crate::theme::Theme;
use crate::typography::{MONO, SMALL};
use crate::ui::pill::{Pill, PillTone};

/// The icon and tone of a badge. Every badge carries its word and an icon, so
/// colour is never the only signal (ADR-0018).
pub fn badge_look(badge: &VectorBadge) -> (Icon, PillTone) {
    if badge.is_warning() {
        (Icon::Warning, PillTone::Warning)
    } else {
        (Icon::Info, PillTone::Neutral)
    }
}

/// A badge as a pill: sparse and not normalized are facts (neutral); all zero
/// and wrong dimension are warnings.
pub fn badge_pill(id: impl Into<ElementId>, badge: &VectorBadge) -> Pill {
    let (glyph, tone) = badge_look(badge);
    Pill::new(id, badge.label()).icon(glyph).tone(tone)
}

/// A note that names the vector properties of one node that hold the same
/// values, one line per pair, or `None` when there are none.
pub fn identical_note(pairs: &[(&str, &str)], theme: &Theme) -> Option<AnyElement> {
    if pairs.is_empty() {
        return None;
    }
    let name = |text: &str| {
        div()
            .font_family(MONO.face.family())
            .text_color(theme.text)
            .child(text.to_owned())
    };
    Some(
        SMALL
            .apply(div())
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_color(theme.muted)
            .children(pairs.iter().map(|(a, b)| {
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(icon(Icon::Info).size(px(12.)))
                    .child(name(a))
                    .child("and")
                    .child(name(b))
                    .child("hold the same values.")
            }))
            .into_any_element(),
    )
}
