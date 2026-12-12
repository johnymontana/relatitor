//! Cypher text as the editor shows it (issue #21): a tokenizer for highlighting,
//! bracket matching, and where in a statement the engine says an error is.
//!
//! None of this parses Cypher for the engine. The tokenizer is for display only:
//! it never fails, covers every byte of the text, and guesses where the text is
//! not yet valid. The engine decides what a statement means.
//!
//! Offsets are byte offsets into the UTF-8 text. [`ErrorPosition`] also gives a
//! 1-based line and a 1-based column counted in characters.

mod brackets;
mod position;
mod quote;
mod tokenize;

pub use brackets::matching_bracket;
pub use position::{ErrorPosition, error_position};
pub use quote::quote_name;
pub use tokenize::{KEYWORDS, Token, TokenKind, tokenize};

#[cfg(test)]
mod tests;
