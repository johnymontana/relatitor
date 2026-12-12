//! The text and selection of the editor, with no GPUI in it, so the editing
//! rules can be tested on their own.
//!
//! Offsets are byte offsets into the UTF-8 text and fall on a grapheme boundary
//! when they come from the movements here. Line breaks are always `\n`: pasted
//! `\r\n` and `\r` become `\n`. The platform's input method speaks UTF-16, so
//! conversions are provided, as in `ui::text_input`.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

/// What one replacement changed: at `start`, `removed` became `inserted`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub start: usize,
    pub removed: String,
    pub inserted: String,
}

/// Multi-line text, a selection and the range an input method is composing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorBuffer {
    text: String,
    /// The selection, start before end. Empty when it is just the cursor.
    selected: Range<usize>,
    /// Whether the cursor is at the start of the selection.
    reversed: bool,
    /// Text an input method is still composing.
    marked: Option<Range<usize>>,
    /// The column, in graphemes, that Up and Down aim for.
    goal: Option<usize>,
    /// The byte offset at which each line starts. The first is 0.
    line_starts: Vec<usize>,
}

impl Default for EditorBuffer {
    fn default() -> Self {
        Self::new("")
    }
}

impl EditorBuffer {
    /// A buffer holding `text`, with the cursor at its end.
    pub fn new(text: &str) -> Self {
        let text = normalize(text);
        let end = text.len();
        let mut buffer = Self {
            text,
            selected: end..end,
            reversed: false,
            marked: None,
            goal: None,
            line_starts: Vec::new(),
        };
        buffer.index_lines();
        buffer
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn len(&self) -> usize {
        self.text.len()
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

    /// The fixed end of the selection.
    pub fn anchor(&self) -> usize {
        if self.reversed {
            self.selected.end
        } else {
            self.selected.start
        }
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selected.clone()]
    }

    /// The number of lines; an empty text has one.
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// The line `offset` is on, from 0.
    pub fn line_of(&self, offset: usize) -> usize {
        match self.line_starts.binary_search(&offset) {
            Ok(line) => line,
            Err(next) => next - 1,
        }
    }

    /// The bytes of `line` (from 0), without its line break.
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let line = line.min(self.line_count() - 1);
        let start = self.line_starts[line];
        let end = self
            .line_starts
            .get(line + 1)
            .map_or(self.text.len(), |next| next - 1);
        start..end
    }

    /// The text of `line`, without its line break.
    pub fn line_text(&self, line: usize) -> &str {
        &self.text[self.line_range(line)]
    }

    /// Puts the cursor at `offset`, with nothing selected.
    pub fn move_to(&mut self, offset: usize) {
        let offset = self.fit(offset);
        self.selected = offset..offset;
        self.reversed = false;
        self.goal = None;
    }

    /// Moves the cursor to `offset`, keeping the other end of the selection.
    pub fn select_to(&mut self, offset: usize) {
        let offset = self.fit(offset);
        let anchor = self.anchor();
        self.reversed = offset < anchor;
        self.selected = anchor.min(offset)..anchor.max(offset);
        self.goal = None;
    }

    /// Sets the selection (bytes), as an input method or a find does.
    pub fn set_selection(&mut self, range: Range<usize>) {
        self.selected = self.clamp(range);
        self.reversed = false;
        self.goal = None;
    }

    pub fn left(&mut self) {
        if self.selected.is_empty() {
            self.move_to(self.previous_boundary(self.cursor()));
        } else {
            self.move_to(self.selected.start);
        }
    }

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

    /// Up arrow: the same column on the line above, or the start of the text.
    pub fn up(&mut self) {
        let target = self.vertical(-1);
        let goal = self.goal_column();
        self.move_to(target);
        self.goal = Some(goal);
    }

    /// Down arrow: the same column on the line below, or the end of the text.
    pub fn down(&mut self) {
        let target = self.vertical(1);
        let goal = self.goal_column();
        self.move_to(target);
        self.goal = Some(goal);
    }

    pub fn select_up(&mut self) {
        let target = self.vertical(-1);
        let goal = self.goal_column();
        self.select_to(target);
        self.goal = Some(goal);
    }

    pub fn select_down(&mut self) {
        let target = self.vertical(1);
        let goal = self.goal_column();
        self.select_to(target);
        self.goal = Some(goal);
    }

    /// Home: to the first character of the line that is not a space, or, from
    /// there, to the start of the line.
    pub fn home(&mut self) {
        let target = self.home_target();
        self.move_to(target);
    }

    pub fn select_home(&mut self) {
        let target = self.home_target();
        self.select_to(target);
    }

    /// End: to the end of the line.
    pub fn end(&mut self) {
        let target = self.line_range(self.line_of(self.cursor())).end;
        self.move_to(target);
    }

    pub fn select_end(&mut self) {
        let target = self.line_range(self.line_of(self.cursor())).end;
        self.select_to(target);
    }

    pub fn select_all(&mut self) {
        self.move_to(0);
        self.select_to(self.text.len());
    }

