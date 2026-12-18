//! The wrapping input keeps GPUI's measured layout for the caret, pointer,
//! vertical movement and the platform input method. Soft breaks never enter
//! the buffer, so reflow leaves the selection alone.
use gpui::{HighlightStyle, ScrollHandle, StyledText, TextLayout, canvas};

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
                            let Mode::Multiline(wrapped) = &mut input.mode else {
                                return;
                            };
                            let old = wrapped.layout.replace(layout);
                            // Only reveal after reflow, a move or an edit. Scrolling
                            // by hand must not snap back to the insertion point.
                            if std::mem::take(&mut wrapped.reveal)
                                || old.is_none_or(|l| l.bounds().size.width != viewport.size.width)
                            {
                                let delta = (viewport.top() - caret.top()).max(px(0.))
                                    + (viewport.bottom() - caret.bottom()).min(px(0.));
                                if delta != px(0.) {
                                    let offset = wrapped.scroll.offset();
                                    wrapped.scroll.set_offset(point(offset.x, offset.y + delta));
                                    window.request_animation_frame();
                                }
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
