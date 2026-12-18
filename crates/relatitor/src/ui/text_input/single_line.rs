//! Painting and coordinate translation for a single visual line.
use gpui::{
    ElementInputHandler, GlobalElementId, Hsla, LayoutId, PaintQuad, ShapedLine, Style, TextRun,
    UnderlineStyle, fill, relative,
};

use super::*;

#[derive(Default)]
pub(super) struct SingleLine {
    last: Option<(ShapedLine, Bounds<Pixels>)>,
}

impl SingleLine {
    pub(super) fn render(show_caret: bool, cx: &Context<TextInput>) -> impl IntoElement + use<> {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(TextElement {
                input: cx.entity(),
                show_caret,
            })
    }

    /// Pointer drags can extend a selection beyond the text row.
    pub(super) fn drag_index(&self, position: Point<Pixels>, len: usize) -> usize {
        let Some((line, bounds)) = &self.last else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return len;
        }
        line.closest_index_for_x(position.x - bounds.left())
    }

    /// Platform queries need geometry for the current buffer, which may have
    /// changed since the last paint.
    fn current(&self, input: &TextInput) -> Option<&(ShapedLine, Bounds<Pixels>)> {
        self.last.as_ref().filter(|(line, _)| {
            if input.masked {
                line.text.len() == input.text().len()
            } else {
                line.text.as_ref() == input.text()
            }
        })
    }

    pub(super) fn index(&self, input: &TextInput, position: Point<Pixels>) -> Option<usize> {
        let (line, bounds) = self.current(input)?;
        let local = bounds.localize(&position)?;
        Some(line.closest_index_for_x(local.x))
    }

    pub(super) fn bounds(
        &self,
        input: &TextInput,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
    ) -> Option<Bounds<Pixels>> {
        let (line, _) = self.current(input)?;
        Some(Bounds::from_corners(
            point(bounds.left() + line.x_for_index(range.start), bounds.top()),
            point(bounds.left() + line.x_for_index(range.end), bounds.bottom()),
        ))
    }
}

/// Draws the line of text, the selection and the caret, and registers the input
/// handler while the input has the focus.
struct TextElement {
    input: gpui::Entity<TextInput>,
    show_caret: bool,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = cx.theme().clone();
        let input = self.input.read(cx);
        let buffer = &input.buffer;
        let style = window.text_style();
        let (display, colour) = if buffer.is_empty() {
            (input.placeholder.clone(), theme.muted.into())
        } else {
            (SharedString::from(input.display_text()), style.color)
        };
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color: colour,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match buffer.marked().filter(|_| !buffer.is_empty()) {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &runs, None);
        let selected = buffer.selection();
        let (selection, caret) = if selected.is_empty() || buffer.is_empty() {
            let x = if buffer.is_empty() {
                px(0.)
            } else {
                line.x_for_index(buffer.cursor())
            };
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + x, bounds.top()),
                        size(px(1.5), bounds.bottom() - bounds.top()),
                    ),
                    Hsla::from(theme.accent),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected.end),
                            bounds.bottom(),
                        ),
                    ),
                    Hsla::from(with_alpha(theme.accent, 0.3)),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            caret,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, live) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.is_live())
        };
        if live {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection);
        }
        let Some(line) = prepaint.line.take() else {
            return;
        };
        if let Err(err) = line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        ) {
            log::warn!("text input: could not paint the text: {err}");
        }
        if self.show_caret
            && let Some(caret) = prepaint.caret.take()
        {
            window.paint_quad(caret);
        }
        self.input.update(cx, |input, _| {
            if let Mode::SingleLine(single) = &mut input.mode {
                single.last = Some((line, bounds));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::text_input::tests::focused_input;
    use relatitor_core::settings::ThemeChoice;

    #[gpui::test]
    fn platform_geometry_tracks_the_painted_single_line(cx: &mut gpui::TestAppContext) {
        for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
            let mut app = cx.new_app();
            let (input, cx) = focused_input(&mut app, theme, |i| i.text_value("🙂漢"));
            cx.run_until_parked();
            input.update_in(cx, |i, w, cx| {
                let Mode::SingleLine(single) = &i.mode else {
                    unreachable!();
                };
                let bounds = single.last.as_ref().unwrap().1;
                let caret = i.bounds_for_range(2..2, bounds, w, cx).unwrap();
                assert_eq!(i.character_index_for_point(caret.center(), w, cx), Some(2));
                assert_eq!(i.index_for_position(caret.center()), "🙂".len());
                i.set_text("", cx);
                assert!(i.bounds_for_range(0..0, bounds, w, cx).is_none());
                assert!(i.character_index_for_point(caret.center(), w, cx).is_none());
            });
        }
    }
}
