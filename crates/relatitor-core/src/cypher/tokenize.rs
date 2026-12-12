//! A tokenizer for highlighting Cypher. It never fails and never panics: every
//! byte of the text is in exactly one token, in order, and text that is not yet
//! valid (an unterminated string or comment, a stray character) still gets one.

use std::ops::Range;

/// What a token is, as far as highlighting cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// A Cypher keyword such as `MATCH` or `ORDER`, in any case.
    Keyword,
    /// A node label: a name after `:` in a node pattern `(...)` or in a label
    /// predicate such as `WHERE n:Person`.
    Label,
    /// A relationship type: a name after `:` in a relationship pattern `[...]`.
    RelationshipType,
    /// A property key: a name after `.`, or a key in a map `{key: ...}`.
    Property,
    /// A string literal in single or double quotes, or one not yet closed.
    String,
    /// A number literal.
    Number,
    /// A parameter, `$name` or `$0`.
    Parameter,
    /// A `//` line comment or a `/* */` block comment, or one not yet closed.
    Comment,
    /// Any other name: a variable, a function, a procedure.
    Identifier,
    /// One punctuation character, such as `(`, `:` or `-`.
    Punctuation,
    /// Spaces, tabs and line breaks.
    Whitespace,
    /// A character Cypher does not use outside strings and comments.
    Unknown,
}

/// One token: its kind and the bytes of the text it covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub range: Range<usize>,
}

/// The keywords highlighted as such, in capitals. Matching ignores case.
/// `OPTIONAL MATCH` and `ORDER BY` are two keywords each. Words that are more
/// often function names, such as `count`, `collect` or `any`, are not here.
pub const KEYWORDS: &[&str] = &[
    "ALL",
    "AND",
    "AS",
    "ASC",
    "ASCENDING",
    "BY",
    "CALL",
    "CASE",
    "CONSTRAINT",
    "CONTAINS",
    "CREATE",
    "CSV",
    "DELETE",
    "DESC",
    "DESCENDING",
    "DETACH",
    "DISTINCT",
    "DROP",
    "ELSE",
    "END",
    "ENDS",
    "EXISTS",
    "EXPLAIN",
    "FALSE",
    "FIELDTERMINATOR",
    "FINISH",
    "FOR",
    "FOREACH",
    "FROM",
    "HEADERS",
    "IF",
    "IN",
    "INDEX",
    "IS",
    "LIMIT",
    "LOAD",
    "MATCH",
    "MERGE",
    "NOT",
    "NULL",
    "OF",
    "OFFSET",
    "ON",
    "OPTIONAL",
    "OR",
    "ORDER",
    "PROFILE",
    "REMOVE",
    "REQUIRE",
    "RETURN",
    "ROWS",
    "SET",
    "SHOW",
    "SKIP",
    "STARTS",
    "THEN",
    "TRANSACTIONS",
    "TRUE",
    "UNION",
    "UNIQUE",
    "UNWIND",
    "USE",
    "WHEN",
    "WHERE",
    "WITH",
    "XOR",
    "YIELD",
];

/// The characters that are punctuation, one token each.
const PUNCTUATION: &str = "()[]{},;.:|&!<>=+-*/%^~?";

/// Whether `word` is a keyword, ignoring case.
pub fn is_keyword(word: &str) -> bool {
    KEYWORDS
        .iter()
        .any(|keyword| keyword.eq_ignore_ascii_case(word))
}

/// The tokens of `text`, in order, covering every byte.
pub fn tokenize(text: &str) -> Vec<Token> {
    let mut lexer = Lexer {
        text,
        tokens: Vec::new(),
        brackets: Vec::new(),
        pending_label: None,
        last_label: None,
        last: None,
    };
    lexer.run();
    lexer.tokens
}

struct Lexer<'a> {
    text: &'a str,
    tokens: Vec<Token>,
    /// The open brackets, innermost last.
    brackets: Vec<char>,
    /// A `:` (or `|`, `&` after a label) was just read: the next name is this.
    pending_label: Option<TokenKind>,
    /// The last significant token was a label or relationship type of this kind.
    last_label: Option<TokenKind>,
    /// The last significant token: its kind and, for punctuation, its character.
    last: Option<(TokenKind, char)>,
}

