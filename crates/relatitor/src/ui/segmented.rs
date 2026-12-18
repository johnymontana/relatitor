//! A segmented control: a few mutually exclusive choices side by side, such as
//! the theme's Auto, Dark and Light.
//!
//! ```ignore
//! SegmentedControl::new("theme")
//!     .option(Segment::new("Auto"))
//!     .option(Segment::new("Dark"))
//!     .option(Segment::new("Light"))
//!     .selected(self.theme_index)
//!     .on_select(cx.listener(|this, ix: &usize, _, cx| {
//!         this.theme_index = *ix;
//!         cx.notify();
//!     }))
//! ```
//!
//! The control is controlled: it draws the choice its owner gives and reports a
//! new one through `on_select`. Each segment is a tab stop; Enter or Space picks
//! the focused segment.

use std::rc::Rc;

use gpui::{App, ElementId, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::BODY;

use super::button::{HOVER_MIX, PRESSED_MIX};
use super::interaction::{Interaction, Interactive, Look};

/// The colours of one segment.
pub fn segment_look(selected: bool, state: Interaction, theme: &Theme) -> Look {
    let clear = with_alpha(theme.text, 0.);
    let rest = if selected {
        Look::new(theme.accent, theme.on_accent, clear)
    } else {
        Look::new(clear, theme.text, clear)
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            background: if selected {
                mix(theme.accent, theme.text, HOVER_MIX * 2.)
            } else {
                theme.raised_2
            },
            ..rest
        },
        Interaction::Pressed => Look {
            background: if selected {
                mix(theme.accent, theme.text, PRESSED_MIX * 2.)
            } else {
                mix(theme.raised_2, theme.text, PRESSED_MIX)
            },
            ..rest
        },
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

/// One choice of a [`SegmentedControl`].
pub struct Segment {
    label: SharedString,
    icon: Option<Icon>,
    help: Option<SharedString>,
    disabled: bool,
    preview: Option<Interaction>,
}

impl Segment {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            help: None,
            disabled: false,
            preview: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn help(mut self, text: impl Into<SharedString>) -> Self {
        self.help = Some(text.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Draws this segment held in one state (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }
}

type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// A segmented control. See the module documentation for an example.
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    segments: Vec<Segment>,
    selected: usize,
    wrap: bool,
    on_select: Option<SelectHandler>,
}

impl SegmentedControl {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            segments: Vec::new(),
            selected: 0,
            wrap: false,
            on_select: None,
        }
    }

    pub fn option(mut self, segment: Segment) -> Self {
        self.segments.push(segment);
        self
    }

    pub fn selected(mut self, index: usize) -> Self {
        self.selected = index;
        self
    }

    /// Wrap whole segments onto another line when the control would be too wide.
    pub fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// Called with a segment's index when it is picked.
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let selected_index = self.selected;
        let on_select = self.on_select;
        BODY.apply(div().id(self.id.clone()))
            .role(gpui::Role::RadioGroup)
            .flex()
            .flex_none()
            .when(self.wrap, |this| this.max_w_full().flex_wrap())
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(7.))
            .bg(theme.ground)
            .border_1()
            .border_color(theme.line)
            .children(
                self.segments
                    .into_iter()
                    .enumerate()
                    .map(|(index, segment)| {
                        let selected = index == selected_index;
                        let mode = Interactive::new(segment.disabled, segment.preview);
                        let element = div()
                            .id(index)
                            .role(gpui::Role::RadioButton)
                            .aria_label(segment.label.clone())
                            .aria_selected(selected)
                            // AccessKit on macOS reads a radio button's value from toggled.
                            .aria_toggled(if selected {
                                gpui::Toggled::True
                            } else {
                                gpui::Toggled::False
                            })
                            .when(segment.disabled, |el| {
                                el.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                            })
                            .when_some(segment.help, |el, text| {
                                el.aria_description(text.clone())
                                    .tooltip(super::tooltip::Tooltip::text(text, None))
                            })
                            .debug_selector(|| format!("{}-{index}", self.id))
                            .flex()
                            .when(self.wrap, |this| this.flex_none())
                            .items_center()
                            .gap(px(6.))
                            .h(px(24.))
                            .px(px(12.))
                            .rounded(px(5.))
                            .border_1()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when_some(segment.icon, |this, each| {
                                this.child(icon(each).size(px(13.)))
                            })
                            .child(segment.label);
                        let element = mode.apply(
                            element,
                            |state| segment_look(selected, state, &theme),
                            &theme,
                        );
                        element.when_some(
                            on_select.clone().filter(|_| mode.is_live()),
                            |this, handler| {
                                this.on_click(move |_, window, cx| handler(&index, window, cx))
                            },
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn segments_show_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for selected in [false, true] {
                assert_states_differ(&format!("segment selected {selected}"), |state| {
                    segment_look(selected, state, &theme)
                });
            }
        }
    }

    #[test]
    fn the_selected_segment_is_the_accent() {
        let theme = Theme::light();
        let look = segment_look(true, Interaction::Rest, &theme);
        assert_eq!(
            (look.background, look.text),
            (theme.accent, theme.on_accent)
        );
    }
}
