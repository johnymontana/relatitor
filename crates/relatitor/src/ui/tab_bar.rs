//! Tab bars: the primary row of a database's tabs, and the secondary row of
//! Explore's lenses (`docs/design/screens.md`, "Shell").
//!
//! ```ignore
//! TabBar::new("db-tabs", TabBarKind::Primary)
//!     .tab(Tab::new("Overview"))
//!     .tab(Tab::new("Query").icon(Icon::Code))
//!     .selected(self.tab)
//!     .on_select(cx.listener(|this, ix: &usize, _, cx| {
//!         this.tab = *ix;
//!         cx.notify();
//!     }))
//! ```
//!
//! The bar is controlled: it draws the tab its owner says is selected and reports
//! a choice through `on_select`. Each tab is a tab stop; Enter or Space selects
//! the focused tab. A tab can carry a tooltip, such as the reason a disabled
//! lens is not offered.

use std::rc::Rc;

use gpui::{App, ElementId, SharedString, Window, div, prelude::*, px};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::{BODY, SMALL};

use super::button::HOVER_MIX;
use super::interaction::{Interaction, Interactive, Look};
use super::tooltip::Tooltip;

/// Which row of tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TabBarKind {
    /// A database's tabs: text on the panel, the selected one underlined in the
    /// accent colour.
    Primary,
    /// A second row inside a tab, such as Explore's lenses: smaller, the selected
    /// one on a raised fill.
    Secondary,
}

impl TabBarKind {
    pub const ALL: [TabBarKind; 2] = [TabBarKind::Primary, TabBarKind::Secondary];

    pub fn name(self) -> &'static str {
        match self {
            TabBarKind::Primary => "primary",
            TabBarKind::Secondary => "secondary",
        }
    }
}

/// The width of the primary tab's underline.
const UNDERLINE: f32 = 2.;

/// The colours of one tab.
pub fn tab_look(kind: TabBarKind, selected: bool, state: Interaction, theme: &Theme) -> Look {
    let clear = with_alpha(theme.text, 0.);
    let rest = match (kind, selected) {
        (TabBarKind::Primary, false) => Look::new(clear, theme.muted, clear),
        (TabBarKind::Primary, true) => Look::new(clear, theme.text, theme.accent),
        (TabBarKind::Secondary, false) => Look::new(clear, theme.muted, clear),
        (TabBarKind::Secondary, true) => Look::new(theme.raised_2, theme.text, theme.line_strong),
    };
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            background: if selected && kind == TabBarKind::Secondary {
                mix(theme.raised_2, theme.text, HOVER_MIX)
            } else {
                with_alpha(theme.text, 0.06)
            },
            text: theme.text,
            border: if selected {
                rest.border
            } else {
                theme.line_strong
            },
            ..rest
        },
        Interaction::Pressed => Look {
            background: with_alpha(theme.text, 0.12),
            text: theme.text,
            border: if selected {
                rest.border
            } else {
                theme.line_strong
            },
            ..rest
        },
        Interaction::Focused => rest.focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

/// One tab of a [`TabBar`].
pub struct Tab {
    label: SharedString,
    icon: Option<Icon>,
    disabled: bool,
    tooltip: Option<SharedString>,
    preview: Option<Interaction>,
}

impl Tab {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            disabled: false,
            tooltip: None,
            preview: None,
        }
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

    /// Words shown on hover, also while the tab is disabled.
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// Draws this tab held in one state (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self
    }
}

type SelectHandler = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// A row of tabs. See the module documentation for an example.
#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    kind: TabBarKind,
    tabs: Vec<Tab>,
    selected: usize,
    on_select: Option<SelectHandler>,
}

impl TabBar {
    pub fn new(id: impl Into<ElementId>, kind: TabBarKind) -> Self {
        Self {
            id: id.into(),
            kind,
            tabs: Vec::new(),
            selected: 0,
            on_select: None,
        }
    }

    pub fn tab(mut self, tab: Tab) -> Self {
        self.tabs.push(tab);
        self
    }

    /// The index of the selected tab.
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = index;
        self
    }

    /// Called with a tab's index when it is chosen.
    pub fn on_select(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TabBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let kind = self.kind;
        let bar = div()
            .id(self.id)
            .role(gpui::Role::TabList)
            .flex()
            .flex_none()
            .items_center();
        let bar = match kind {
            TabBarKind::Primary => bar
                .gap(px(2.))
                .px(px(12.))
                .border_b_1()
                .border_color(theme.line)
                .bg(theme.ground),
            TabBarKind::Secondary => bar.gap(px(4.)).py(px(4.)),
        };
        let on_select = self.on_select;
        let selected_index = self.selected;
        bar.children(self.tabs.into_iter().enumerate().map(|(index, tab)| {
            let selected = index == selected_index;
            let mode = Interactive::new(tab.disabled, tab.preview);
            let style = if kind == TabBarKind::Primary {
                BODY
            } else {
                SMALL
            };
            let selector = format!("tab-{}", tab.label);
            let element = style
                .apply(div().id(index))
                .role(gpui::Role::Tab)
                .aria_label(tab.label.clone())
                .aria_selected(selected)
                .when(tab.disabled, |el| {
                    el.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                })
                // Lets tests find a tab by its label: `tab-Query`.
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .gap(px(6.))
                .font_weight(gpui::FontWeight::MEDIUM)
                .map(|this| match kind {
                    TabBarKind::Primary => this
                        .px(px(11.))
                        .py(px(8.))
                        .border_b(px(UNDERLINE))
                        .rounded_t(px(4.)),
                    TabBarKind::Secondary => this.px(px(10.)).h(px(24.)).border_1().rounded(px(5.)),
                })
                .when_some(tab.icon, |this, each| this.child(icon(each).size(px(14.))))
                .when_some(tab.tooltip, |this, text| {
                    this.tooltip(Tooltip::text(text, None))
                })
                .child(tab.label);
            let element = mode.apply(
                element,
                |state| tab_look(kind, selected, state, &theme),
                &theme,
            );
            element.when_some(
                on_select.clone().filter(|_| mode.is_live()),
                |this, handler| this.on_click(move |_, window, cx| handler(&index, window, cx)),
            )
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn every_tab_shows_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for kind in TabBarKind::ALL {
                for selected in [false, true] {
                    let name = format!("{} tab, selected {selected}", kind.name());
                    assert_states_differ(&name, |state| tab_look(kind, selected, state, &theme));
                }
            }
        }
    }

    #[test]
    fn the_selected_primary_tab_is_underlined_in_the_accent() {
        for theme in [Theme::dark(), Theme::light()] {
            let on = tab_look(TabBarKind::Primary, true, Interaction::Rest, &theme);
            let off = tab_look(TabBarKind::Primary, false, Interaction::Rest, &theme);
            assert_eq!(on.border, theme.accent);
            assert_eq!(on.text, theme.text);
            assert_eq!(off.text, theme.muted);
            assert_eq!(off.border.a, 0.);
        }
    }
}
