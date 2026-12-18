//! Buttons: default, primary, danger and icon-only.
//!
//! ```ignore
//! Button::new("run", "Run")
//!     .kind(ButtonKind::Primary)
//!     .icon(Icon::Play)
//!     .on_click(|_, _, cx| run_query(cx))
//! Button::icon_only("zoom-in", Icon::ZoomIn, "Zoom in")
//! Button::new("delete", "Delete").kind(ButtonKind::Danger).disabled(true)
//! ```
//!
//! A button is a tab stop; Enter or Space on the focused button clicks it. An
//! icon-only button carries its label as a tooltip, so its meaning is never only
//! the picture.

use std::rc::Rc;

use gpui::{App, ClickEvent, ElementId, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::BODY;

use super::interaction::{Interaction, Interactive, Look};
use super::tooltip::Tooltip;

/// The four kinds of button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ButtonKind {
    /// Most actions: a raised surface with a line around it.
    Default,
    /// The one main action of a view, such as Run: the accent fill.
    Primary,
    /// An action that deletes or cannot be undone: danger text, filled when pressed.
    Danger,
    /// A square button with only an icon: no fill until the pointer is over it.
    IconOnly,
}

impl ButtonKind {
    /// Every kind, in the order the gallery shows them.
    pub const ALL: [ButtonKind; 4] = [
        ButtonKind::Default,
        ButtonKind::Primary,
        ButtonKind::Danger,
        ButtonKind::IconOnly,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ButtonKind::Default => "default",
            ButtonKind::Primary => "primary",
            ButtonKind::Danger => "danger",
            ButtonKind::IconOnly => "icon-only",
        }
    }
}

/// How much a hover or a press moves a fill toward the text colour.
pub(crate) const HOVER_MIX: f32 = 0.08;
pub(crate) const PRESSED_MIX: f32 = 0.18;

/// The colours of a button of `kind` in `state`.
pub fn button_look(kind: ButtonKind, state: Interaction, theme: &Theme) -> Look {
    let clear = with_alpha(theme.text, 0.);
    let rest = match kind {
        ButtonKind::Default => Look::new(theme.raised, theme.text, theme.line_strong),
        ButtonKind::Primary => Look::new(theme.accent, theme.on_accent, clear),
        ButtonKind::Danger => Look::new(theme.raised, theme.danger, with_alpha(theme.danger, 0.45)),
        ButtonKind::IconOnly => Look::new(clear, theme.text, clear),
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
        Interaction::Hover => match kind {
            ButtonKind::Default => Look {
                background: theme.raised_2,
                ..rest
            },
            ButtonKind::Primary => Look {
                background: mix(theme.accent, theme.text, HOVER_MIX * 2.),
                ..rest
            },
            ButtonKind::Danger => Look {
                background: with_alpha(theme.danger, 0.14),
                border: theme.danger,
                ..rest
            },
            ButtonKind::IconOnly => Look {
                background: theme.raised_2,
                ..rest
            },
        },
        Interaction::Pressed => match kind {
            ButtonKind::Default | ButtonKind::IconOnly => Look {
                background: mix(theme.raised_2, theme.text, PRESSED_MIX),
                border: theme.line_strong,
                ..rest
            },
            ButtonKind::Primary => Look {
                background: mix(theme.accent, theme.text, PRESSED_MIX * 2.),
                ..rest
            },
            ButtonKind::Danger => Look::new(theme.danger, theme.on_danger, theme.danger),
        },
    }
}

pub(crate) type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A button. See the module documentation for examples.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    aria_label: Option<SharedString>,
    kind: ButtonKind,
    icon: Option<Icon>,
    disabled: bool,
    preview: Option<Interaction>,
    focus: Option<gpui::FocusHandle>,
    on_click: Option<ClickHandler>,
}

impl Button {
    /// A default button with a label.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            aria_label: None,
            kind: ButtonKind::Default,
            icon: None,
            disabled: false,
            preview: None,
            focus: None,
            on_click: None,
        }
    }

    /// A square button that shows only `icon`. `label` is its tooltip.
    pub fn icon_only(id: impl Into<ElementId>, icon: Icon, label: impl Into<SharedString>) -> Self {
        Self::new(id, label).kind(ButtonKind::IconOnly).icon(icon)
    }

    /// Include context for controls whose visible label is repeated, e.g. a table cell.
    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }

    pub fn kind(mut self, kind: ButtonKind) -> Self {
        self.kind = kind;
        self
    }

    /// Let a dialog place keyboard focus on a particular button.
    pub fn track_focus(mut self, handle: &gpui::FocusHandle) -> Self {
        self.focus = Some(handle.clone().tab_stop(true));
        self
    }

    /// An icon before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the button in one state for good, with no handlers (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mode = Interactive::new(self.disabled, self.preview);
        let kind = self.kind;
        let icon_only = kind == ButtonKind::IconOnly;
        let element = BODY
            .apply(div().id(self.id))
            .when_some(self.focus, |el, focus| el.track_focus(&focus))
            .role(gpui::Role::Button)
            .aria_label(self.aria_label.unwrap_or_else(|| self.label.clone()))
            .when(self.disabled, |el| {
                el.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            })
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .h(px(26.))
            .border_1()
            .rounded(px(6.))
            .font_weight(if kind == ButtonKind::Primary {
                gpui::FontWeight::SEMIBOLD
            } else {
                gpui::FontWeight::MEDIUM
            })
            .map(|this| {
                if icon_only {
                    this.w(px(26.))
                } else {
                    this.px(px(10.))
                }
            })
            .when_some(self.icon, |this, each| {
                this.child(icon(each).size(px(if icon_only { 15. } else { 13. })))
            })
            .when(!icon_only, |this| this.child(self.label.clone()));
        let element = mode.apply(element, |state| button_look(kind, state, &theme), &theme);
        let label = self.label;
        element
            .when(icon_only && mode.is_live(), |this| {
                this.tooltip(Tooltip::text(label.clone(), None))
            })
            .when_some(self.on_click.filter(|_| mode.is_live()), |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn every_kind_shows_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for kind in ButtonKind::ALL {
                assert_states_differ(kind.name(), |state| button_look(kind, state, &theme));
            }
        }
    }

    #[test]
    fn primary_is_the_accent_and_danger_is_the_danger_colour() {
        for theme in [Theme::dark(), Theme::light()] {
            let primary = button_look(ButtonKind::Primary, Interaction::Rest, &theme);
            assert_eq!(primary.background, theme.accent);
            assert_eq!(primary.text, theme.on_accent);
            let danger = button_look(ButtonKind::Danger, Interaction::Rest, &theme);
            assert_eq!(danger.text, theme.danger);
            let pressed = button_look(ButtonKind::Danger, Interaction::Pressed, &theme);
            assert_eq!(pressed.background, theme.danger);
            assert_eq!(pressed.text, theme.on_danger);
        }
    }

    #[test]
    fn icon_only_has_no_fill_at_rest() {
        let theme = Theme::dark();
        let look = button_look(ButtonKind::IconOnly, Interaction::Rest, &theme);
        assert_eq!(look.background.a, 0.);
    }
}
