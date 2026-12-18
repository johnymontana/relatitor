//! The byte ranges drawn by the editor. A soft break consumes no bytes.
//! At that boundary the caret belongs to the start of the next row. A
//! newline stays at the end of the preceding row.

use std::ops::Range;

#[derive(Clone, Default)]
pub struct DisplayRows {
    rows: Vec<DisplayRow>,
    source_lines: usize,
}

#[derive(Clone)]
pub struct DisplayRow {
    pub range: Range<usize>,
    /// One-based source line number, shown on its first visual row only.
    pub line_number: Option<usize>,
}

impl DisplayRows {
    /// Append a logical line without its newline. The measured break
    /// offsets are relative to this line, in ascending order.
    pub fn push_line(&mut self, line: Range<usize>, breaks: impl IntoIterator<Item = usize>) {
        self.source_lines += 1;
        let mut start = line.start;
        let mut line_number = Some(self.source_lines);
        for end in breaks
            .into_iter()
            .map(|offset| line.start + offset)
            .chain(std::iter::once(line.end))
        {
            self.rows.push(DisplayRow {
                range: start..end,
                line_number: line_number.take(),
            });
            start = end;
        }
    }

    pub fn rows(&self) -> &[DisplayRow] {
        &self.rows
    }

    /// Whether the row ends at a boundary shared with the next row.
    pub fn ends_at_soft_break(&self, row: usize) -> bool {
        self.rows
            .get(row + 1)
            .is_some_and(|next| next.range.start == self.rows[row].range.end)
    }

    /// The visual row for a cursor or selection endpoint in the source.
    pub fn row_of(&self, offset: usize) -> usize {
        self.rows
            .partition_point(|r| r.range.start <= offset)
            .saturating_sub(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cypher::ErrorPosition;

    #[test]
    fn query_wrap_preserves_source_positions_and_empty_lines() {
        let text = "α\n\nRETURN '🍋' AS fruit\n";
        let mut rows = DisplayRows::default();
        rows.push_line(0..2, []);
        rows.push_line(3..3, []);
        rows.push_line(4..text.len() - 1, [7, 14]);
        rows.push_line(text.len()..text.len(), []);
        assert_eq!(
            rows.rows()
                .iter()
                .map(|r| &text[r.range.clone()])
                .collect::<Vec<_>>(),
            ["α", "", "RETURN ", "'🍋' ", "AS fruit", ""]
        );
        assert_eq!(
            rows.rows()
                .iter()
                .map(|row| row.line_number)
                .collect::<Vec<_>>(),
            [Some(1), Some(2), Some(3), None, None, Some(4)]
        );
        assert_eq!(rows.row_of(2), 0);
        assert_eq!(rows.row_of(3), 1);
        assert_eq!(rows.row_of(text.len()), 5);
        let at = ErrorPosition::at_offset(text, text.find("AS").unwrap());
        assert_eq!((at.line, at.column), (3, 12));
        assert_eq!(rows.row_of(at.offset - 1), 3);
        assert_eq!(rows.row_of(at.offset), 4);
    }
}
