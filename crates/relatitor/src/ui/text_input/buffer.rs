//! The text and selection of a text input, with no GPUI in it, so that the
//! editing rules can be tested on their own.
//!
//! Offsets are byte offsets into the UTF-8 text and always fall on a grapheme
//! boundary when they come from the cursor movements here. The platform's input
//! method speaks UTF-16, so conversions are provided.

use std::ops::Range;

use super::Change;
use unicode_segmentation::UnicodeSegmentation as _;

/// Text, a selection and the range an input method is composing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextBuffer {
    text: String,
    pub(super) multiline: bool,
    /// The selection, start before end. Empty when it is just the cursor.
    selected: Range<usize>,
    /// Whether the cursor is at the start of the selection.
    reversed: bool,
    /// Text an input method is still composing.
    marked: Option<Range<usize>>,
}

impl TextBuffer {
    /// A buffer holding `text`, with the cursor at its end.
    pub fn new(text: &str) -> Self {
        Self::with_lines(text, false)
    }

    pub(super) fn with_lines(text: &str, multiline: bool) -> Self {
        Self::verbatim(normalize(text, multiline), multiline)
    }

    pub(super) fn verbatim(text: String, multiline: bool) -> Self {
        let end = text.len();
        Self {
            text,
            multiline,
            selected: end..end,
            reversed: false,
            marked: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn selection(&self) -> Range<usize> {
        self.selected.clone()
    }

    pub fn is_reversed(&self) -> bool {
        self.reversed
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    /// Where the cursor is: the moving end of the selection.
    pub fn cursor(&self) -> usize {
        if self.reversed {
            self.selected.start
        } else {
            self.selected.end
        }
    }

    /// The selected text.
    pub fn selected_text(&self) -> &str {
        &self.text[self.selected.clone()]
    }

    /// Puts the cursor at `offset`, with nothing selected.
    pub fn move_to(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        self.selected = offset..offset;
        self.reversed = false;
    }

    /// Moves the cursor to `offset`, keeping the other end of the selection.
    pub fn select_to(&mut self, offset: usize) {
        let offset = offset.min(self.text.len());
        if self.reversed {
            self.selected.start = offset;
        } else {
            self.selected.end = offset;
        }
        if self.selected.end < self.selected.start {
            self.reversed = !self.reversed;
            self.selected = self.selected.end..self.selected.start;
        }
    }

    /// Left arrow: to the previous grapheme, or to the start of the selection.
    pub fn left(&mut self) {
        if self.selected.is_empty() {
            self.move_to(self.previous_boundary(self.cursor()));
        } else {
            self.move_to(self.selected.start);
        }
    }

    /// Right arrow: to the next grapheme, or to the end of the selection.
    pub fn right(&mut self) {
        if self.selected.is_empty() {
            self.move_to(self.next_boundary(self.cursor()));
        } else {
            self.move_to(self.selected.end);
        }
    }

    pub fn select_left(&mut self) {
        self.select_to(self.previous_boundary(self.cursor()));
    }

    pub fn select_right(&mut self) {
        self.select_to(self.next_boundary(self.cursor()));
    }

    pub fn select_all(&mut self) {
        self.move_to(0);
        self.select_to(self.text.len());
    }

    pub fn home(&mut self) {
        self.move_to(0);
    }

    pub fn end(&mut self) {
        self.move_to(self.text.len());
    }

    /// Backspace: deletes the selection, or the grapheme before the cursor.
    /// Returns None when there was nothing to delete.
    pub fn backspace(&mut self) -> Option<Change> {
        if self.selected.is_empty() {
            let previous = self.previous_boundary(self.cursor());
            if previous == self.cursor() {
                return None;
            }
            self.select_to(previous);
        }
        Some(self.replace(None, ""))
    }

    /// Delete: deletes the selection, or the grapheme after the cursor. Returns
    /// false when there was nothing to delete.
    pub fn delete(&mut self) -> Option<Change> {
        if self.selected.is_empty() {
            let next = self.next_boundary(self.cursor());
            if next == self.cursor() {
                return None;
            }
            self.select_to(next);
        }
        Some(self.replace(None, ""))
    }

    /// Replaces `range` (bytes), or else the composing text, or else the selection,
    /// with `new_text`, and puts the cursor after it. Only multiline inputs keep breaks.
    pub fn replace(&mut self, range: Option<Range<usize>>, new_text: &str) -> Change {
        let new_text = normalize(new_text, self.multiline);
        let range = range
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let range = self.clamp(range);
        let removed = self.text[range.clone()].to_owned();
        self.text.replace_range(range.clone(), &new_text);
        let cursor = range.start + new_text.len();
        self.selected = cursor..cursor;
        self.reversed = false;
        self.marked = None;
        Change {
            start: range.start,
            removed,
            inserted: new_text,
        }
    }

    /// Replaces as [`Self::replace`] does but marks the new text as being
    /// composed, and selects `selected` within it (bytes, relative to it).
    pub fn replace_and_mark(
        &mut self,
        range: Option<Range<usize>>,
        new_text: &str,
        selected: Option<Range<usize>>,
    ) -> Change {
        let range = range
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let range = self.clamp(range);
        let removed = self.text[range.clone()].to_owned();
        self.text.replace_range(range.clone(), new_text);
        self.marked = (!new_text.is_empty()).then(|| range.start..range.start + new_text.len());
        self.selected = match selected {
            Some(inner) => {
                let start = range.start + inner.start.min(new_text.len());
                let end = range.start + inner.end.min(new_text.len());
                start..end
            }
            None => {
                let cursor = range.start + new_text.len();
                cursor..cursor
            }
        };
        self.reversed = false;
        Change {
            start: range.start,
            removed,
            inserted: new_text.to_owned(),
        }
    }

    /// Ends composition, keeping the text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// Sets the selection (bytes), as an input method does.
    pub fn set_selection(&mut self, range: Range<usize>) {
        self.selected = self.clamp(range);
        self.reversed = false;
    }

    /// Empties the buffer.
    pub fn clear(&mut self) -> Change {
        self.replace(Some(0..self.text.len()), "")
    }

    /// The grapheme boundary before `offset`, or 0.
    pub fn previous_boundary(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    /// The grapheme boundary after `offset`, or the end.
    pub fn next_boundary(&self, offset: usize) -> usize {
        self.text
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.text.len())
    }

    /// A byte offset as a UTF-16 offset.
    pub fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for c in self.text.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += c.len_utf8();
            utf16 += c.len_utf16();
        }
        utf16
    }

    /// A UTF-16 offset as a byte offset.
    pub fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf16 = 0;
        let mut utf8 = 0;
        for c in self.text.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += c.len_utf16();
            utf8 += c.len_utf8();
        }
        utf8
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    pub fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    /// The length in UTF-16 code units.
    pub fn len_utf16(&self) -> usize {
        self.text.encode_utf16().count()
    }

