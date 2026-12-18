//! Draws the editor: the line-number gutter, the current line, find matches,
//! the selection, matching brackets, each line of highlighted text, the syntax
//! error's underline and the caret. It registers the input handler while the
//! editor has the focus, and places the completion list under the word it
//! completes.
//!
//! Everything in the text area is drawn `scroll_x` to the left and clipped at
//! the gutter, so a long line scrolls sideways under a fixed gutter. The
//! current line's wash spans the whole width. The sideways scroll is settled
//! here, once the lines are shaped: kept in range, and moved to show the caret
//! when it has moved.
//!
//! Each line is shaped with `shape_line` in the mono style (Fira Code, with
//! ligatures; GPUI has no letter spacing), one text run per token piece. The
//! colours follow the design brief: keywords in the accent, labels and
//! relationship types in the confirmed green, strings, parameters and numbers
//! in the note colour, comments muted, everything else in the text colour.

use std::ops::Range;

use gpui::{
    App, AvailableSpace, BorderStyle, Bounds, ContentMask, ElementId, ElementInputHandler, Entity,
    Font, GlobalElementId, Hsla, IndentAdjustment, LayoutId, LineFragment, PaintQuad, Pixels, Rgba,
    ShapedLine, SharedString, Style, TextAlign, TextRun, UnderlineStyle, Window, fill, outline,
    point, prelude::*, px, relative, size,
};
use relatitor_core::cypher::{DisplayRows, Token, TokenKind, matching_bracket};

use crate::theme::{ActiveTheme, Theme, with_alpha};

use super::{CodeEditor, Layout, PADDING_Y, REVEAL_MARGIN_CHARS, Reveal, max_scroll_x, reveal_x};

/// Space between the line numbers and the text.
const GUTTER_GAP: f32 = 12.;
/// Space before the line numbers.
const GUTTER_LEFT: f32 = 8.;

/// The colour a token is drawn in (ADR-0016: role tokens only).
pub fn token_colour(kind: TokenKind, theme: &Theme) -> Rgba {
    match kind {
        TokenKind::Keyword => theme.accent,
        TokenKind::Label | TokenKind::RelationshipType => theme.ok,
        TokenKind::String | TokenKind::Parameter | TokenKind::Number => theme.note,
        TokenKind::Comment => theme.muted,
        TokenKind::Property
        | TokenKind::Identifier
        | TokenKind::Punctuation
        | TokenKind::Whitespace
        | TokenKind::Unknown => theme.text,
    }
}

/// The bytes the syntax error's underline covers: the token at `offset`, or
/// the last one before it when `offset` is on a space or at the end, or one
/// character.
pub fn error_range(text: &str, tokens: &[Token], offset: usize) -> Range<usize> {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let significant = |token: &&Token| token.kind != TokenKind::Whitespace;
    if let Some(token) = tokens
        .iter()
        .filter(significant)
        .find(|token| token.range.contains(&offset))
    {
        return token.range.clone();
    }
    if let Some(token) = tokens
        .iter()
        .filter(significant)
        .rfind(|token| token.range.end <= offset)
        && !text[token.range.end..offset].contains('\n')
    {
        return token.range.clone();
    }
    let len = text[offset.min(text.len())..]
        .chars()
        .next()
        .map_or(0, char::len_utf8);
    offset..offset + len
}

/// The text runs for the bytes `line` of `text`: one per piece of a token, cut
/// where the composing text or the error underline starts or ends.
pub fn line_runs(
    text: &str,
    tokens: &[Token],
    line: Range<usize>,
    marked: Option<Range<usize>>,
    errors: &[Range<usize>],
    font: &Font,
    theme: &Theme,
) -> Vec<TextRun> {
    let first = tokens.partition_point(|token| token.range.end <= line.start);
    let mut runs = Vec::new();
    for token in tokens[first..]
        .iter()
        .take_while(|token| token.range.start < line.end)
    {
        let piece = token.range.start.max(line.start)..token.range.end.min(line.end);
        let mut cuts = vec![piece.start, piece.end];
        for range in marked.iter().chain(errors) {
            for at in [range.start, range.end] {
                if piece.start < at && at < piece.end {
                    cuts.push(at);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let colour = token_colour(token.kind, theme);
        for pair in cuts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let inside = |range: &Range<usize>| range.start <= start && end <= range.end;
            let underline = if errors.iter().any(inside) {
                Some(UnderlineStyle {
                    thickness: px(1.5),
                    color: Some(theme.danger.into()),
                    wavy: true,
                })
            } else if marked.as_ref().is_some_and(inside) {
                Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(colour.into()),
                    wavy: false,
                })
            } else {
                None
            };
            runs.push(TextRun {
                len: end - start,
                font: font.clone(),
                color: colour.into(),
                background_color: None,
                underline,
                strikethrough: None,
            });
        }
    }
    debug_assert_eq!(
        runs.iter().map(|run| run.len).sum::<usize>(),
        line.len(),
        "the runs cover {:?}",
        &text[line.clone()]
    );
    runs
}

