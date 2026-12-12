use super::*;
use crate::session::{Rejection, SessionError};

use TokenKind::*;

/// The significant tokens of `text` as (kind, text), without whitespace.
fn kinds(text: &str) -> Vec<(TokenKind, &str)> {
    tokenize(text)
        .into_iter()
        .filter(|token| token.kind != Whitespace)
        .map(|token| (token.kind, &text[token.range]))
        .collect()
}

/// The kind of the first token whose text is `word`.
fn kind_of(text: &str, word: &str) -> TokenKind {
    kinds(text)
        .into_iter()
        .find(|(_, t)| *t == word)
        .unwrap_or_else(|| panic!("no token {word:?} in {text:?}"))
        .0
}

/// Every token is in order, touches the next and covers the whole text.
fn assert_covers(text: &str) {
    let tokens = tokenize(text);
    let mut at = 0;
    for token in &tokens {
        assert_eq!(token.range.start, at, "{text:?}: {tokens:?}");
        assert!(token.range.end > token.range.start, "{text:?}: {tokens:?}");
        assert!(text.is_char_boundary(token.range.end));
        at = token.range.end;
    }
    assert_eq!(at, text.len(), "{text:?}");
}

const EXAMPLE: &str = "MATCH (m:Message)-[:MENTIONS]->(e:Entity)\n\
                       OPTIONAL MATCH (s:Statement)-[:ABOUT]->(e)\n\
                       RETURN m, e, s LIMIT 25";

#[test]
fn the_brief_example_has_keywords_labels_and_types() {
    let tokens = kinds(EXAMPLE);
    let of = |kind| -> Vec<&str> {
        tokens
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, t)| *t)
            .collect()
    };
    assert_eq!(
        of(Keyword),
        ["MATCH", "OPTIONAL", "MATCH", "RETURN", "LIMIT"]
    );
    assert_eq!(of(Label), ["Message", "Entity", "Statement"]);
    assert_eq!(of(RelationshipType), ["MENTIONS", "ABOUT"]);
    assert_eq!(of(Number), ["25"]);
    assert_eq!(of(Identifier), ["m", "e", "s", "e", "m", "e", "s"]);
    assert_covers(EXAMPLE);
}

#[test]
fn each_kind_is_recognised() {
    let text = "WHERE e.name = 'Ada' AND m.id = $id // who\nRETURN 1.5e3, `odd name`, x /* done */";
    assert_eq!(kind_of(text, "WHERE"), Keyword);
    assert_eq!(kind_of(text, "e"), Identifier);
    assert_eq!(kind_of(text, "name"), Property);
    assert_eq!(kind_of(text, "'Ada'"), String);
    assert_eq!(kind_of(text, "$id"), Parameter);
    assert_eq!(kind_of(text, "// who"), Comment);
    assert_eq!(kind_of(text, "1.5e3"), Number);
    assert_eq!(kind_of(text, "`odd name`"), Identifier);
    assert_eq!(kind_of(text, "/* done */"), Comment);
    assert_eq!(kind_of(text, "="), Punctuation);
    assert_covers(text);
}

#[test]
fn keywords_ignore_case_and_property_names_are_not_keywords() {
    assert_eq!(kind_of("match (n) return n", "match"), Keyword);
    assert_eq!(kind_of("RETURN n.end, n.count", "end"), Property);
    assert_eq!(kind_of("RETURN count(n)", "count"), Identifier);
    assert_eq!(kind_of("ORDER BY n DESC", "BY"), Keyword);
    assert!(KEYWORDS.contains(&"OPTIONAL") && KEYWORDS.contains(&"ORDER"));
}

#[test]
fn map_keys_are_properties() {
    let text = "CREATE (n:Person {name: 'Ada', `full name` : 'A L'})";
    assert_eq!(kind_of(text, "name"), Property);
    assert_eq!(kind_of(text, "`full name`"), Property);
    assert_eq!(kind_of(text, "Person"), Label);
}

#[test]
fn label_expressions_and_predicates() {
    let text = "MATCH (n:A:B|C&!D)-[r:T|U]-() WHERE n:E RETURN n";
    for label in ["A", "B", "C", "D", "E"] {
        assert_eq!(kind_of(text, label), Label, "{label}");
    }
    assert_eq!(kind_of(text, "T"), RelationshipType);
    assert_eq!(kind_of(text, "U"), RelationshipType);
    assert_eq!(kind_of(text, "r"), Identifier);
    assert_eq!(kind_of("MATCH (n:`My Label`)", "`My Label`"), Label);
}