    /// `range` limited to the text and to character boundaries.
    fn clamp(&self, range: Range<usize>) -> Range<usize> {
        let fit = |mut offset: usize| {
            offset = offset.min(self.text.len());
            while !self.text.is_char_boundary(offset) {
                offset -= 1;
            }
            offset
        };
        let (start, end) = (fit(range.start), fit(range.end));
        start.min(end)..start.max(end)
    }
}

/// Treat CRLF as one line break on all platforms.
fn normalize(text: &str, multiline: bool) -> String {
    if multiline {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.replace("\r\n", " ").replace(['\r', '\n'], " ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_inserts_at_the_cursor() {
        let mut buffer = TextBuffer::new("");
        buffer.replace(None, "MATCH");
        buffer.replace(None, " (n)");
        assert_eq!(buffer.text(), "MATCH (n)");
        assert_eq!(buffer.cursor(), 9);
        buffer.home();
        buffer.replace(None, "// ");
        assert_eq!(buffer.text(), "// MATCH (n)");
        assert_eq!(buffer.cursor(), 3);
    }

    #[test]
    fn arrows_move_by_grapheme() {
        // "e" with a combining accent is one grapheme of two characters.
        let mut buffer = TextBuffer::new("ae\u{301}🙂");
        buffer.left();
        assert_eq!(buffer.selected_text(), "");
        assert_eq!(&buffer.text()[buffer.cursor()..], "🙂");
        buffer.left();
        assert_eq!(&buffer.text()[buffer.cursor()..], "e\u{301}🙂");
        buffer.right();
        buffer.right();
        assert_eq!(buffer.cursor(), buffer.text().len());
        buffer.right();
        assert_eq!(buffer.cursor(), buffer.text().len());
    }

    #[test]
    fn shift_arrows_extend_the_selection_both_ways() {
        let mut buffer = TextBuffer::new("graph");
        buffer.select_left();
        buffer.select_left();
        assert_eq!(buffer.selected_text(), "ph");
        assert!(buffer.is_reversed());
        assert_eq!(buffer.cursor(), 3);
        buffer.select_right();
        buffer.select_right();
        buffer.select_right();
        assert_eq!(buffer.selected_text(), "");
        buffer.move_to(1);
        buffer.select_right();
        buffer.select_right();
        assert_eq!(buffer.selected_text(), "ra");
        buffer.left();
        assert_eq!(buffer.cursor(), 1);
    }

    #[test]
    fn backspace_and_delete_remove_one_grapheme_or_the_selection() {
        let mut buffer = TextBuffer::new("node🙂");
        assert!(buffer.backspace().is_some());
        assert_eq!(buffer.text(), "node");
        buffer.home();
        assert!(buffer.backspace().is_none());
        assert!(buffer.delete().is_some());
        assert_eq!(buffer.text(), "ode");
        buffer.select_all();
        assert!(buffer.delete().is_some());
        assert!(buffer.is_empty());
        assert!(buffer.delete().is_none());
    }

    #[test]
    fn pasted_line_breaks_become_spaces() {
        let mut buffer = TextBuffer::new("a");
        buffer.replace(None, "b\r\nc\nd");
        assert_eq!(buffer.text(), "ab c d");
        assert_eq!(TextBuffer::new("x\ny").text(), "x y");
    }

    #[test]
    fn ask_composer_keeps_line_breaks_and_utf16_selection_across_edits() {
        let mut buffer = TextBuffer::with_lines("🙂\r\nA", true);
        buffer.select_left();
        buffer.replace(None, "MATCH (p)\r\nRETURN p\r");
        assert_eq!(buffer.text(), "🙂\nMATCH (p)\nRETURN p\n");
        buffer.replace_and_mark(None, "ni", None);
        assert_eq!(buffer.range_to_utf16(&buffer.marked().unwrap()), 22..24);
        buffer.replace(None, "你");
        assert!(buffer.text().ends_with("\n你"));
        buffer.clear();
        buffer.replace(None, "a\nb");
        assert_eq!(buffer.text(), "a\nb");
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let buffer = TextBuffer::new("e🙂漢");
        assert_eq!(buffer.len_utf16(), 4);
        assert_eq!(buffer.range_from_utf16(&(1..3)), 1..5);
        assert_eq!(buffer.range_to_utf16(&(1..5)), 1..3);
        assert_eq!(buffer.offset_from_utf16(99), buffer.text().len());
    }

    #[test]
    fn composition_marks_then_commits() {
        let mut buffer = TextBuffer::new("AZ");
        buffer.move_to(1);
        buffer.replace_and_mark(None, "ni", None);
        assert_eq!(buffer.text(), "AniZ");
        assert_eq!(buffer.marked(), Some(1..3));
        buffer.replace(None, "你");
        assert_eq!(buffer.text(), "A你Z");
        assert_eq!(buffer.marked(), None);
        assert_eq!(buffer.cursor(), 4);
    }

    #[test]
    fn out_of_range_offsets_are_clamped() {
        let mut buffer = TextBuffer::new("é");
        buffer.set_selection(1..50);
        assert_eq!(buffer.selection(), 0..2);
        buffer.replace(Some(5..9), "x");
        assert_eq!(buffer.text(), "éx");
    }
}
