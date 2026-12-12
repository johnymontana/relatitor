//! Names written into a statement's text.
//!
//! A value always goes in as a parameter. A label, a relationship type or a
//! property key cannot be a parameter in Cypher, so when the core has to put
//! one into a statement it quotes it here, and nowhere else. UI code never
//! quotes a name: it asks the core for the statement.

/// A label, relationship type or property key as a quoted Cypher name: in
/// backticks, with each backtick inside it doubled. Any name is safe this
/// way, including one with spaces, punctuation, backticks or letters outside
/// ASCII.
///
/// ```
/// use relatitor_core::cypher::quote_name;
///
/// assert_eq!(quote_name("Person"), "`Person`");
/// assert_eq!(quote_name("My Label"), "`My Label`");
/// assert_eq!(quote_name("Tick`s"), "`Tick``s`");
/// ```
pub fn quote_name(name: &str) -> String {
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push('`');
    for c in name.chars() {
        if c == '`' {
            quoted.push('`');
        }
        quoted.push(c);
    }
    quoted.push('`');
    quoted
}

#[cfg(test)]
mod tests {
    use super::quote_name;
    use crate::cypher::{TokenKind, tokenize};

    #[test]
    fn names_are_quoted_in_backticks() {
        assert_eq!(quote_name("Person"), "`Person`");
        assert_eq!(quote_name("My Label"), "`My Label`");
        assert_eq!(quote_name("Città"), "`Città`");
        assert_eq!(quote_name("名前"), "`名前`");
        assert_eq!(quote_name("Tick`s"), "`Tick``s`");
        assert_eq!(quote_name("``"), "``````");
        assert_eq!(quote_name(""), "``");
    }

    /// The quoted name is one token to the tokenizer, which treats a doubled
    /// backtick as part of the name, so nothing after it leaks into the
    /// statement.
    #[test]
    fn a_quoted_name_is_one_label_token() {
        for name in [
            "Person",
            "My Label",
            "Città",
            "Tick`s",
            "a`) DETACH DELETE (n",
            "`",
        ] {
            let quoted = quote_name(name);
            let statement = format!("MATCH (n:{quoted}) RETURN n");
            let label_at = "MATCH (n:".len();
            let tokens = tokenize(&statement);
            let label = tokens
                .iter()
                .find(|token| token.range.start == label_at)
                .unwrap_or_else(|| panic!("no token at the label for {name:?}"));
            assert_eq!(label.kind, TokenKind::Label, "{name:?}");
            assert_eq!(&statement[label.range.clone()], quoted, "{name:?}");
            let inner = &quoted[1..quoted.len() - 1];
            assert_eq!(inner.replace("``", "`"), name, "round trip of {name:?}");
        }
    }
}
