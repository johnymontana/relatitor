//! Cypher text as the editor shows it (issue #21): a tokenizer for highlighting,
//! bracket matching, where in a statement the engine says an error is, and
//! what to complete at the cursor (issue #22, [`complete`]).
//!
//! None of this parses Cypher for the engine. The tokenizer is for display only:
//! it never fails, covers every byte of the text, and guesses where the text is
//! not yet valid. The engine decides what a statement means.
//!
//! Offsets are byte offsets into the UTF-8 text. [`ErrorPosition`] also gives a
//! 1-based line and a 1-based column counted in characters.

mod brackets;
mod complete;
mod position;
mod quote;
mod rows;
mod tokenize;

pub use brackets::matching_bracket;
pub use complete::{
    CompletionContext, CompletionItem, CompletionSource, Completions, ItemKind, MAX_ITEMS, Routine,
    Routines, SHOW_FUNCTIONS, SHOW_PROCEDURES, bound_labels, complete, context_at, load_routines,
    written_name,
};
pub use position::{ErrorPosition, error_position};
pub use quote::quote_name;
pub use rows::{DisplayRow, DisplayRows};
pub use tokenize::{KEYWORDS, Token, TokenKind, tokenize};

#[cfg(test)]
mod tests;