/// The editor's text, as an element.
pub struct EditorElement {
    pub editor: Entity<CodeEditor>,
    pub focused: bool,
}

/// Use GPUI's font metrics, Unicode break opportunities and grapheme
/// boundaries for both layout and paint. Long identifiers can break inside
/// the token. Only the source line's first row gets a number.
fn display_rows(
    editor: &CodeEditor,
    width: Pixels,
    font: Font,
    font_size: Pixels,
    cx: &App,
) -> DisplayRows {
    let mut rows = DisplayRows::default();
    let mut wrapper = editor
        .wrap
        .then(|| cx.text_system().line_wrapper(font, font_size));
    for line in 0..editor.buffer.line_count() {
        let range = editor.buffer.line_range(line);
        if let Some(wrapper) = &mut wrapper {
            let fragments = [LineFragment::text(editor.buffer.line_text(line))];
            let breaks =
                wrapper.wrap_line(&fragments, width.max(px(1.)), IndentAdjustment::NoIndent);
            rows.push_line(range, breaks.map(|b| b.ix));
        } else {
            rows.push_line(range, []);
        }
    }
    rows
}

/// Scroll vertically to the measured caret row. The parent has already
/// applied its old offset, so return the change for this frame's paint too.
fn reveal_y(
    editor: &CodeEditor,
    y: Pixels,
    line_height: Pixels,
    rows_left: usize,
    window: &Window,
) -> Pixels {
    let viewport = editor.scroll.bounds();
    let height = viewport.size.height;
    if height <= px(0.) {
        return px(0.);
    }
    // Include the first few rows of a definition, leaving context above
    // its heading when it has to move up into view.
    let (body, above) = if editor.pending_reveal == Some(Reveal::Definition) {
        let body = (line_height * rows_left.min(5) as f32).min(height);
        (body, (height * 0.25).min(height - body))
    } else {
        (line_height, (height - line_height).max(px(0.)))
    };
    let delta = if y < viewport.top() {
        viewport.top() - y
    } else if y + body > viewport.bottom() {
        viewport.top() + above - y
    } else {
        return px(0.);
    };
    let offset = editor.scroll.offset();
    let next = (offset.y + delta).clamp(-editor.scroll.max_offset().y, px(0.));
    editor.scroll.set_offset(point(offset.x, next));
    window.pixel_snap(next) - window.pixel_snap(offset.y)
}

pub struct Prepaint {
    /// Includes the scroll adjustment made after GPUI placed this element.
    bounds: Bounds<Pixels>,
    rows: DisplayRows,
    lines: Vec<ShapedLine>,
    numbers: Vec<(usize, Pixels, ShapedLine)>,
    text_left: Pixels,
    scroll_x: Pixels,
    content_width: Pixels,
    line_height: Pixels,
    /// The current line's wash, across the gutter too.
    wash: Option<PaintQuad>,
    /// Find matches, the selection and bracket outlines, in the text area.
    under: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
}

impl Element for EditorElement {
    type RequestLayoutState = Pixels;
    type PrepaintState = Prepaint;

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
        let editor = self.editor.read(cx);
        let lines = editor.buffer.line_count();
        let text_style = window.text_style();
        let font = text_style.font();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let height = window.line_height();
        let digits = lines.to_string().len().max(2);
        let widest = window
            .text_system()
            .shape_line(
                "0".repeat(digits).into(),
                font_size,
                &[text_style.to_run(digits)],
                None,
            )
            .width;
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if !editor.wrap {
            style.size.height = (height * lines as f32 + px(2. * PADDING_Y)).into();
            return (window.request_layout(style, [], cx), widest);
        }
        let editor = self.editor.clone();
        let layout = window.request_measured_layout(style, move |known, available, _, cx| {
            let width = known.width.or(match available.width {
                AvailableSpace::Definite(width) => Some(width),
                _ => None,
            });
            let count = width.map_or(lines, |w| {
                display_rows(
                    editor.read(cx),
                    w - widest - px(GUTTER_LEFT + GUTTER_GAP * 2.),
                    font.clone(),
                    font_size,
                    cx,
                )
                .ranges()
                .len()
            });
            size(
                width.unwrap_or_default(),
                height * count as f32 + px(2. * PADDING_Y),
            )
        });
        (layout, widest)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        widest: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = cx.theme().clone();
        let editor = self.editor.read(cx);
        let buffer = &editor.buffer;
        let text = buffer.text();
        let style = window.text_style();
        let font = style.font();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let line_count = buffer.line_count();
        let shape = |window: &mut Window, text: String, runs: &[TextRun]| {
            window
                .text_system()
                .shape_line(SharedString::from(text), font_size, runs, None)
        };

