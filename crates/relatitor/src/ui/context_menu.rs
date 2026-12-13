//! Context menus: the actions for what was right-clicked, at the pointer.
//!
//! ```ignore
//! // On a right click, or Shift-F10 on a focused target:
//! let menu = ContextMenu::new(window, cx, |menu| {
//!     menu.item(MenuItem::new("Expand neighbours").icon(Icon::Expand).on_select(expand))
//!         .item(MenuItem::new("Copy id").shortcut("⌘C").on_select(copy_id))
//!         .separator()
//!         .item(MenuItem::new("Delete node").danger().on_select(delete))
//! });
//! cx.subscribe(&menu, |this, _, _: &DismissEvent, cx| {
//!     this.menu = None;
//!     cx.notify();
//! })
//! .detach();
//! self.menu = Some((menu, event.position));
//! // In render:
//! .when_some(self.menu.clone(), |this, (menu, at)| {
//!     this.child(deferred(anchored().position(at).child(menu)).with_priority(2))
//! })
//! ```
//!
//! The menu takes the keyboard focus when it opens. Up and Down move the
//! highlight, skipping disabled items; Enter picks the highlighted item; Escape or
//! a click outside closes it. Those keys are bound in the `ContextMenu` key context
//! only (ADR-0010). The click outside only closes the menu: it does not also reach
//! what is under it, so a click on the graph page that closes a menu does not
//! select or drag anything there. Over the graph page the menu is a GPUI element on
//! macOS only (ADR-0011).

use std::rc::Rc;

use gpui::{
    App, Context, DismissEvent, EventEmitter, FocusHandle, Focusable, KeyBinding, SharedString,
    Window, actions, div, prelude::*, px,
};

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::{BODY, MONO};

use super::interaction::{DISABLED_OPACITY, overlay_shadow};

actions!(
    context_menu,
    [
        /// Highlight the next item.
        SelectNext,
        /// Highlight the previous item.
        SelectPrevious,
        /// Pick the highlighted item.
        Confirm,
        /// Close the menu.
        Cancel,
    ]
);

/// The key context of an open context menu.
pub const CONTEXT: &str = "ContextMenu";

/// The menu's keys, bound in its own context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    vec![
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("space", Confirm, context),
        KeyBinding::new("escape", Cancel, context),
    ]
}

/// The state of one menu item, for drawing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemState {
    Rest,
    /// The pointer is over it.
    Hover,
    /// The pointer button is down on it.
    Pressed,
    /// The keyboard highlight is on it.
    Highlighted,
    Disabled,
}

/// The background and text colour of an item.
pub fn item_colours(danger: bool, state: ItemState, theme: &Theme) -> (gpui::Rgba, gpui::Rgba) {
    let text = if danger { theme.danger } else { theme.text };
    let clear = with_alpha(theme.text, 0.);
    match state {
        ItemState::Rest | ItemState::Disabled => (clear, text),
        ItemState::Hover => (theme.raised_2, text),
        ItemState::Pressed => (mix(theme.raised_2, theme.text, 0.18), text),
        ItemState::Highlighted if danger => (theme.danger, theme.on_danger),
        ItemState::Highlighted => (theme.accent, theme.on_accent),
    }
}

type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// One entry of a context menu.
pub struct MenuItem {
    label: SharedString,
    icon: Option<Icon>,
    shortcut: Option<SharedString>,
    danger: bool,
    disabled: bool,
    selector: Option<SharedString>,
    on_select: Option<SelectHandler>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            shortcut: None,
            danger: false,
            disabled: false,
            selector: None,
            on_select: None,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The keys for the same action elsewhere, shown at the end in the mono face.
    pub fn shortcut(mut self, keys: impl Into<SharedString>) -> Self {
        self.shortcut = Some(keys.into());
        self
    }

