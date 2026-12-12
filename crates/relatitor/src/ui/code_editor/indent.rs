//! Indentation: what Enter inserts, and Tab and Shift-Tab on lines.
//!
//! The unit is two spaces. Enter keeps the line's indent and adds one unit
//! after an unclosed `(`, `[` or `{` (brackets in strings and comments do not
//! count). Tab with no selection inserts spaces to the next unit; with a
//! selection it indents every selected line. Shift-Tab takes up to one unit
//! (or one tab) off the start of each selected line, or the cursor's line.

use std::ops::Range;

use relatitor_core::cypher::{TokenKind, tokenize};

use super::buffer::EditorBuffer;

/// The indent unit.
pub const UNIT: &str = "  ";

/// A replacement of whole lines: put `text` in place of `range`, then select
/// `selection` (with the cursor at its start when `reversed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
    pub reversed: bool,
}

/// One change inside a line: at byte `at`, `removed` bytes become `inserted`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Splice {
    pub at: usize,
    pub removed: usize,
    pub inserted: &'static str,
}

/// What Enter inserts at the cursor: a line break, the line's indent, and one
/// more unit after an unclosed bracket.
pub fn newline(buffer: &EditorBuffer) -> String {
    let cursor = buffer.selection().start;
    let line = buffer.line_range(buffer.line_of(cursor));
    let before = &buffer.text()[line.start..cursor];
    let indent_len = before.len() - before.trim_start_matches([' ', '\t']).len();
    let mut text = String::from("\n");
    text.push_str(&before[..indent_len]);
    let mut depth = 0isize;
    for token in tokenize(before) {
        if token.kind == TokenKind::Punctuation {
            match &before[token.range] {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth -= 1,
                _ => {}
            }
        }
    }
    if depth > 0 {
        text.push_str(UNIT);
    }
    text
}

/// What Tab inserts with no selection: spaces to the next indent unit.
pub fn tab_spaces(buffer: &EditorBuffer) -> &'static str {
    if buffer.column_of(buffer.cursor()).is_multiple_of(UNIT.len()) {
        UNIT
    } else {
        " "
    }
}

/// The lines the selection touches, from 0. A selection that ends at the start
/// of a line does not touch that line.
pub fn selected_lines(buffer: &EditorBuffer) -> Range<usize> {
    let selection = buffer.selection();
    let first = buffer.line_of(selection.start);
    let mut last = buffer.line_of(selection.end);
    if last > first && buffer.line_range(last).start == selection.end {
        last -= 1;
    }
    first..last + 1
}

/// Tab on a selection: one unit at the start of every selected line that is
/// not empty.
pub fn indent(buffer: &EditorBuffer) -> LineEdit {
    let splices = selected_lines(buffer)
        .filter(|line| !buffer.line_text(*line).is_empty())
        .map(|line| Splice {
            at: buffer.line_range(line).start,
            removed: 0,
            inserted: UNIT,
        })
        .collect();
    line_edit(buffer, splices, true)
}

/// Shift-Tab: up to one unit, or one tab, off the start of each selected line.
/// `None` when no line has any indent.
pub fn outdent(buffer: &EditorBuffer) -> Option<LineEdit> {
    let splices: Vec<Splice> = selected_lines(buffer)
        .filter_map(|line| {
            let range = buffer.line_range(line);
            let text = buffer.line_text(line);
            let removed = if text.starts_with('\t') {
                1
            } else {
                text.len() - text.trim_start_matches(' ').len()
            }
            .min(UNIT.len());
            (removed > 0).then_some(Splice {
                at: range.start,
                removed,
                inserted: "",
            })
        })
        .collect();
    (!splices.is_empty()).then(|| line_edit(buffer, splices, false))
}

/// Applies `splices` (in order, on the selected lines) as one replacement of
/// the lines they are on, and moves the selection with the text. With
/// `keep_line_start`, a selection that starts at a splice stays before it.
pub fn line_edit(buffer: &EditorBuffer, splices: Vec<Splice>, keep_line_start: bool) -> LineEdit {
    let lines = selected_lines(buffer);
    let start = buffer.line_range(lines.start).start;
    let end = buffer.line_range(lines.end - 1).end;
    let text = buffer.text();
    let mut new_text = String::with_capacity(end - start + splices.len() * UNIT.len());
    let mut copied = start;
    for splice in &splices {
        new_text.push_str(&text[copied..splice.at]);
        new_text.push_str(splice.inserted);
        copied = splice.at + splice.removed;
    }
    new_text.push_str(&text[copied..end]);

    let map = |offset: usize, keep: bool| -> usize {
        let mut moved = offset as isize;
        for splice in &splices {
            if offset < splice.at || (keep && offset == splice.at) {
                break;
            }
            let within = (offset - splice.at).min(splice.removed);
            moved += splice.inserted.len() as isize - within as isize;
        }
        moved.max(0) as usize
    };
    let selection = buffer.selection();
    LineEdit {
        range: start..end,
        text: new_text,
        selection: map(selection.start, keep_line_start && !selection.is_empty())
            ..map(selection.end, false),
        reversed: buffer.is_reversed(),
    }
}