        // The gutter fits the widest line number, and at least two digits.
        let digits = line_count.to_string().len().max(2);
        let number_run = |len: usize| TextRun {
            len,
            font: font.clone(),
            color: theme.muted.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let widest = *widest;
        let gutter_right = bounds.left() + px(GUTTER_LEFT) + widest;
        let text_left = gutter_right + px(GUTTER_GAP);

        let errors: Vec<_> = editor
            .syntax_errors
            .iter()
            .map(|error| error_range(text, &editor.tokens, error.position.offset))
            .collect();
        let marked = buffer.marked();
        let visible_width = bounds.right() - text_left;
        let rows = display_rows(
            editor,
            visible_width - px(GUTTER_GAP),
            font.clone(),
            font_size,
            cx,
        );
        let mut lines = Vec::with_capacity(rows.ranges().len());
        let mut numbers = Vec::with_capacity(line_count);
        for (row, range) in rows.ranges().iter().enumerate() {
            if range.start == 0 || text.as_bytes()[range.start - 1] == b'\n' {
                let label = (numbers.len() + 1).to_string();
                let shaped = shape(window, label.clone(), &[number_run(label.len())]);
                numbers.push((row, gutter_right - shaped.width, shaped));
            }
            let runs = line_runs(
                text,
                &editor.tokens,
                range.clone(),
                marked.clone(),
                &errors,
                &font,
                &theme,
            );
            lines.push(shape(window, text[range.clone()].to_owned(), &runs));
        }

        let char_width = widest / digits as f32;
        let selection = buffer.selection();
        let cursor = buffer.cursor();
        let cursor_line = rows.row_of(cursor);
        let cursor_start = rows.ranges()[cursor_line].start;
        let cursor_x = lines[cursor_line].x_for_index(cursor - cursor_start);

        // The sideways scroll: shows the caret if it moved, and stays in range
        // for the text as it is now.
        let margin = char_width * REVEAL_MARGIN_CHARS;
        let content_width = lines
            .iter()
            .fold(px(0.), |widest, line| widest.max(line.width))
            + margin;
        let content_width = if editor.wrap {
            visible_width
        } else {
            content_width
        };
        let mut scroll_x = editor.scroll_x;
        let reveal = editor.pending_reveal.is_some();
        if reveal {
            scroll_x = reveal_x(scroll_x, cursor_x, visible_width, margin);
        }
        scroll_x = scroll_x
            .min(max_scroll_x(content_width, visible_width))
            .max(px(0.));
        let mut bounds = bounds;
        // The measured row accounts for both line breaks and soft wraps.
        let reflow = editor.wrap
            && editor
                .layout
                .as_ref()
                .is_none_or(|l| l.bounds.size.width != bounds.size.width);
        if reveal || reflow {
            let y = bounds.top() + px(PADDING_Y) + line_height * cursor_line as f32;
            bounds.origin.y += reveal_y(editor, y, line_height, lines.len() - cursor_line, window);
        }
        let top = |line: usize| bounds.top() + px(PADDING_Y) + line_height * line as f32;

        // An arrow in the fixed gutter points to text hidden on either edge.
        if !editor.wrap {
            for (row, line) in lines.iter().enumerate() {
                let arrow = match (scroll_x > px(0.), line.width > scroll_x + visible_width) {
                    (true, true) => "↔",
                    (true, false) if !line.text.is_empty() => "←",
                    (false, true) => "→",
                    _ => continue,
                };
                let glyph = shape(window, arrow.to_owned(), &[number_run(arrow.len())]);
                numbers.push((
                    row,
                    gutter_right + (px(GUTTER_GAP) - glyph.width) / 2.,
                    glyph,
                ));
            }
        }
        // Where the text starts once scrolled; every x in the text area is from here.
        let origin_x = text_left - scroll_x;

        // Rectangles over `range`, one per line it is on; a line break inside
        // the range shows as a little width past the line's end.
        let spans = |range: &Range<usize>| -> Vec<Bounds<Pixels>> {
            let first = rows.row_of(range.start);
            let last = rows.row_of(range.end);
            (first..=last)
                .map(|line| {
                    let line_range = &rows.ranges()[line];
                    let start = range.start.max(line_range.start) - line_range.start;
                    let end = range.end.min(line_range.end) - line_range.start;
                    let shaped = &lines[line];
                    let mut right = shaped.x_for_index(end);
                    if range.end > line_range.end
                        && text.as_bytes().get(line_range.end) == Some(&b'\n')
                    {
                        right += char_width / 2.;
                    }
                    Bounds::from_corners(
                        point(origin_x + shaped.x_for_index(start), top(line)),
                        point(origin_x + right, top(line) + line_height),
                    )
                })
                .collect()
        };

        let wash = (self.focused && selection.is_empty()).then(|| {
            fill(
                Bounds::from_corners(
                    point(bounds.left(), top(cursor_line)),
                    point(bounds.right(), top(cursor_line) + line_height),
                ),
                with_alpha(theme.accent, 0.06),
            )
        });
        let mut under = Vec::new();
        for (index, found) in editor.find.matches.iter().enumerate() {
            for each in spans(found) {
                under.push(fill(each, theme.select_wash));
                if editor.find.current == Some(index) {
                    under.push(outline(each, theme.select, BorderStyle::Solid));
                }
            }
        }
        if !selection.is_empty() {
            for each in spans(&selection) {
                under.push(fill(each, with_alpha(theme.accent, 0.3)));
            }
        }
        if self.focused
            && selection.is_empty()
            && let Some(other) = matching_bracket(&editor.tokens, text, cursor)
            && let Some(here) = matching_bracket(&editor.tokens, text, other)
        {
            for at in [here, other] {
                for each in spans(&(at..at + 1)) {
                    under.push(outline(each, theme.muted, BorderStyle::Solid));
                }
            }
        }

        let caret = self.focused.then(|| {
            fill(
                Bounds::new(
                    point(origin_x + cursor_x, top(cursor_line)),
                    size(px(1.5), line_height),
                ),
                Hsla::from(theme.accent),
            )
        });

        // The completion list, under the word it completes, once the lines
        // are shaped so it sits where the word is drawn now.
        let popup = if self.focused {
            editor
                .completion_popup(&theme, self.editor.clone())
                .map(|(list, word_start)| {
                    let word_start = word_start.min(cursor);
                    let x = lines[cursor_line].x_for_index(word_start.saturating_sub(cursor_start));
                    let word = Bounds::new(
                        point(origin_x + x, top(cursor_line)),
                        size(px(1.), line_height),
                    );
                    (list, word)
                })
        } else {
            None
        };

        if reveal || scroll_x != editor.scroll_x {
            self.editor.update(cx, |editor, _| {
                editor.scroll_x = scroll_x;
                editor.pending_reveal = None;
            });
        }
        if let Some((list, word)) = popup {
            super::complete::draw_popup(list, word, window, cx);
        }

        Prepaint {
            bounds,
            rows,
            lines,
            numbers,
            text_left,
            scroll_x,
            content_width,
            line_height,
            wash,
            under,
            caret,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _widest: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = prepaint.bounds;
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        if let Some(wash) = prepaint.wash.take() {
            window.paint_quad(wash);
        }
        let line_height = prepaint.line_height;
        let top = |line: usize| bounds.top() + px(PADDING_Y) + line_height * line as f32;
        for (line, x, number) in &prepaint.numbers {
            if let Err(err) = number.paint(
                point(*x, top(*line)),
                line_height,
                TextAlign::Left,
                None,
                window,
                cx,
            ) {
                log::warn!("code editor: could not paint a line number: {err}");
            }
        }
        // The text area, clipped at the gutter so scrolled text never covers
        // the line numbers.
        let text_area = Bounds::from_corners(
            point(prepaint.text_left, bounds.top()),
            bounds.bottom_right(),
        );
        let origin_x = prepaint.text_left - prepaint.scroll_x;
        window.with_content_mask(Some(ContentMask { bounds: text_area }), |window| {
            for quad in prepaint.under.drain(..) {
                window.paint_quad(quad);
            }
            for (line, shaped) in prepaint.lines.iter().enumerate() {
                if let Err(err) = shaped.paint(
                    point(origin_x, top(line)),
                    line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                ) {
                    log::warn!("code editor: could not paint a line: {err}");
                }
            }
            if let Some(caret) = prepaint.caret.take() {
                window.paint_quad(caret);
            }
        });
        let layout = Layout {
            bounds,
            text_left: prepaint.text_left,
            scroll_x: prepaint.scroll_x,
            content_width: prepaint.content_width,
            line_height,
            rows: std::mem::take(&mut prepaint.rows),
            lines: std::mem::take(&mut prepaint.lines),
        };
        self.editor
            .update(cx, |editor, _| editor.layout = Some(layout));
    }
}
