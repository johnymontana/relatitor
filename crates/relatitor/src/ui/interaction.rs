//! What every interactive component shares: its five states, the colours it draws
//! in each ([`Look`]), the keyboard focus ring, and the wiring that gives a live
//! element its hover, pressed and focused styles.
//!
//! A component describes itself with a function from [`Interaction`] to [`Look`],
//! computed from role tokens only. [`Interactive::apply`] then either draws one
//! state for good (the gallery's previews, and disabled controls) or wires all of
//! them to the pointer and the keyboard.
//!
//! ```ignore
//! let looks = |state| button_look(ButtonKind::Primary, state, &theme);
//! let element = Interactive::live().apply(div().id("run"), looks, &theme);
//! ```

use gpui::{BoxShadow, Div, Rgba, Stateful, StyleRefinement, Styled, point, prelude::*, px};

use crate::theme::Theme;

/// How far a disabled control is faded.
pub const DISABLED_OPACITY: f32 = 0.45;

/// The width of the keyboard focus ring, in logical pixels.
pub const FOCUS_RING_WIDTH: f32 = 2.;

/// The gap between a control and its focus ring, in logical pixels.
pub const FOCUS_RING_GAP: f32 = 2.;

/// The states of an interactive component.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Interaction {
    /// Nothing is happening to it.
    Rest,
    /// The pointer is over it.
    Hover,
    /// The pointer button is down on it.
    Pressed,
    /// It has the keyboard focus.
    Focused,
    /// It cannot be used.
    Disabled,
}

impl Interaction {
    /// Every state, in the order the gallery shows them.
    pub const ALL: [Interaction; 5] = [
        Interaction::Rest,
        Interaction::Hover,
        Interaction::Pressed,
        Interaction::Focused,
        Interaction::Disabled,
    ];

    /// The state's name, as the gallery captions it.
    pub fn name(self) -> &'static str {
        match self {
            Interaction::Rest => "rest",
            Interaction::Hover => "hover",
            Interaction::Pressed => "pressed",
            Interaction::Focused => "focused",
            Interaction::Disabled => "disabled",
        }
    }
}

/// The colours a component draws in one state. Every colour is a role token or a
/// shade derived from one with [`crate::theme::mix`] or [`crate::theme::with_alpha`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub background: Rgba,
    pub text: Rgba,
    pub border: Rgba,
    /// Draw the keyboard focus ring.
    pub ring: bool,
    /// Fade the whole control, for the disabled state.
    pub dimmed: bool,
}

impl Look {
    /// A look with no focus ring that is not dimmed.
    pub fn new(background: Rgba, text: Rgba, border: Rgba) -> Self {
        Self {
            background,
            text,
            border,
            ring: false,
            dimmed: false,
        }
    }

    /// The same look with the focus ring.
    pub fn focused(self) -> Self {
        Self { ring: true, ..self }
    }

    /// The same look, faded.
    pub fn disabled(self) -> Self {
        Self {
            dimmed: true,
            ..self
        }
    }

    /// Sets this look's colours on `element`.
    pub fn paint<E: Styled>(self, element: E, theme: &Theme) -> E {
        let element = element
            .bg(self.background)
            .text_color(self.text)
            .border_color(self.border);
        let element = if self.ring {
            element.shadow(focus_ring(theme))
        } else {
            element
        };
        if self.dimmed {
            element.opacity(DISABLED_OPACITY)
        } else {
            element
        }
    }

    /// The colours only, as a style refinement for a hover or pressed style.
    pub fn refine(self, style: StyleRefinement) -> StyleRefinement {
        style
            .bg(self.background)
            .text_color(self.text)
            .border_color(self.border)
    }
}

/// The keyboard focus ring: a band of the accent colour, set off from the control
/// by a gap of the canvas colour, as the design brief draws `:focus-visible`.
pub fn focus_ring(theme: &Theme) -> Vec<BoxShadow> {
    let ring = |colour: Rgba, spread: f32| BoxShadow {
        color: colour.into(),
        offset: point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(spread),
        inset: false,
    };
    vec![
        ring(theme.accent, FOCUS_RING_GAP + FOCUS_RING_WIDTH),
        ring(theme.deep, FOCUS_RING_GAP),
    ]
}

