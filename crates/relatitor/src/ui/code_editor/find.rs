//! Find in the editor: every match of the query, and the next or previous one
//! from the cursor.

use std::ops::Range;

/// Every match of `query` in `text`, in order and not overlapping, as byte
/// ranges. Without `case_sensitive`, letters match in either case. An empty
/// query matches nothing.
pub fn find_all(text: &str, query: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return text
            .match_indices(query)
            .map(|(at, found)| at..at + found.len())
            .collect();
    }
    let mut found = Vec::new();
    let mut at = 0;
    while at < text.len() {
        match match_len(&text[at..], query) {
            Some(len) => {
                found.push(at..at + len);
                at += len;
            }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    found
}

/// The length in bytes of `query` at the start of `text`, ignoring case.
fn match_len(text: &str, query: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for wanted in query.chars() {
        let (_, c) = chars.next()?;
        if !c.to_lowercase().eq(wanted.to_lowercase()) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(at, _)| at))
}

/// The index of the first match that starts at or after `offset`, going round
/// to the first.
pub fn next_from(matches: &[Range<usize>], offset: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(
        matches
            .iter()
            .position(|found| found.start >= offset)
            .unwrap_or(0),
    )
}

/// The index of the last match that ends at or before `offset`, going round
/// to the last.
pub fn previous_from(matches: &[Range<usize>], offset: usize) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    Some(
        matches
            .iter()
            .rposition(|found| found.end <= offset)
            .unwrap_or(matches.len() - 1),
    )
}
