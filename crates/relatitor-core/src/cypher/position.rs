//! Where in a statement the engine says an error is.
//!
//! Relate 1.6.0 reports a position in three ways, and `tests/cypher.rs` pins
//! which statements give which (ADR-0045):
//!
//! - A byte span on the error (Relate's ADR-0800), carried as
//!   [`SessionError::Rejected`]'s `span`. The embedded engine attaches none to
//!   the statements tested, but it is read first when it is there.
//! - A parse error with the source line and a caret under the column:
//!   `parse error: <message>\n  <line>\n  <spaces>^`. The text gives no line
//!   number, so the line is found by its text, and only when exactly one line
//!   of the statement matches. A long line is cut to a window with `…` at the
//!   cut ends.
//! - A parse error `... at line L, col C`, the column counted in bytes. Line 0
//!   means no position; a parse error at the end of the input says `(EOF)`,
//!   which puts the position at the end of the statement.
//!
//! The last two read the engine's message text, which an engine upgrade may
//! change. Semantic errors (an undefined variable, an unknown function) come
//! with neither, so they have no position.

use crate::session::SessionError;

/// A position in a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ErrorPosition {
    /// The line, from 1.
    pub line: usize,
    /// The column, from 1, counted in characters.
    pub column: usize,
    /// The byte offset into the statement.
    pub offset: usize,
}

impl ErrorPosition {
    /// The position of byte `offset` in `text`, moved back to a character
    /// boundary and limited to the text.
    pub fn at_offset(text: &str, offset: usize) -> Self {
        let mut offset = offset.min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        let head = &text[..offset];
        let line_start = head.rfind('\n').map_or(0, |at| at + 1);
        Self {
            line: head.matches('\n').count() + 1,
            column: head[line_start..].chars().count() + 1,
            offset,
        }
    }
}

/// Where the engine says `err` is in `statement`, when it says. `None` for an
/// error that is not a rejected statement, or that gives no position.
pub fn error_position(statement: &str, err: &SessionError) -> Option<ErrorPosition> {
    let SessionError::Rejected { message, span, .. } = err else {
        return None;
    };
    if let Some(span) = span
        && statement.is_char_boundary(span.start)
    {
        return Some(ErrorPosition::at_offset(statement, span.start));
    }
    from_line_and_column(statement, message)
        .or_else(|| from_caret(statement, message))
        .or_else(|| at_end_of_input(statement, message))
}

/// `at line L, col C` with L from 1; C counts bytes from 1.
fn from_line_and_column(statement: &str, message: &str) -> Option<ErrorPosition> {
    const AT_LINE: &str = "at line ";
    const COL: &str = ", col ";
    let mut rest = message;
    while let Some(found) = rest.find(AT_LINE) {
        rest = &rest[found + AT_LINE.len()..];
        let Some((line, after)) = leading_number(rest) else {
            continue;
        };
        let Some((column, _)) = after.strip_prefix(COL).and_then(leading_number) else {
            continue;
        };
        if line == 0 || column == 0 {
            continue;
        }
        let start = line_starts(statement).nth(line - 1)?;
        let text = &statement[start..];
        let text = &text[..text.find('\n').unwrap_or(text.len())];
        return Some(ErrorPosition::at_offset(
            statement,
            start + (column - 1).min(text.len()),
        ));
    }
    None
}

/// The source line and the caret line under it.
fn from_caret(statement: &str, message: &str) -> Option<ErrorPosition> {
    const ELLIPSIS: char = '…';
    let lines: Vec<&str> = message.split('\n').collect();
    let caret_at = (1..lines.len()).find(|&i| {
        let line = lines[i].trim_end();
        line.strip_suffix('^')
            .is_some_and(|spaces| spaces.len() >= 2 && spaces.chars().all(|c| c == ' '))
    })?;
    // Both lines are indented by two spaces.
    let caret = lines[caret_at].trim_end().len() - 1 - 2;
    let excerpt = lines[caret_at - 1].strip_prefix("  ")?;
    let (body, lead) = match excerpt.strip_prefix(ELLIPSIS) {
        Some(body) => (body, 1),
        None => (excerpt, 0),
    };
    let (body, cut_end) = match body.strip_suffix(ELLIPSIS) {
        Some(body) => (body, true),
        None => (body, false),
    };
    let whole = lead == 0 && !cut_end;
    // Each (line start, byte offset of the excerpt in that line) that fits.
    let mut found = Vec::new();
    for start in line_starts(statement) {
        let line = &statement[start..];
        let line = &line[..line.find('\n').unwrap_or(line.len())];
        if whole {
            if line == body {
                found.push(start);
            }
        } else {
            found.extend(line.match_indices(body).map(|(at, _)| start + at));
        }
    }
    let [start] = found.as_slice() else {
        return None;
    };
    let chars = caret.saturating_sub(lead);
    let within = body
        .char_indices()
        .nth(chars)
        .map_or(body.len(), |(at, _)| at);
    Some(ErrorPosition::at_offset(statement, start + within))
}

/// A parse error at the end of the input names the token `(EOF)`.
fn at_end_of_input(statement: &str, message: &str) -> Option<ErrorPosition> {
    message
        .contains("(EOF)")
        .then(|| ErrorPosition::at_offset(statement, statement.trim_end().len()))
}

/// The digits at the start of `text` as a number, and the text after them.
fn leading_number(text: &str) -> Option<(usize, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    Some((text[..end].parse().ok()?, &text[end..]))
}

/// The byte offset at which each line of `text` starts.
fn line_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    std::iter::once(0).chain(text.match_indices('\n').map(|(at, _)| at + 1))
}