/// The shadow under a floating layer (popover, menu, tooltip), as the design brief
/// draws `.popover`: `0 14px 30px -14px var(--shadow)`.
pub fn overlay_shadow(theme: &Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: theme.shadow.into(),
        offset: point(px(0.), px(14.)),
        blur_radius: px(30.),
        spread_radius: px(-14.),
        inset: false,
    }]
}

/// How an interactive element is drawn: live, or held in one state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Interactive {
    /// Follows the pointer and the keyboard, and is a tab stop.
    #[default]
    Live,
    /// Drawn in one state for good, with no handlers and no tab stop. The gallery
    /// uses this to show every state side by side; a disabled control is
    /// `Fixed(Interaction::Disabled)`.
    Fixed(Interaction),
}

impl Interactive {
    /// Live, unless `disabled`.
    pub fn new(disabled: bool, preview: Option<Interaction>) -> Self {
        match (disabled, preview) {
            (true, _) => Self::Fixed(Interaction::Disabled),
            (false, Some(state)) => Self::Fixed(state),
            (false, None) => Self::Live,
        }
    }

    /// Whether the element takes input: it gets handlers and a tab stop.
    pub fn is_live(self) -> bool {
        self == Self::Live
    }

    /// The state to draw at rest.
    pub fn base_state(self) -> Interaction {
        match self {
            Self::Live => Interaction::Rest,
            Self::Fixed(state) => state,
        }
    }

    /// Draws `element` with `looks`. A live element becomes a tab stop in document
    /// order, shows the pointer cursor, and takes its hover, pressed and focus
    /// styles from `looks`; the focus ring shows only when the keyboard moved the
    /// focus there.
    pub fn apply(
        self,
        element: Stateful<Div>,
        looks: impl Fn(Interaction) -> Look,
        theme: &Theme,
    ) -> Stateful<Div> {
        let element = looks(self.base_state()).paint(element, theme);
        match self {
            Self::Fixed(Interaction::Disabled) => element.cursor_not_allowed(),
            Self::Fixed(_) => element,
            Self::Live => {
                let hover = looks(Interaction::Hover);
                let pressed = looks(Interaction::Pressed);
                let ring = focus_ring(theme);
                element
                    .tab_index(0)
                    .cursor_pointer()
                    .hover(move |style| hover.refine(style))
                    .active(move |style| pressed.refine(style))
                    .focus_visible(move |style| style.shadow(ring))
            }
        }
    }
}

/// Checks that a component's looks make every state visible: hover and pressed
/// differ from rest and from each other, focused adds the ring and disabled fades.
/// The components' tests call this for every variant in both themes.
#[cfg(test)]
pub fn assert_states_differ(name: &str, looks: impl Fn(Interaction) -> Look) {
    let rest = looks(Interaction::Rest);
    let hover = looks(Interaction::Hover);
    let pressed = looks(Interaction::Pressed);
    let focused = looks(Interaction::Focused);
    let disabled = looks(Interaction::Disabled);
    assert_ne!(rest, hover, "{name}: hover looks like rest");
    assert_ne!(hover, pressed, "{name}: pressed looks like hover");
    assert_ne!(rest, pressed, "{name}: pressed looks like rest");
    assert!(
        focused.ring && !rest.ring,
        "{name}: only focus has the ring"
    );
    assert!(
        disabled.dimmed && !rest.dimmed,
        "{name}: only disabled is dimmed"
    );
    assert!(!hover.ring && !pressed.ring && !disabled.ring);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_a_name() {
        let names: Vec<_> = Interaction::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(names, ["rest", "hover", "pressed", "focused", "disabled"]);
    }

    #[test]
    fn disabled_wins_over_a_preview() {
        assert_eq!(
            Interactive::new(true, Some(Interaction::Hover)),
            Interactive::Fixed(Interaction::Disabled)
        );
        assert_eq!(
            Interactive::new(false, Some(Interaction::Pressed)).base_state(),
            Interaction::Pressed
        );
        assert!(Interactive::new(false, None).is_live());
        assert!(!Interactive::new(false, Some(Interaction::Rest)).is_live());
    }

    #[test]
    fn the_focus_ring_is_accent_around_a_canvas_gap() {
        for theme in [Theme::dark(), Theme::light()] {
            let ring = focus_ring(&theme);
            assert_eq!(ring.len(), 2);
            assert_eq!(ring[0].color, theme.accent.into());
            assert_eq!(ring[1].color, theme.deep.into());
            assert!(ring[0].spread_radius > ring[1].spread_radius);
        }
    }
}
