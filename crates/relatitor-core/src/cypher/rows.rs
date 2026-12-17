//! The byte ranges drawn by the editor. A soft break consumes no bytes.
//! At that boundary the caret belongs to the start of the next row. A
//! newline stays at the end of the preceding row.

use std::ops::Range;

#[derive(Clone, Default)]
pub struct DisplayRows {
    ranges: Vec<Range<usize>>,
}

impl DisplayRows {
    /// Append a logical line without its newline. The measured break
    /// offsets are relative to this line, in ascending order.
    pub fn push_line(&mut self, line: Range<usize>, breaks: impl IntoIterator<Item = usize>) {
        let mut start = line.start;
        for offset in breaks {
            let end = line.start + offset;
            self.ranges.push(start..end);
            start = end;
        }
        self.ranges.push(start..line.end);
    }

    /// The source bytes of each visual row, excluding line endings.
    pub fn ranges(&self) -> &[Range<usize>] {
        &self.ranges
    }

    /// The visual row for a cursor or selection endpoint in the source.
    pub fn row_of(&self, offset: usize) -> usize {
        self.ranges
            .partition_point(|r| r.start <= offset)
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
            rows.ranges()
                .iter()
                .map(|r| &text[r.clone()])
                .collect::<Vec<_>>(),
            ["α", "", "RETURN ", "'🍋' ", "AS fruit", ""]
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
