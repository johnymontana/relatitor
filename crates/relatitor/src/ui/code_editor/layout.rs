//! Coordinate conversions for the measured visual rows.

use std::ops::Range;

use gpui::{Bounds, Pixels, Point, ShapedLine, point, px, size};
use relatitor_core::cypher::DisplayRows;

use super::{PADDING_Y, buffer::EditorBuffer};

/// What the last paint laid out, for the pointer and the input method.
#[derive(Clone)]
pub(super) struct Layout {
    /// Window bounds including any scroll adjustment made at prepaint.
    pub(super) bounds: Bounds<Pixels>,
    /// Where the text area starts, after the gutter. The text is drawn from
    /// `text_left - scroll_x`.
    pub(super) text_left: Pixels,
    /// How far the text was scrolled sideways.
    pub(super) scroll_x: Pixels,
    /// The width the text needs: the longest line, with room for the caret.
    pub(super) content_width: Pixels,
    pub(super) line_height: Pixels,
    /// Each visual row and its original source range.
    pub(super) rows: DisplayRows,
    pub(super) lines: Vec<ShapedLine>,
}

impl Layout {
    /// Where the text starts in the window, after the sideways scroll.
    pub(super) fn text_origin_x(&self) -> Pixels {
        self.text_left - self.scroll_x
    }

    /// The furthest the text can scroll sideways.
    pub(super) fn max_scroll_x(&self) -> Pixels {
        max_scroll_x(self.content_width, self.bounds.right() - self.text_left)
    }
}

/// The furthest text `content_width` wide can scroll in a text area
/// `visible_width` wide.
pub(super) fn max_scroll_x(content_width: Pixels, visible_width: Pixels) -> Pixels {
    (content_width - visible_width.max(px(0.))).max(px(0.))
}

/// The sideways scroll that keeps a caret at `caret_x` (from the start of the
/// text) in a text area `visible_width` wide, at least `margin` from either
/// edge, moving as little as it can from `scroll_x`. The caller clamps it.
pub(super) fn reveal_x(
    scroll_x: Pixels,
    caret_x: Pixels,
    visible_width: Pixels,
    margin: Pixels,
) -> Pixels {
    if caret_x < scroll_x + margin {
        caret_x - margin
    } else if caret_x > scroll_x + visible_width - margin {
        caret_x - visible_width + margin
    } else {
        scroll_x
    }
}

impl Layout {
    pub(super) fn row_top(&self, row: usize) -> Pixels {
        self.bounds.top() + px(PADDING_Y) + self.line_height * row as f32
    }

    pub(super) fn row_x(&self, row: usize, offset: usize) -> Pixels {
        self.lines[row].x_for_index(offset.saturating_sub(self.rows.rows()[row].range.start))
    }

    pub(super) fn caret_bounds(&self, offset: usize) -> Option<Bounds<Pixels>> {
        let row = self.rows.row_of(offset);
        self.lines.get(row)?;
        Some(Bounds::new(
            point(
                self.text_origin_x() + self.row_x(row, offset),
                self.row_top(row),
            ),
            size(px(1.5), self.line_height),
        ))
    }

    /// A soft boundary belongs to the next row. A hit at the end of a
    /// wrapped row stops at its last grapheme so the caret stays on that row.
    fn hit_row(&self, row: usize, x: Pixels, buffer: &EditorBuffer) -> usize {
        let range = &self.rows.rows()[row].range;
        let offset = if x <= px(0.) {
            range.start
        } else {
            (range.start + self.lines[row].closest_index_for_x(x)).min(range.end)
        };
        if offset == range.end && self.rows.ends_at_soft_break(row) {
            buffer.previous_boundary(offset).max(range.start)
        } else {
            offset
        }
    }

    pub(super) fn offset_for_position(
        &self,
        position: Point<Pixels>,
        buffer: &EditorBuffer,
    ) -> usize {
        let from_top = (position.y - self.row_top(0)).max(px(0.));
        let row = ((from_top / self.line_height).floor() as usize).min(self.lines.len() - 1);
        // Over the gutter counts as the first column in view.
        let x = position.x.max(self.text_left) - self.text_origin_x();
        self.hit_row(row, x, buffer)
    }

    /// Use visual rows only when the layout actually wrapped a source line.
    pub(super) fn vertical_target(&self, buffer: &EditorBuffer, direction: isize) -> Option<usize> {
        if self.lines.len() <= buffer.line_count() {
            return None;
        }
        let offset = buffer.cursor();
        let row = self.rows.row_of(offset);
        Some(match row.checked_add_signed(direction) {
            Some(next) if next < self.lines.len() => {
                self.hit_row(next, self.row_x(row, offset), buffer)
            }
            _ if direction < 0 => 0,
            _ => buffer.len(),
        })
    }

    pub(super) fn bounds_for_range(&self, range: Range<usize>) -> Option<Bounds<Pixels>> {
        let row = self.rows.row_of(range.start);
        self.lines.get(row)?;
        let start = self.row_x(row, range.start);
        let end = self.row_x(row, range.end.min(self.rows.rows()[row].range.end));
        let top = self.row_top(row);
        let left = self.text_origin_x();
        Some(Bounds::from_corners(
            point(left + start, top),
            point(left + end.max(start), top + self.line_height),
        ))
    }

    /// Rectangles over a range, including a little width for a selected newline.
    pub(super) fn spans(
        &self,
        range: Range<usize>,
        newline_width: Pixels,
    ) -> impl Iterator<Item = Bounds<Pixels>> {
        let first = self.rows.row_of(range.start);
        let last = self.rows.row_of(range.end);
        let origin = self.text_origin_x();
        (first..=last).map(move |row| {
            let line = &self.rows.rows()[row].range;
            let start = self.row_x(row, range.start.max(line.start));
            let mut end = self.row_x(row, range.end.min(line.end));
            if range.end > line.end && !self.rows.ends_at_soft_break(row) {
                end += newline_width;
            }
            let top = self.row_top(row);
            Bounds::from_corners(
                point(origin + start, top),
                point(origin + end, top + self.line_height),
            )
        })
    }
}