#[test]
fn parameters_by_name_number_and_backticks() {
    assert_eq!(kind_of("RETURN $0", "$0"), Parameter);
    assert_eq!(kind_of("RETURN $`a b`", "$`a b`"), Parameter);
    assert_eq!(kind_of("RETURN $", "$"), Parameter);
}

#[test]
fn unterminated_strings_comments_and_names_run_to_the_end() {
    for (text, last) in [
        ("RETURN 'abc", String),
        ("RETURN \"a\\\"b", String),
        ("RETURN 1 /* open", Comment),
        ("RETURN `open", Identifier),
        ("RETURN 'a\\", String),
    ] {
        assert_covers(text);
        assert_eq!(tokenize(text).last().map(|t| t.kind), Some(last), "{text}");
    }
    // Escapes do not close a string.
    assert_eq!(kinds("RETURN 'it\\'s' AS x")[1], (String, "'it\\'s'"));
    // A doubled backtick is an escaped one.
    assert_eq!(kinds("RETURN `a``b` AS x")[1], (Identifier, "`a``b`"));
}

#[test]
fn nested_brackets_and_non_ascii_text_are_covered() {
    for text in [
        "MATCH (a)-[:R]->(b {k: [1, {x: (2)}]}) RETURN a",
        "RETURN 'é漢🙂' AS a, x",
        "MATCH (n:Ünïcode {名前: 'x'}) RETURN n.名前",
        "🙂 # @ \\ \u{0} \t\r\n",
        "",
        "/*/",
        "0x1F 0o17 1e 1.x 1_000",
    ] {
        assert_covers(text);
    }
    assert_eq!(kind_of("MATCH (n:Ünïcode)", "Ünïcode"), Label);
    assert_eq!(kind_of("RETURN n.名前", "名前"), Property);
    assert_eq!(kind_of("RETURN 🙂", "🙂"), Unknown);
}

#[test]
fn numbers_stop_where_they_should() {
    assert_eq!(
        kinds("RETURN [1..3], 0x1F, 2E-3, 7.e"),
        [
            (Keyword, "RETURN"),
            (Punctuation, "["),
            (Number, "1"),
            (Punctuation, "."),
            (Punctuation, "."),
            (Number, "3"),
            (Punctuation, "]"),
            (Punctuation, ","),
            (Number, "0x1F"),
            (Punctuation, ","),
            (Number, "2E-3"),
            (Punctuation, ","),
            (Number, "7"),
            (Punctuation, "."),
            (Property, "e"),
        ]
    );
}

#[test]
fn every_prefix_of_a_statement_tokenizes() {
    let text = "MATCH (m:Message {t: 'é \\' 漢'})-[:R]->(e) /* c */ WHERE e.x = $p // end";
    for (end, _) in text.char_indices() {
        assert_covers(&text[..end]);
    }
}

#[test]
fn brackets_match_both_ways_and_skip_strings_and_comments() {
    let text = "MATCH (a {s: ')'})-[:R]->(b) // (\nRETURN [x IN [1] | (x)]";
    let tokens = tokenize(text);
    let open = text.find('(').unwrap();
    let close = text.find(")-").unwrap();
    assert_eq!(matching_bracket(&tokens, text, open), Some(close));
    assert_eq!(matching_bracket(&tokens, text, close), Some(open));
    // With the cursor just after the closing bracket.
    assert_eq!(matching_bracket(&tokens, text, close + 1), Some(open));
    let list = text.find("[x").unwrap();
    assert_eq!(
        matching_bracket(&tokens, text, list),
        Some(text.rfind(']').unwrap())
    );
    // Brackets inside a string or a comment match nothing.
    let quoted = text.find("')'").unwrap() + 1;
    assert_eq!(matching_bracket(&tokens, text, quoted), None);
    let commented = text.find("// (").unwrap() + 3;
    assert_eq!(matching_bracket(&tokens, text, commented), None);
    // Not on a bracket, and an unmatched one.
    assert_eq!(matching_bracket(&tokens, text, 2), None);
    let open_only = "RETURN (1";
    assert_eq!(matching_bracket(&tokenize(open_only), open_only, 7), None);
}