    /// The word at `offset`, for a double click: the run of word characters,
    /// spaces or one other character there.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let offset = self.fit(offset);
        self.text
            .split_word_bound_indices()
            .map(|(start, word)| start..start + word.len())
            .find(|range| {
                range.contains(&offset) || range.end == self.text.len() && offset == range.end
            })
            .unwrap_or(offset..offset)
    }

    /// Backspace: deletes the selection, or the grapheme before the cursor.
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

    /// Delete: deletes the selection, or the grapheme after the cursor.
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

    /// Replaces `range` (bytes), or else the composing text, or else the
    /// selection, with `new_text`, and puts the cursor after it.
    pub fn replace(&mut self, range: Option<Range<usize>>, new_text: &str) -> Change {
        let new_text = normalize(new_text);
        let range = range
            .or(self.marked.clone())
            .unwrap_or(self.selected.clone());
        let range = self.clamp(range);
        let removed = self.text[range.clone()].to_owned();
        self.text.replace_range(range.clone(), &new_text);
        self.index_lines();
        let cursor = range.start + new_text.len();
        self.selected = cursor..cursor;
        self.reversed = false;
        self.marked = None;
        self.goal = None;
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
        let change = self.replace(range, new_text);
        let start = change.start;
        let len = change.inserted.len();
        self.marked = (len > 0).then(|| start..start + len);
        if let Some(inner) = selected {
            self.selected = self.clamp(start + inner.start.min(len)..start + inner.end.min(len));
        }
        change
    }

    /// Ends composition, keeping the text.
    pub fn unmark(&mut self) {
        self.marked = None;
    }

    /// The grapheme boundary before `offset`, or 0.
    pub fn previous_boundary(&self, offset: usize) -> usize {
        // A line break is its own grapheme, so looking within the line suffices.
        let line = self.line_range(self.line_of(offset));
        if offset <= line.start {
            return offset.saturating_sub(1);
        }
        self.text[line.start..offset]
            .grapheme_indices(true)
            .next_back()
            .map_or(line.start, |(at, _)| line.start + at)
    }

    /// The grapheme boundary after `offset`, or the end.
    pub fn next_boundary(&self, offset: usize) -> usize {
        let line = self.line_range(self.line_of(offset));
        if offset >= line.end {
            return (offset + 1).min(self.text.len());
        }
        self.text[offset..line.end]
            .grapheme_indices(true)
            .nth(1)
            .map_or(line.end, |(at, _)| offset + at)
    }

    /// The column of `offset` on its line, in graphemes.
    pub fn column_of(&self, offset: usize) -> usize {
        let line = self.line_range(self.line_of(offset));
        self.text[line.start..offset.clamp(line.start, line.end)]
            .graphemes(true)
            .count()
    }

    /// The offset on `line` at `column` graphemes, or the line's end.
    pub fn offset_at(&self, line: usize, column: usize) -> usize {
        let range = self.line_range(line);
        self.text[range.clone()]
            .grapheme_indices(true)
            .nth(column)
            .map_or(range.end, |(at, _)| range.start + at)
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
        offset_from_utf16(&self.text, offset)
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

    fn goal_column(&self) -> usize {
        self.goal.unwrap_or_else(|| self.column_of(self.cursor()))
    }

    /// Where Up (`-1`) or Down (`1`) goes from the cursor.
    fn vertical(&self, direction: isize) -> usize {
        let line = self.line_of(self.cursor());
        let goal = self.goal_column();
        match line.checked_add_signed(direction) {
            Some(target) if target < self.line_count() => self.offset_at(target, goal),
            _ if direction < 0 => 0,
            _ => self.text.len(),
        }
    }

    fn home_target(&self) -> usize {
        let cursor = self.cursor();
        let range = self.line_range(self.line_of(cursor));
        let line = &self.text[range.clone()];
        let first = range.start + (line.len() - line.trim_start_matches([' ', '\t']).len());
        if cursor == first { range.start } else { first }
    }

    fn index_lines(&mut self) {
        self.line_starts.clear();
        self.line_starts.push(0);
        self.line_starts
            .extend(self.text.match_indices('\n').map(|(at, _)| at + 1));
    }

    /// `offset` limited to the text and moved back to a character boundary.
    fn fit(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    /// `range` limited to the text and to character boundaries.
    fn clamp(&self, range: Range<usize>) -> Range<usize> {
        let (start, end) = (self.fit(range.start), self.fit(range.end));
        start.min(end)..start.max(end)
    }
}

/// A UTF-16 offset into `text` as a byte offset.
pub fn offset_from_utf16(text: &str, offset: usize) -> usize {
    let mut utf16 = 0;
    let mut utf8 = 0;
    for c in text.chars() {
        if utf16 >= offset {
            break;
        }
        utf16 += c.len_utf16();
        utf8 += c.len_utf8();
    }
    utf8
}

/// Line breaks as `\n` only.
pub fn normalize(text: &str) -> String {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    }
}
