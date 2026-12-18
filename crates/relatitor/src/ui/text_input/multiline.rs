//! The wrapping input keeps GPUI's measured layout for the caret, pointer,
//! vertical movement and the platform input method. Soft breaks never enter
//! the buffer, so reflow leaves the selection alone.
use gpui::{
    ElementInputHandler, HighlightStyle, ScrollHandle, StyledText, TextLayout, UnderlineStyle,
    canvas, fill,
};

use super::*;

/// A soft break has two screen positions for one byte offset. GPUI returns
/// the end of the previous row. Prefer the start of the next row so a click
/// there or Down from column zero lands on the intended row.
fn position(layout: &TextLayout, index: usize) -> Option<Point<Pixels>> {
    let origin = layout.position_for_index(index)?;
    let next = point(layout.bounds().left(), origin.y + layout.line_height());
    if next.y < layout.bounds().bottom() && layout.index_for_position(next) == Ok(index) {
        return Some(next);
    }
    Some(origin)
}

#[derive(Default)]
pub(super) struct Wrapped {
    layout: Option<TextLayout>,
    scroll: ScrollHandle,
    pub(super) reveal: bool,
}

impl Wrapped {
    pub(super) fn index(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        Some(layout.index_for_position(position).unwrap_or_else(|i| i))
    }

    pub(super) fn bounds(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let start = position(layout, range.start)?;
        let end = position(layout, range.end)?;
        let right = if end.y == start.y {
            end.x
        } else {
            layout.bounds().right()
        };
        Some(Bounds::from_corners(
            start,
            point(right, start.y + layout.line_height()),
        ))
    }

    /// Reveal after reflow, movement or editing while preserving manual scrolling
    /// between those events. Returns whether the new scroll offset needs a frame.
    fn install_layout(
        &mut self,
        layout: TextLayout,
        viewport: Bounds<Pixels>,
        caret: Bounds<Pixels>,
    ) -> bool {
        let old = self.layout.replace(layout);
        if !std::mem::take(&mut self.reveal)
            && old.is_some_and(|layout| layout.bounds().size.width == viewport.size.width)
        {
            return false;
        }
        let delta = (viewport.top() - caret.top()).max(px(0.))
            + (viewport.bottom() - caret.bottom()).min(px(0.));
        if delta == px(0.) {
            return false;
        }
        let offset = self.scroll.offset();
        self.scroll.set_offset(point(offset.x, offset.y + delta));
        true
    }

    pub(super) fn render(
        &self,
        input: &TextInput,
        line_height: f32,
        focused: bool,
        cx: &mut Context<TextInput>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let empty = input.buffer.is_empty();
        let display = if empty {
            input.placeholder.clone()
        } else {
            SharedString::from(input.display_text())
        };
        let selection = input.buffer.selection();
        let highlight = if let Some(marked) = input.buffer.marked() {
            Some((
                marked,
                HighlightStyle {
                    underline: Some(UnderlineStyle {
                        color: Some(theme.text.into()),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..Default::default()
                },
            ))
        } else {
            (!selection.is_empty()).then(|| {
                (
                    selection.clone(),
                    HighlightStyle {
                        background_color: Some(with_alpha(theme.accent, 0.3).into()),
                        ..Default::default()
                    },
                )
            })
        };
        let text = StyledText::new(display).with_highlights(highlight);
        let layout = text.layout().clone();
        let field = cx.entity();
        let scroll = self.scroll.clone();
        let focus = input.focus_handle.clone();
        let cursor = input.buffer.cursor();
        let live = input.is_live();
        div()
            .id("wrapped-input")
            .relative()
            .flex_1()
            .min_w_0()
            .whitespace_normal()
            .max_h(px(6. * line_height))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .when(empty, |el| el.text_color(theme.muted))
            .child(text)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        let Some(origin) = position(&layout, cursor) else {
                            return;
                        };
                        let caret = Bounds::new(origin, size(px(1.5), layout.line_height()));
                        let viewport = scroll.bounds();
                        if live {
                            window.handle_input(
                                &focus,
                                ElementInputHandler::new(viewport, field.clone()),
                                cx,
                            );
                        }
                        if focused && selection.is_empty() {
                            window.paint_quad(fill(caret, cx.theme().accent));
                        }
                        field.update(cx, |input, _| {
                            if let Mode::Multiline(wrapped) = &mut input.mode
                                && wrapped.install_layout(layout, viewport, caret)
                            {
                                window.request_animation_frame();
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}

impl TextInput {
    pub(super) fn invalidate_wrap(&mut self) {
        if let Mode::Multiline(wrapped) = &mut self.mode {
            wrapped.layout = None;
        }
    }

    pub(super) fn vertical(
        &mut self,
        direction: f32,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Mode::Multiline(wrapped) = &self.mode else {
            return;
        };
        let cursor = self.buffer.cursor();
        let Some(caret) = wrapped.bounds(cursor..cursor) else {
            return;
        };
        let target = point(
            caret.left(),
            caret.center().y + direction * caret.size.height,
        );
        let Some(offset) = wrapped.index(target) else {
            return;
        };
        if select {
            self.buffer.select_to(offset);
        } else {
            self.buffer.move_to(offset);
        }
        self.moved(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::text_input::tests::focused_input;
    use relatitor_core::settings::ThemeChoice;

    fn paint_scroll_correction(cx: &mut gpui::VisualTestContext) {
        cx.run_until_parked();
        cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn caret_stays_visible_after_reflow_and_movement(cx: &mut gpui::TestAppContext) {
        for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
            let mut app = cx.new_app();
            let text = "One two three four five six seven eight nine ten ".repeat(12);
            let (input, cx) = focused_input(&mut app, theme, |i| i.multiline().text_value(&text));
            let assert_visible = |i: &TextInput, at_end: bool| {
                let Mode::Multiline(wrapped) = &i.mode else {
                    unreachable!()
                };
                let offset = i.buffer.cursor();
                assert_eq!(offset, if at_end { text.len() } else { 0 });
                let caret = wrapped.bounds(offset..offset).unwrap();
                let view = wrapped.scroll.bounds();
                assert!(
                    view.top() <= caret.top() && caret.bottom() <= view.bottom(),
                    "{theme:?}, end={at_end}, caret {caret:?}, viewport {view:?}, offset {:?}",
                    wrapped.scroll.offset()
                );
                if at_end {
                    assert!(wrapped.scroll.offset().y < px(0.));
                }
            };

            cx.simulate_resize(size(px(250.), px(260.)));
            paint_scroll_correction(cx);
            input.read_with(cx, |i, _| assert_visible(i, true));
            cx.simulate_resize(size(px(145.), px(260.)));
            paint_scroll_correction(cx);
            input.read_with(cx, |i, _| assert_visible(i, true));
            cx.simulate_keystrokes("home");
            paint_scroll_correction(cx);
            input.read_with(cx, |i, _| assert_visible(i, false));
        }
    }
}
