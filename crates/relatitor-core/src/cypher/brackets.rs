//! Bracket matching over the tokens, so brackets inside strings and comments
//! are skipped.

use super::{Token, TokenKind};

/// The offset of the bracket that matches the one at `offset`: the bracket
/// that starts at `offset`, else the one that ends there (the cursor just after
/// it). `None` when there is no bracket there or it is not matched. `tokens`
/// must be [`tokenize`](super::tokenize)'s tokens of `text`.
pub fn matching_bracket(tokens: &[Token], text: &str, offset: usize) -> Option<usize> {
    let bracket = |index: usize| -> Option<(usize, char)> {
        let token = tokens.get(index)?;
        if token.kind != TokenKind::Punctuation {
            return None;
        }
        let c = text.get(token.range.clone())?.chars().next()?;
        "()[]{}".contains(c).then_some((token.range.start, c))
    };
    let index = tokens
        .binary_search_by(|token| token.range.start.cmp(&offset))
        .ok()
        .filter(|index| bracket(*index).is_some())
        .or_else(|| {
            tokens
                .binary_search_by(|token| token.range.end.cmp(&offset))
                .ok()
                .filter(|index| bracket(*index).is_some())
        })?;
    let (_, c) = bracket(index)?;
    let (open, close, forward) = match c {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        '{' => ('{', '}', true),
        ')' => ('(', ')', false),
        ']' => ('[', ']', false),
        _ => ('{', '}', false),
    };
    let (same, other) = if forward {
        (open, close)
    } else {
        (close, open)
    };
    let mut depth = 0usize;
    let mut visit = |index: usize| -> Option<usize> {
        let (at, c) = bracket(index)?;
        if c == same {
            depth += 1;
        } else if c == other {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
        None
    };
    if forward {
        (index..tokens.len()).find_map(&mut visit)
    } else {
        (0..=index).rev().find_map(&mut visit)
    }
}