fn rejected(message: &str, span: Option<std::ops::Range<usize>>) -> SessionError {
    SessionError::Rejected {
        reason: Rejection::Invalid,
        code: Some("Neo.ClientError.Statement.SyntaxError".into()),
        message: message.into(),
        span,
    }
}

#[test]
fn a_span_gives_the_position() {
    let statement = "MATCH (n)\nRETURN 'é', x";
    let x = statement.find('x').unwrap();
    let position = error_position(statement, &rejected("undefined", Some(x..x + 1))).unwrap();
    assert_eq!(
        position,
        ErrorPosition {
            line: 2,
            column: 13,
            offset: x
        }
    );
    // A span that is not on a character boundary is ignored.
    let inside = statement.find('é').unwrap() + 1;
    assert_eq!(
        error_position(statement, &rejected("x", Some(inside..inside + 1))),
        None
    );
}

#[test]
fn a_caret_excerpt_gives_the_position() {
    // As Relate 1.6.0 writes it (tests/cypher.rs pins this).
    let statement = "MATCH (n)\nWHERE n.x = 'é' AND\nRETURN n LIMIT 1";
    let message =
        "syntax error: parse error: unexpected token \"n\"\n  RETURN n LIMIT 1\n         ^";
    let position = error_position(statement, &rejected(message, None)).unwrap();
    assert_eq!((position.line, position.column), (3, 8));
    assert_eq!(&statement[position.offset..], "n LIMIT 1");

    // Non-ASCII text before the caret: the caret counts characters.
    let statement = "RETURN 'é漢🙂' AS a, )";
    let message = format!(
        "parse error: unexpected\n  RETURN 'é漢🙂' AS a, )\n  {}^",
        " ".repeat(19)
    );
    let message = message.as_str();
    let position = error_position(statement, &rejected(message, None)).unwrap();
    assert_eq!(&statement[position.offset..], ")");
    assert_eq!(position.column, 20);
}

#[test]
fn a_cut_excerpt_is_found_inside_its_line() {
    let statement = "RETURN 1\nRETURN aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa + bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb )";
    // The caret is under `+`, the seventh character after the ellipsis.
    let message = "parse error: x\n  …aaaaa + bbbb…\n         ^";
    let position = error_position(statement, &rejected(message, None)).unwrap();
    assert_eq!(position.line, 2);
    assert!(statement[position.offset..].starts_with("+ bbbb"));
}

#[test]
fn an_ambiguous_or_missing_excerpt_gives_no_position() {
    let statement = "RETURN n\nRETURN n";
    let message = "parse error: x\n  RETURN n\n  ^";
    assert_eq!(error_position(statement, &rejected(message, None)), None);
    let message = "parse error: x\n  WITH n\n  ^";
    assert_eq!(error_position(statement, &rejected(message, None)), None);
}

#[test]
fn line_and_column_text_gives_the_position() {
    let statement = "MATCH (n)\nWHERE n.x = 'unterminated";
    let message = "parse error: unexpected token \"unterminated string\" (Error) at line 2, col 13";
    let position = error_position(statement, &rejected(message, None)).unwrap();
    assert_eq!((position.line, position.column), (2, 13));
    assert_eq!(&statement[position.offset..position.offset + 1], "'");
    // Line 0 is no position, but the end of the input is.
    let statement = "RETURN 1 +  \n";
    let message = "parse error: unexpected token \"\" (EOF) at line 0, col 0 at line 0, col 0";
    let position = error_position(statement, &rejected(message, None)).unwrap();
    assert_eq!(position.offset, "RETURN 1 +".len());
    // A column past the end of the line stays on the line.
    let position = error_position("ab\ncd", &rejected("at line 1, col 9", None)).unwrap();
    assert_eq!(position.offset, 2);
}

#[test]
fn other_errors_have_no_position() {
    assert_eq!(error_position("RETURN 1", &SessionError::Cancelled), None);
    assert_eq!(
        error_position(
            "RETURN x",
            &rejected("UndefinedVariable: variable 'x' not defined", None)
        ),
        None
    );
}

#[test]
fn positions_count_characters_and_clamp() {
    let text = "a\né漢x";
    let x = text.find('x').unwrap();
    assert_eq!(
        ErrorPosition::at_offset(text, x),
        ErrorPosition {
            line: 2,
            column: 3,
            offset: x
        }
    );
    assert_eq!(ErrorPosition::at_offset(text, 99).offset, text.len());
    assert_eq!(ErrorPosition::at_offset(text, x - 1).offset, x - 3);
}
