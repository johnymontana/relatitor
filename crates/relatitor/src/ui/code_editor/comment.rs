//! Comment toggling: `// ` on every selected line.
//!
//! When every selected line that is not blank already starts with `//` after
//! its indent, the marker (and one space after it) comes off. Otherwise `// `
//! goes on every line that is not blank, at the smallest indent among them, so
//! the markers line up.

use super::buffer::EditorBuffer;
use super::indent::{LineEdit, Splice, line_edit, selected_lines};

/// The comment marker the editor adds.
pub const MARKER: &str = "// ";

/// The edit that toggles comments on the selected lines, or `None` when every
/// selected line is blank.
pub fn toggle_comment(buffer: &EditorBuffer) -> Option<LineEdit> {
    let lines: Vec<(usize, &str)> = selected_lines(buffer)
        .map(|line| (buffer.line_range(line).start, buffer.line_text(line)))
        .filter(|(_, text)| !text.trim().is_empty())
        .collect();
    if lines.is_empty() {
        return None;
    }
    let indent = |text: &str| text.len() - text.trim_start_matches([' ', '\t']).len();
    let commented = lines
        .iter()
        .all(|(_, text)| text[indent(text)..].starts_with("//"));
    let splices = if commented {
        lines
            .iter()
            .map(|(start, text)| {
                let at = indent(text);
                let removed = if text[at..].starts_with(MARKER) {
                    MARKER.len()
                } else {
                    2
                };
                Splice {
                    at: start + at,
                    removed,
                    inserted: "",
                }
            })
            .collect()
    } else {
        let column = lines
            .iter()
            .map(|(_, text)| indent(text))
            .min()
            .unwrap_or(0);
        lines
            .iter()
            .map(|(start, _)| Splice {
                at: start + column,
                removed: 0,
                inserted: MARKER,
            })
            .collect()
    };
    Some(line_edit(buffer, splices, false))
}