impl Lexer<'_> {
    fn run(&mut self) {
        let mut at = 0;
        while let Some(c) = self.text[at..].chars().next() {
            let start = at;
            let rest = &self.text[at..];
            let kind = if c.is_whitespace() {
                at = self.take_while(at, char::is_whitespace);
                TokenKind::Whitespace
            } else if rest.starts_with("//") {
                at = rest.find('\n').map_or(self.text.len(), |end| at + end);
                TokenKind::Comment
            } else if let Some(body) = rest.strip_prefix("/*") {
                at = body
                    .find("*/")
                    .map_or(self.text.len(), |end| at + 2 + end + 2);
                TokenKind::Comment
            } else if c == '\'' || c == '"' {
                at = self.string_end(at, c);
                TokenKind::String
            } else if c == '`' {
                at = self.backtick_end(at);
                self.name(start, false)
            } else if c == '$' {
                at = if rest[1..].starts_with('`') {
                    self.backtick_end(at + 1)
                } else {
                    self.take_while(at + 1, is_name_char)
                };
                TokenKind::Parameter
            } else if c.is_ascii_digit() {
                at = self.number_end(at);
                TokenKind::Number
            } else if c.is_alphabetic() || c == '_' {
                at = self.take_while(at, is_name_char);
                self.name(start, true)
            } else if PUNCTUATION.contains(c) {
                at += 1;
                self.punctuation(c);
                TokenKind::Punctuation
            } else {
                at += c.len_utf8();
                TokenKind::Unknown
            };
            self.push(kind, start..at, c);
        }
    }

    fn push(&mut self, kind: TokenKind, range: Range<usize>, first: char) {
        match kind {
            TokenKind::Whitespace | TokenKind::Comment => {}
            TokenKind::Punctuation => self.last = Some((kind, first)),
            TokenKind::Label | TokenKind::RelationshipType => {
                self.last = Some((kind, first));
                self.last_label = Some(kind);
            }
            _ => {
                self.last = Some((kind, first));
                self.pending_label = None;
                self.last_label = None;
            }
        }
        self.tokens.push(Token { kind, range });
    }

    /// Updates the bracket and label state for a punctuation character.
    fn punctuation(&mut self, c: char) {
        let after_label = self.last_label.take();
        let pending = self.pending_label.take();
        match c {
            '(' | '[' | '{' => self.brackets.push(c),
            ')' | ']' | '}' => {
                self.brackets.pop();
            }
            ':' => {
                self.pending_label = after_label.or(match self.brackets.last() {
                    Some('(') | None => Some(TokenKind::Label),
                    Some('[') => Some(TokenKind::RelationshipType),
                    _ => None,
                });
            }
            // Label expressions: `:A|B`, `:A&B`, `:!A`.
            '|' | '&' => self.pending_label = after_label,
            '!' => self.pending_label = pending,
            _ => {}
        }
    }

    /// The kind of the name that starts at `start`, an identifier when
    /// `plain`, else a name in backticks.
    fn name(&mut self, start: usize, plain: bool) -> TokenKind {
        if let Some(kind) = self.pending_label.take() {
            return kind;
        }
        if self.last == Some((TokenKind::Punctuation, '.')) {
            return TokenKind::Property;
        }
        let end = if plain {
            self.take_while(start, is_name_char)
        } else {
            self.backtick_end(start)
        };
        if self.brackets.last() == Some(&'{') && self.followed_by_colon(end) {
            return TokenKind::Property;
        }
        if plain && is_keyword(&self.text[start..end]) {
            return TokenKind::Keyword;
        }
        TokenKind::Identifier
    }

    /// Whether the next character after `at` that is not a space is `:`.
    fn followed_by_colon(&self, at: usize) -> bool {
        self.text[at..].trim_start().starts_with(':')
    }

    fn take_while(&self, at: usize, keep: impl Fn(char) -> bool) -> usize {
        self.text[at..]
            .char_indices()
            .find(|(_, c)| !keep(*c))
            .map_or(self.text.len(), |(offset, _)| at + offset)
    }

    /// The end of the string that opens with `quote` at `at`, after its closing
    /// quote, or the end of the text.
    fn string_end(&self, at: usize, quote: char) -> usize {
        let mut chars = self.text[at + 1..].char_indices();
        while let Some((offset, c)) = chars.next() {
            if c == '\\' {
                chars.next();
            } else if c == quote {
                return at + 1 + offset + 1;
            }
        }
        self.text.len()
    }

    /// The end of the name in backticks that opens at `at`. A doubled backtick
    /// inside is an escaped one.
    fn backtick_end(&self, at: usize) -> usize {
        let mut offset = at + 1;
        while let Some(found) = self.text[offset..].find('`') {
            let close = offset + found;
            if self.text[close + 1..].starts_with('`') {
                offset = close + 2;
            } else {
                return close + 1;
            }
        }
        self.text.len()
    }

    fn number_end(&self, at: usize) -> usize {
        let rest = &self.text[at..];
        if rest.starts_with("0x") || rest.starts_with("0X") || rest.starts_with("0o") {
            return self.take_while(at + 2, |c| c.is_ascii_hexdigit() || c == '_');
        }
        let mut end = self.take_while(at, |c| c.is_ascii_digit() || c == '_');
        let digit_at = |offset: usize| {
            self.text[offset..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        };
        if self.text[end..].starts_with('.') && digit_at(end + 1) {
            end = self.take_while(end + 1, |c| c.is_ascii_digit() || c == '_');
        }
        let exponent = &self.text[end..];
        if exponent.starts_with(['e', 'E']) {
            let sign = usize::from(exponent[1..].starts_with(['+', '-']));
            if digit_at(end + 1 + sign) {
                end = self.take_while(end + 1 + sign, |c| c.is_ascii_digit());
            }
        }
        end
    }
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}
