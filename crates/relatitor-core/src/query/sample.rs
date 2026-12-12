//! What the Query sidebar puts into the editor (issue #34): a bounded sample
//! for a label or a relationship type, and a label, type or property key as
//! text to insert at the cursor.
//!
//! A label or type cannot be a parameter in Cypher, so it is written into the
//! statement here, through [`quote_name`], and nowhere in UI code. The limit
//! is [`SAMPLE_LIMIT`], a constant the core writes, never a value the user
//! typed. Inserted names follow the completion rule ([`written_name`]): as
//! they are when that is safe, else in backticks.

use crate::cypher::{quote_name, written_name};

/// How many rows a sample asks for. The owner confirmed 25 on 2026-12-12 (issue #156).
pub const SAMPLE_LIMIT: usize = 25;

/// A sample of the nodes with `label`:
/// ``MATCH (n:`Person`) RETURN n LIMIT 25``.
pub fn label_sample(label: &str) -> String {
    format!(
        "MATCH (n:{}) RETURN n LIMIT {SAMPLE_LIMIT}",
        quote_name(label)
    )
}

/// A sample of the relationships of type `rel_type`, with their ends:
/// ``MATCH (a)-[r:`KNOWS`]->(b) RETURN a, r, b LIMIT 25``.
pub fn relationship_type_sample(rel_type: &str) -> String {
    format!(
        "MATCH (a)-[r:{}]->(b) RETURN a, r, b LIMIT {SAMPLE_LIMIT}",
        quote_name(rel_type)
    )
}

/// A label as it is inserted at the cursor: `:Person`, or ``:`My Label` ``.
pub fn label_insert_text(label: &str) -> String {
    format!(":{}", written_name(label))
}

/// A relationship type as it is inserted at the cursor: `:KNOWS`.
pub fn relationship_type_insert_text(rel_type: &str) -> String {
    format!(":{}", written_name(rel_type))
}

/// A property key as it is inserted at the cursor: `name`, or
/// ``` `first name` ```.
pub fn property_insert_text(name: &str) -> String {
    written_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cypher::{TokenKind, tokenize};

    /// The kinds of the tokens of `text` that are not spaces.
    fn kinds(text: &str) -> Vec<TokenKind> {
        tokenize(text)
            .into_iter()
            .map(|t| t.kind)
            .filter(|k| *k != TokenKind::Whitespace)
            .collect()
    }

    #[test]
    fn samples_quote_the_name_and_bound_the_rows() {
        assert_eq!(
            label_sample("Person"),
            "MATCH (n:`Person`) RETURN n LIMIT 25"
        );
        assert_eq!(
            label_sample("My Label"),
            "MATCH (n:`My Label`) RETURN n LIMIT 25"
        );
        assert_eq!(
            label_sample("Tick`s"),
            "MATCH (n:`Tick``s`) RETURN n LIMIT 25"
        );
        assert_eq!(label_sample("Match"), "MATCH (n:`Match`) RETURN n LIMIT 25");
        assert_eq!(label_sample("Città"), "MATCH (n:`Città`) RETURN n LIMIT 25");
        assert_eq!(
            relationship_type_sample("KNOWS"),
            "MATCH (a)-[r:`KNOWS`]->(b) RETURN a, r, b LIMIT 25"
        );
        assert_eq!(
            relationship_type_sample("a`b c"),
            "MATCH (a)-[r:`a``b c`]->(b) RETURN a, r, b LIMIT 25"
        );
    }

    /// A hostile name stays one label token: nothing after it leaks into the
    /// statement.
    #[test]
    fn a_hostile_name_stays_one_token() {
        let hostile = "a`) DETACH DELETE (n";
        let tokens = kinds(&label_sample(hostile));
        let labels = tokens.iter().filter(|k| **k == TokenKind::Label).count();
        assert_eq!(labels, 1);
        assert_eq!(
            kinds(&label_sample(hostile)),
            kinds(&label_sample("Person")),
            "the same shape of statement"
        );
        assert_eq!(
            kinds(&relationship_type_sample(hostile)),
            kinds(&relationship_type_sample("KNOWS"))
        );
    }

    #[test]
    fn inserts_follow_the_completion_rule() {
        assert_eq!(label_insert_text("Person"), ":Person");
        assert_eq!(label_insert_text("My Label"), ":`My Label`");
        assert_eq!(label_insert_text("Match"), ":`Match`");
        assert_eq!(label_insert_text("Tick`s"), ":`Tick``s`");
        assert_eq!(label_insert_text("名前"), ":名前");
        assert_eq!(relationship_type_insert_text("KNOWS"), ":KNOWS");
        assert_eq!(relationship_type_insert_text("WORKS AT"), ":`WORKS AT`");
        assert_eq!(property_insert_text("name"), "name");
        assert_eq!(property_insert_text("first name"), "`first name`");
        assert_eq!(property_insert_text("where"), "`where`");
        assert_eq!(property_insert_text("_id2"), "_id2");
        assert_eq!(property_insert_text("2nd"), "`2nd`");
    }
}
