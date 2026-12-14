//! Colour YAML in the existing editor, including unfinished lines. Only
//! highlighting uses this tokenizer. The engine codec validates the text.

use crate::cypher::{Token, TokenKind};

/// Split at ASCII delimiters, keeping byte offsets even in Unicode text.
/// Every byte (including whitespace) belongs to exactly one token.
pub fn tokenize(source: &str) -> Vec<Token> {
    use TokenKind::*;
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        let next = bytes[at];
        at += 1;
        let kind = match next {
            b if b.is_ascii_whitespace() => {
                while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
                    at += 1;
                }
                Whitespace
            }
            b'#' => {
                while at < bytes.len() && bytes[at] != b'\n' {
                    at += 1;
                }
                Comment
            }
            b'[' | b']' | b'{' | b'}' | b',' | b':' => Punctuation,
            _ => {
                if matches!(next, b'\'' | b'"') {
                    while at < bytes.len() && bytes[at] != b'\n' {
                        let b = bytes[at];
                        at += 1;
                        if b == b'\\' && next == b'"' && at < bytes.len() {
                            at += 1;
                        } else if b == next {
                            if next == b'\'' && bytes.get(at) == Some(&next) {
                                at += 1;
                            } else {
                                break;
                            }
                        }
                    }
                } else {
                    while at < bytes.len()
                        && !bytes[at].is_ascii_whitespace()
                        && !b"[]{}:,".contains(&bytes[at])
                    {
                        at += 1;
                    }
                }
                let value = &source[start..at];
                if bytes.get(at) == Some(&b':') {
                    Keyword
                } else if matches!(value, "true" | "false" | "null" | "~") {
                    Label
                } else if value.parse::<f64>().is_ok() {
                    Number
                } else {
                    String
                }
            }
        };
        tokens.push(Token {
            kind,
            range: start..at,
        });
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_strings_and_comments_in_an_unfinished_document() {
        let source = "items: [12, 'a # b', \"c\\\"📙\"] # こんにちは\n";
        let kinds = tokenize(source)
            .into_iter()
            .filter(|t| t.kind != TokenKind::Whitespace)
            .map(|t| (t.kind, &source[t.range]))
            .collect::<Vec<_>>();
        assert_eq!(kinds[0], (TokenKind::Keyword, "items"));
        assert_eq!(kinds[3], (TokenKind::Number, "12"));
        assert_eq!(kinds[5], (TokenKind::String, "'a # b'"));
        assert_eq!(kinds[9], (TokenKind::Comment, "# こんにちは"));
        for (at, _) in source.char_indices() {
            let partial = &source[..at];
            assert_eq!(
                tokenize(partial)
                    .into_iter()
                    .map(|t| &partial[t.range])
                    .collect::<String>(),
                partial
            );
        }
    }
}
