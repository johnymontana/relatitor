//! What the engine says about a statement when it plans it: performance
//! hints, unknown names, deprecations. The Query workspace shows each one
//! beside the query, with its remedy (story Q3), and the Ask loop feeds them
//! back to the model (ADR-0032).

use serde::{Deserialize, Serialize};

/// How serious a notification is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Severity {
    Information,
    Warning,
}

impl Severity {
    /// The name the engine prints: `INFORMATION` or `WARNING`.
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Information => "INFORMATION",
            Severity::Warning => "WARNING",
        }
    }
}

/// What a notification is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Category {
    /// The statement may be slow.
    Performance,
    /// A label, relationship type or property key the store does not know.
    Unrecognized,
    /// A deprecated feature.
    Deprecation,
    /// A note about a schema statement.
    Schema,
    /// A planner hint that could not be followed.
    Hint,
}

impl Category {
    /// The name the engine prints, for example `PERFORMANCE`.
    pub fn as_str(self) -> &'static str {
        match self {
            Category::Performance => "PERFORMANCE",
            Category::Unrecognized => "UNRECOGNIZED",
            Category::Deprecation => "DEPRECATION",
            Category::Schema => "SCHEMA",
            Category::Hint => "HINT",
        }
    }
}

/// One notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    /// The Neo4j-style status code, for example
    /// `Neo.ClientNotification.Statement.UnknownLabelWarning`.
    pub code: String,
    /// The GQLSTATUS code, for example `01N50`.
    pub gql_status: String,
    pub severity: Severity,
    pub category: Category,
    /// A short title, for example `Unknown label`.
    pub title: String,
    /// What the engine found in this statement.
    pub description: String,
    /// How to fix it, when the engine offers a fix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remedy: Option<String>,
    /// The plan operator the notification is about, as its id in [`crate::result::Plan`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_id: Option<usize>,
}

/// The first words a remedy that is a statement starts with.
const STATEMENT_STARTS: &[&str] = &["CREATE", "DROP", "ALTER", "SHOW", "CALL", "MATCH"];

impl Notification {
    /// Whether the engine calls it a warning rather than information.
    pub fn is_warning(&self) -> bool {
        self.severity == Severity::Warning
    }

    /// The remedy, trimmed, when it is a Cypher statement the user could run
    /// (for example `CREATE INDEX ... FOR (n:Person) ON (n.name)`), and `None`
    /// when it is advice in words or there is no remedy. The app offers to
    /// copy such a statement into the editor; it never runs it.
    ///
    /// Read with the highlighting tokenizer: the first word, past spaces and
    /// comments, is one of `CREATE`, `DROP`, `ALTER`, `SHOW`, `CALL` or
    /// `MATCH`, and the text reads as Cypher, not as a sentence: no character
    /// Cypher does not use, no string left open, no two plain words in a row
    /// and no full stop at the end. When in doubt it says `None`: a statement
    /// it misses can still be copied by hand.
    pub fn remedy_statement(&self) -> Option<&str> {
        use crate::cypher::{TokenKind, tokenize};

        let remedy = self.remedy.as_deref()?.trim();
        if remedy.is_empty() || remedy.ends_with('.') {
            return None;
        }
        let tokens = tokenize(remedy);
        let first = tokens
            .iter()
            .find(|token| !matches!(token.kind, TokenKind::Whitespace | TokenKind::Comment))?;
        let word = &remedy[first.range.clone()];
        if !STATEMENT_STARTS
            .iter()
            .any(|start| start.eq_ignore_ascii_case(word))
        {
            return None;
        }
        let open_string = |token: &crate::cypher::Token| {
            token.kind == TokenKind::String && {
                let text = &remedy[token.range.clone()];
                let quote = text.chars().next();
                text.len() < 2 || text.chars().last() != quote
            }
        };
        let odd = tokens
            .iter()
            .any(|token| token.kind == TokenKind::Unknown || open_string(token));
        // Two plain words in a row, such as "the property", are a sentence.
        let words: Vec<&crate::cypher::Token> = tokens
            .iter()
            .filter(|token| !matches!(token.kind, TokenKind::Whitespace | TokenKind::Comment))
            .collect();
        let sentence = words
            .windows(2)
            .any(|pair| pair.iter().all(|token| token.kind == TokenKind::Identifier));
        (!odd && !sentence).then_some(remedy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_remedy(severity: Severity, remedy: Option<&str>) -> Notification {
        Notification {
            code: "Neo.ClientNotification.Statement.Test".into(),
            gql_status: "03N90".into(),
            severity,
            category: Category::Performance,
            title: "Test".into(),
            description: "a test".into(),
            remedy: remedy.map(str::to_owned),
            operator_id: Some(1),
        }
    }

    /// The remedy Relate 1.6.0 gives for a missing index, word for word.
    const MISSING_INDEX: &str = "CREATE INDEX relate_Person__name FOR (n:Person) ON (n.name)";

    /// The remedy Relate 1.6.0 gives for a cartesian product, word for word.
    const CARTESIAN: &str = "Give the patterns a join anchor: reuse a node variable across them, or add a pattern that relates their endpoints; otherwise run them as separate queries.";

    #[test]
    fn a_statement_remedy_is_offered_and_prose_is_not() {
        let index = with_remedy(Severity::Information, Some(MISSING_INDEX));
        assert_eq!(index.remedy_statement(), Some(MISSING_INDEX));
        let padded = with_remedy(Severity::Information, Some(&format!("  {MISSING_INDEX}\n")));
        assert_eq!(padded.remedy_statement(), Some(MISSING_INDEX));

        let cartesian = with_remedy(Severity::Information, Some(CARTESIAN));
        assert_eq!(cartesian.remedy_statement(), None);
        for prose in [
            "Check the spelling; the label exists after the first write that creates it, and no index or constraint uses the unknown name.",
            "Create an index on the property.",
            "Create an index on :Person(name) — it helps",
            "Create an index on the property",
            "Match the label's spelling",
            "",
        ] {
            let n = with_remedy(Severity::Warning, Some(prose));
            assert_eq!(n.remedy_statement(), None, "{prose:?}");
        }
        assert_eq!(
            with_remedy(Severity::Warning, None).remedy_statement(),
            None
        );
        for statement in [
            "DROP INDEX old_index",
            "SHOW INDEXES",
            "call db.labels()",
            "// first\nMATCH (n:Person) WHERE n.name = 'Ada' RETURN n",
        ] {
            let n = with_remedy(Severity::Information, Some(statement));
            assert_eq!(n.remedy_statement(), Some(statement), "{statement:?}");
        }
    }

    #[test]
    fn only_the_warning_severity_is_a_warning() {
        assert!(with_remedy(Severity::Warning, None).is_warning());
        assert!(!with_remedy(Severity::Information, None).is_warning());
    }
}
