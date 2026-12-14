//! Pills: a short status or setting in a rounded outline, in the mono face.
//!
//! ```ignore
//! Pill::new("mode", "Read-only · snapshot").icon(Icon::Lock)
//! Pill::new("checks", "12 checks passed").tone(PillTone::Confirmed).dot()
//! Pill::new("timeout", "timeout 30 s").on_click(|_, _, cx| edit_timeout(cx))
//! ```
//!
//! Confirmed, warning and danger always carry a word, and usually an icon or a dot
//! too, so colour is never the only signal (`docs/design/tokens.md`). A pill with
//! a click handler, such as a guardrail pill in the query toolbar, is a control:
//! it is a tab stop and has hover, pressed, focused and disabled states. A pill
//! without one is a label and takes no input.

use std::rc::Rc;

use gpui::{App, ClickEvent, ElementId, Rgba, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, with_alpha};
use crate::typography::CAPTION;

use super::interaction::{Interaction, Interactive, Look};

/// What a pill says about its subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PillTone {
    /// A fact or a setting: muted text.
    Neutral,
    /// Something checked and found good.
    Confirmed,
    /// Something to look at.
    Warning,
    /// Something failed or destructive.
    Danger,
    /// A state to tell apart from the neutral one at a glance, in the accent
    /// colour, such as `Read-only · live` beside a frozen snapshot (ADR-0006).
    Accent,
}

impl PillTone {
    pub const ALL: [PillTone; 5] = [
        PillTone::Neutral,
        PillTone::Confirmed,
        PillTone::Warning,
        PillTone::Danger,
        PillTone::Accent,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PillTone::Neutral => "neutral",
            PillTone::Confirmed => "confirmed",
            PillTone::Warning => "warning",
            PillTone::Danger => "danger",
            PillTone::Accent => "accent",
        }
    }

    /// The text colour and how strongly the outline shows it.
    fn colours(self, theme: &Theme) -> (Rgba, Rgba) {
        match self {
            PillTone::Neutral => (theme.muted, theme.line_strong),
            PillTone::Confirmed => (theme.ok, with_alpha(theme.ok, 0.45)),
            PillTone::Warning => (theme.warn, with_alpha(theme.warn, 0.5)),
            PillTone::Danger => (theme.danger, with_alpha(theme.danger, 0.45)),
            PillTone::Accent => (theme.accent, with_alpha(theme.accent, 0.5)),
        }
    }
}

/// The colours of a pill of `tone` in `state`.
pub fn pill_look(tone: PillTone, state: Interaction, theme: &Theme) -> Look {
    let (text, border) = tone.colours(theme);
    let rest = Look::new(with_alpha(text, 0.), text, border);
    let wash = |alpha: f32| match tone {
        PillTone::Neutral => with_alpha(theme.text, alpha),
        _ => with_alpha(text, alpha),
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            background: wash(0.08),
            border: text,
            ..rest
        },
        Interaction::Pressed => Look {
            background: wash(0.18),
            border: text,
            ..rest
        },
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

/// What sits before the pill's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lead {
    None,
    Icon(Icon),
    Dot,
}

/// A pill. See the module documentation for examples.
#[derive(IntoElement)]
pub struct Pill {
    id: ElementId,
    text: SharedString,
    tone: PillTone,
    lead: Lead,
    disabled: bool,
    preview: Option<Interaction>,
    bounded_label: Option<(gpui::Pixels, SharedString)>,
    on_click: Option<crate::ui::button::ClickHandler>,
}

impl Pill {
    pub fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            tone: PillTone::Neutral,
            lead: Lead::None,
            disabled: false,
            preview: None,
            bounded_label: None,
            on_click: None,
        }
    }

    pub fn tone(mut self, tone: PillTone) -> Self {
        self.tone = tone;
        self
    }

    /// An icon before the text, in the text colour.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.lead = Lead::Icon(icon);
        self
    }

    /// Reserve the icon and insets. Only the middle of the label can
    /// disappear, with the full identity available on focus or hover.
    pub fn bounded_label(mut self, width: gpui::Pixels, full: impl Into<SharedString>) -> Self {
        self.bounded_label = Some((width, full.into()));
        self
    }

    /// A small dot before the text, in the text colour.
    pub fn dot(mut self) -> Self {
        self.lead = Lead::Dot;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws the pill as a control held in one state (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }

    /// Makes the pill a control.
    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Pill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tone = self.tone;
        let element = CAPTION
            .apply(div().id(self.id.clone()))
            // Pills keep their text as written: the caption face, without capitals.
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .h(px(22.))
            .px(px(8.))
            .rounded_full()
            .border_1()
            .map(|this| match self.lead {
                Lead::None => this,
                Lead::Icon(each) => this.child(icon(each).size(px(12.))),
                Lead::Dot => this.child(
                    div()
                        .size(px(6.))
                        .flex_none()
                        .rounded_full()
                        .bg(tone.colours(&theme).0),
                ),
            })
            .map(|el| {
                if let Some((width, full)) = self.bounded_label {
                    let key = self.id.clone();
                    let pill = el
                        .max_w(width)
                        .role(gpui::Role::Button)
                        .aria_label(self.text.clone())
                        .child(
                            div()
                                .debug_selector(move || format!("{key}-label"))
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_middle()
                                .child(self.text),
                        );
                    super::tooltip::Tooltip::on_focus_and_hover(
                        pill, self.id, full, 26., window, cx,
                    )
                } else {
                    el.child(self.text)
                }
            });
        let looks = |state| pill_look(tone, state, &theme);
        // A pill is a control only when it has something to do, or when the gallery
        // shows its control states.
        if self.on_click.is_none() && self.preview.is_none() && !self.disabled {
            return looks(Interaction::Rest).paint(element, &theme);
        }
        let mode = Interactive::new(self.disabled, self.preview);
        mode.apply(element, looks, &theme)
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
    fn every_tone_shows_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for tone in PillTone::ALL {
                assert_states_differ(tone.name(), |state| pill_look(tone, state, &theme));
            }
        }
    }

    #[test]
    fn tones_use_their_status_colours() {
        for theme in [Theme::dark(), Theme::light()] {
            let text = |tone| pill_look(tone, Interaction::Rest, &theme).text;
            assert_eq!(text(PillTone::Neutral), theme.muted);
            assert_eq!(text(PillTone::Confirmed), theme.ok);
            assert_eq!(text(PillTone::Warning), theme.warn);
            assert_eq!(text(PillTone::Danger), theme.danger);
            assert_eq!(text(PillTone::Accent), theme.accent);
        }
    }
}
