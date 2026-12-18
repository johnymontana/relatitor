//! A switch: on or off, with an optional label beside it.
//!
//! ```ignore
//! Switch::new("safe-mode", self.safe_mode)
//!     .label("Safe mode")
//!     .on_change(cx.listener(|this, on: &bool, _, cx| {
//!         this.safe_mode = *on;
//!         cx.notify();
//!     }))
//! ```
//!
//! The switch is controlled: it draws the value its owner gives it and reports the
//! new value through `on_change`. The track and the label are one control, so
//! clicking either toggles it; it is a tab stop and Enter or Space toggles it. On
//! is drawn in the confirmed colour (`docs/design/tokens.md`), with the knob moved
//! to the end, so the state does not rest on colour alone.

use std::rc::Rc;

use gpui::{App, ElementId, SharedString, Window, div, prelude::*, px};

use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::BODY;

use super::button::{HOVER_MIX, PRESSED_MIX};
use super::interaction::{Interaction, Interactive, Look, focus_ring};

/// The group name that lets the track follow the pointer over the whole control.
const GROUP: &str = "ui-switch";

/// The colours of the track (background and border) and the knob (text) in `state`.
pub fn switch_look(on: bool, state: Interaction, theme: &Theme) -> Look {
    let rest = if on {
        Look::new(theme.ok, theme.on_ok, with_alpha(theme.ok, 0.))
    } else {
        Look::new(theme.raised_2, theme.muted, theme.line_strong)
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            background: mix(rest.background, theme.text, HOVER_MIX * 2.),
            border: if on { rest.border } else { theme.muted },
            ..rest
        },
        Interaction::Pressed => Look {
            background: mix(rest.background, theme.text, PRESSED_MIX * 2.),
            border: if on { rest.border } else { theme.text },
            ..rest
        },
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

type ChangeHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

/// A switch. See the module documentation for an example.
#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    label: Option<SharedString>,
    accessible: Option<(SharedString, SharedString)>,
    disabled: bool,
    preview: Option<Interaction>,
    on_change: Option<ChangeHandler>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>, on: bool) -> Self {
        Self {
            id: id.into(),
            on,
            label: None,
            accessible: None,
            disabled: false,
            preview: None,
            on_change: None,
        }
    }

    /// Text after the switch, part of the control.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Expose a stable identifier and a full name when the visible label
    /// sits beside the switch or is shared by several rows.
    pub fn accessible(
        mut self,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
    ) -> Self {
        self.accessible = Some((id.into(), name.into()));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the switch held in one state (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }

    /// Called with the new value when the switch is toggled.
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let on = self.on;
        let mode = Interactive::new(self.disabled, self.preview);
        let state = mode.base_state();
        let look = switch_look(on, state, &theme);

        let track = div()
            .id("track")
            .flex()
            .flex_none()
            .items_center()
            .when(on, |this| this.justify_end())
            .w(px(26.))
            .h(px(15.))
            .p(px(1.))
            .rounded_full()
            .border_1()
            .child(div().size(px(11.)).rounded_full().bg(look.text));
        let track = Look {
            ring: false,
            ..look
        }
        .paint(track, &theme);
        let track = if mode.is_live() {
            let hover = switch_look(on, Interaction::Hover, &theme);
            let pressed = switch_look(on, Interaction::Pressed, &theme);
            track
                .group_hover(GROUP, move |s| hover.refine(s))
                .group_active(GROUP, move |s| pressed.refine(s))
        } else {
            track
        };

        let control = BODY
            .apply(div().id(self.id))
            .role(gpui::Role::Switch)
            .map(|el| match self.accessible {
                Some((id, name)) => el.accessibility_id(id).aria_label(name),
                None => el.when_some(self.label.clone(), |el, label| el.aria_label(label)),
            })
            .aria_toggled(if on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .when(self.disabled, |el| {
                el.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            })
            .group(GROUP)
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .p(px(2.))
            .rounded(px(4.))
            .text_color(theme.text)
            .child(track)
            .when_some(self.label, |this, label| this.child(label));
        let control = if state == Interaction::Focused {
            control.shadow(focus_ring(&theme))
        } else {
            control
        };
        match mode {
            Interactive::Fixed(Interaction::Disabled) => control
                .opacity(super::interaction::DISABLED_OPACITY)
                .cursor_not_allowed(),
            Interactive::Fixed(_) => control,
            Interactive::Live => {
                let ring = focus_ring(&theme);
                control
                    .tab_index(0)
                    .cursor_pointer()
                    .focus_visible(move |s| s.shadow(ring))
                    .when_some(self.on_change, |this, handler| {
                        this.on_click(move |_, window, cx| handler(&!on, window, cx))
                    })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn on_and_off_show_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for on in [false, true] {
                assert_states_differ(&format!("switch on {on}"), |state| {
                    switch_look(on, state, &theme)
                });
            }
        }
    }

    #[test]
    fn on_is_the_confirmed_colour() {
        for theme in [Theme::dark(), Theme::light()] {
            let on = switch_look(true, Interaction::Rest, &theme);
            assert_eq!(on.background, theme.ok);
            assert_eq!(on.text, theme.on_ok);
            let off = switch_look(false, Interaction::Rest, &theme);
            assert_eq!(off.background, theme.raised_2);
        }
    }
}