    /// A destructive action, drawn in the danger colour.
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The name tests find the item by (`debug_selector`).
    pub fn selector(mut self, name: impl Into<SharedString>) -> Self {
        self.selector = Some(name.into());
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

/// An entry: an item or a separator line.
enum Entry {
    Item(MenuItem),
    Separator,
}

/// A context menu. See the module documentation.
pub struct ContextMenu {
    focus_handle: FocusHandle,
    entries: Vec<Entry>,
    /// The index into `entries` of the highlighted item.
    highlighted: Option<usize>,
    /// Draws one item held in a state, taking no input (the gallery).
    preview: Vec<(usize, ItemState)>,
}

impl EventEmitter<DismissEvent> for ContextMenu {}

impl Focusable for ContextMenu {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ContextMenu {
    /// Builds a menu with `build` and gives it the keyboard focus.
    pub fn new(
        window: &mut Window,
        cx: &mut App,
        build: impl FnOnce(ContextMenu) -> ContextMenu,
    ) -> gpui::Entity<Self> {
        let menu = cx.new(|cx| build(Self::empty(cx)));
        let handle = menu.read(cx).focus_handle.clone();
        window.focus(&handle, cx);
        menu
    }

    /// A menu with no entries.
    pub fn empty(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            entries: Vec::new(),
            highlighted: None,
            preview: Vec::new(),
        }
    }

    pub fn item(mut self, item: MenuItem) -> Self {
        self.entries.push(Entry::Item(item));
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    /// Holds entry `index` in `state` and takes no input (the gallery).
    pub fn preview(mut self, index: usize, state: ItemState) -> Self {
        self.preview.push((index, state));
        self
    }

    /// The index of the highlighted entry.
    #[cfg(test)]
    pub fn highlighted(&self) -> Option<usize> {
        self.highlighted
    }

    fn selectable(&self) -> Vec<usize> {
        self.entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| match entry {
                Entry::Item(item) if !item.disabled => Some(index),
                _ => None,
            })
            .collect()
    }

    /// Moves the highlight `step` selectable items along, wrapping around.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let selectable = self.selectable();
        if selectable.is_empty() {
            return;
        }
        let position = self
            .highlighted
            .and_then(|current| selectable.iter().position(|&i| i == current));
        let next = match (position, forward) {
            (None, true) => 0,
            (None, false) => selectable.len() - 1,
            (Some(p), true) => (p + 1) % selectable.len(),
            (Some(p), false) => (p + selectable.len() - 1) % selectable.len(),
        };
        self.highlighted = Some(selectable[next]);
        cx.notify();
    }

    fn select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.step(true, cx);
    }

    fn select_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        self.step(false, cx);
    }

    fn confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.highlighted {
            self.pick(index, window, cx);
        }
    }

    fn cancel(&mut self, _: &Cancel, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Entry::Item(item)) = self.entries.get(index) else {
            return;
        };
        if item.disabled {
            return;
        }
        let handler = item.on_select.clone();
        cx.emit(DismissEvent);
        if let Some(handler) = handler {
            handler(window, cx);
        }
    }
}

