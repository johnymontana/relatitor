//! Keyboard entry for the same shared area filter as a finished drawing (#719).
use super::MapPopover;
use crate::{
    shell::Shell,
    theme::Theme,
    typography::SMALL,
    ui::{
        button::Button,
        map::MapTool,
        popover::{Popover, popover_panel},
        text_input::{InputEvent, TextInput},
    },
};
use gpui::{AnyElement, AppContext as _, Context, Entity, Subscription, div, prelude::*, px};
use relatitor_core::shell::DatabaseId;

pub(super) struct Coordinates {
    input: Entity<TextInput>,
    example: &'static str,
    error: Option<String>,
    _events: Subscription,
}

impl Coordinates {
    pub(super) fn new(id: DatabaseId, tool: MapTool, cx: &mut Context<Shell>) -> Option<Self> {
        let (label, example) = match tool {
            MapTool::Select => return None,
            MapTool::Box => ("Box · west, south, east, north", "-10, 36, 3, 44"),
            MapTool::Circle => (
                "Circle · longitude, latitude, radius in metres",
                "-3.7, 40.4, 20000",
            ),
            MapTool::Polygon => (
                "Polygon · longitude, latitude for each vertex",
                "-10, 36, 3, 36, -3, 44",
            ),
        };
        let input = cx.new(|cx| TextInput::new(cx).placeholder(label));
        let events = cx.subscribe(
            &input,
            move |shell, _, event: &InputEvent, cx| match event {
                InputEvent::Submitted => shell.apply_coordinates(id, cx),
                InputEvent::Changed => {
                    if let Some(form) = shell
                        .map_lens_mut(id)
                        .and_then(|lens| lens.coordinates.as_mut())
                        && form.error.take().is_some()
                    {
                        cx.notify();
                    }
                }
            },
        );
        Some(Self {
            input,
            example,
            error: None,
            _events: events,
        })
    }

    // Reserve the same space in Select so changing tools cannot resize the map.
    pub(super) fn render(
        form: Option<&Self>,
        id: DatabaseId,
        popover: Option<MapPopover>,
        available: bool,
        theme: &Theme,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let trigger = Button::icon_only(
            "map-enter-coordinates",
            crate::icons::Icon::Edit,
            "Coordinates…",
        );
        let Some(form) = form.filter(|_| available) else {
            return trigger.disabled(true).into_any_element();
        };
        let shell = cx.entity().downgrade();
        let hint = format!("Use commas, for example {}", form.example);
        Popover::new("map-coordinates", popover == Some(MapPopover::Coordinates))
            .trigger(trigger.on_click(cx.listener(move |s, _, _, cx| {
                s.toggle_map_popover(id, MapPopover::Coordinates, cx)
            })))
            .content(
                popover_panel(theme)
                    .debug_selector(|| "map-coordinate-panel".into())
                    .w(px(380.))
                    .child(form.input.clone())
                    .child(
                        SMALL
                            .apply(div())
                            .id("coordinate-example")
                            .role(gpui::Role::Label)
                            .aria_label(hint.clone())
                            .text_color(theme.muted)
                            .child(hint),
                    )
                    .when_some(form.error.clone(), |d, error| {
                        d.child(
                            SMALL
                                .apply(div())
                                .id("coordinate-error")
                                .role(gpui::Role::Alert)
                                .aria_label(error.clone())
                                .text_color(theme.danger)
                                .child(error),
                        )
                    })
                    .child(
                        Button::new("map-apply-coordinates", "Apply area")
                            .on_click(cx.listener(move |s, _, _, cx| s.apply_coordinates(id, cx))),
                    ),
            )
            .on_dismiss(move |_, cx| {
                shell.update(cx, |s, cx| s.close_map_popover(id, cx)).ok();
            })
            .into_any_element()
    }
}

impl Shell {
    fn apply_coordinates(&mut self, id: DatabaseId, cx: &mut Context<Self>) {
        let Some(lens) = self.map_lens_mut(id) else {
            return;
        };
        let Some(form) = &mut lens.coordinates else {
            return;
        };
        let tool = lens.view.read(cx).tool();
        let result = tool.coordinates(form.input.read(cx).text());
        let view = lens.view.clone();
        match result.and_then(|shape| self.map_area_changed(id, shape, cx).map_err(String::from)) {
            Ok(()) => {
                view.update(cx, |map, cx| map.cancel_drawing(cx));
                self.close_map_popover(id, cx);
            }
            Err(reason) => {
                if let Some(form) = self
                    .map_lens_mut(id)
                    .and_then(|lens| lens.coordinates.as_mut())
                {
                    form.error = Some(reason);
                    cx.notify();
                }
            }
        }
    }
}