impl Render for ContextMenu {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let live = self.preview.is_empty();
        let menu = BODY
            .apply(div().id("context-menu"))
            .flex()
            .flex_col()
            .min_w(px(200.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(theme.ground)
            .text_color(theme.text)
            .border_1()
            .border_color(theme.line_strong)
            .shadow(overlay_shadow(&theme));
        let menu = if live {
            menu.key_context(CONTEXT)
                .track_focus(&self.focus_handle)
                .on_action(cx.listener(Self::select_next))
                .on_action(cx.listener(Self::select_previous))
                .on_action(cx.listener(Self::confirm))
                .on_action(cx.listener(Self::cancel))
                // The click that closes the menu only closes it: it does not also
                // reach what is under it, such as the graph page (ADR-0011).
                .on_mouse_down_out(cx.listener(|_, _, _, cx| {
                    cx.emit(DismissEvent);
                    cx.stop_propagation();
                }))
        } else {
            menu
        };
        let highlighted = self.highlighted;
        let preview = self.preview.clone();
        let rows = self.entries.iter().enumerate().map(|(index, entry)| {
            let item = match entry {
                Entry::Separator => {
                    return div()
                        .my(px(4.))
                        .mx(px(6.))
                        .h(px(1.))
                        .bg(theme.line)
                        .into_any_element();
                }
                Entry::Item(item) => item,
            };
            let shown = preview.iter().find(|(i, _)| *i == index).map(|(_, s)| *s);
            let state = match shown {
                Some(state) => state,
                _ if item.disabled => ItemState::Disabled,
                _ if highlighted == Some(index) => ItemState::Highlighted,
                _ => ItemState::Rest,
            };
            let (background, text) = item_colours(item.danger, state, &theme);
            let row = div()
                .id(index)
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(5.))
                .bg(background)
                .text_color(text)
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .when_some(item.icon, |this, each| this.child(icon(each).size(px(14.)))),
                )
                .child(div().flex_1().child(item.label.clone()))
                .when_some(item.shortcut.clone(), |this, keys| {
                    this.child(
                        MONO.apply(div())
                            .when(state != ItemState::Highlighted, |this| {
                                this.text_color(theme.muted)
                            })
                            .child(keys),
                    )
                })
                .when(state == ItemState::Disabled, |this| {
                    this.opacity(DISABLED_OPACITY)
                })
                .when_some(item.selector.clone(), |this, name| {
                    this.debug_selector(move || name.to_string())
                });
            if live && !item.disabled {
                let (hover_bg, hover_text) = item_colours(item.danger, ItemState::Hover, &theme);
                let (pressed_bg, _) = item_colours(item.danger, ItemState::Pressed, &theme);
                row.cursor_pointer()
                    .when(state != ItemState::Highlighted, |this| {
                        this.hover(move |s| s.bg(hover_bg).text_color(hover_text))
                    })
                    .active(move |s| s.bg(pressed_bg))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick(index, window, cx)))
                    .into_any_element()
            } else {
                row.into_any_element()
            }
        });
        menu.children(rows.collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_state_looks_different_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            for danger in [false, true] {
                let looks: Vec<_> = [
                    ItemState::Rest,
                    ItemState::Hover,
                    ItemState::Pressed,
                    ItemState::Highlighted,
                ]
                .iter()
                .map(|&state| item_colours(danger, state, &theme))
                .collect();
                for (i, a) in looks.iter().enumerate() {
                    for b in &looks[i + 1..] {
                        assert_ne!(a, b, "danger {danger}");
                    }
                }
            }
        }
    }

    #[test]
    fn keys_are_bound_only_in_the_menu_context() {
        for binding in key_bindings() {
            assert_eq!(binding.predicate().expect("a context").to_string(), CONTEXT);
        }
    }

    mod clicks {
        use gpui::{
            Entity, Modifiers, MouseButton, Subscription, TestAppContext, VisualTestContext,
            anchored, deferred, point, size,
        };

        use super::*;
        use crate::theme;
        use relatitor_core::settings::ThemeChoice;

        /// A surface that counts the presses it receives, with a menu open over it.
        struct Surface {
            menu: Option<Entity<ContextMenu>>,
            presses: usize,
            dismissed: usize,
            _subscription: Option<Subscription>,
        }

        impl Render for Surface {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .id("surface")
                    .size_full()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, _| this.presses += 1),
                    )
                    .when_some(self.menu.clone(), |this, menu| {
                        this.child(
                            deferred(anchored().position(point(px(40.), px(40.))).child(menu))
                                .with_priority(2),
                        )
                    })
            }
        }

        fn open(cx: &mut TestAppContext) -> (Entity<Surface>, &mut VisualTestContext) {
            cx.update(|cx| theme::init_for_tests(ThemeChoice::Light, cx));
            let (surface, cx) = cx.add_window_view(|_, _| Surface {
                menu: None,
                presses: 0,
                dismissed: 0,
                _subscription: None,
            });
            cx.simulate_resize(size(px(800.), px(600.)));
            surface.update_in(cx, |surface, window, cx| {
                let menu = ContextMenu::new(window, cx, |menu| {
                    menu.item(MenuItem::new("Expand neighbours"))
                        .item(MenuItem::new("Copy id"))
                });
                surface._subscription =
                    Some(cx.subscribe(&menu, |surface, _, _: &DismissEvent, cx| {
                        surface.menu = None;
                        surface.dismissed += 1;
                        cx.notify();
                    }));
                surface.menu = Some(menu);
                cx.notify();
            });
            cx.run_until_parked();
            (surface, cx)
        }

        #[gpui::test]
        fn a_click_outside_closes_the_menu_and_reaches_nothing_else(cx: &mut TestAppContext) {
            let (surface, cx) = open(cx);
            let outside = point(px(600.), px(500.));
            cx.simulate_mouse_down(outside, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
            let (dismissed, presses, open) =
                surface.read_with(cx, |s, _| (s.dismissed, s.presses, s.menu.is_some()));
            assert_eq!(dismissed, 1);
            assert!(!open);
            assert_eq!(presses, 0, "the closing click also reached the surface");
            // With the menu closed, the next click reaches the surface.
            cx.simulate_mouse_down(outside, MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(surface.read_with(cx, |s, _| s.presses), 1);
        }
    }
}
