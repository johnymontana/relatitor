//! A title search and a category filter can both plan cleanly while
//! answering different questions. Only challenge a direct substitution.
//! Never infer a list of available categories from graph values.

use crate::engine::generated::title_filters;
use crate::ontology::{Document, Neo4jType};

use super::{Draft, Rejection};

/// Runs on the generation worker, before the planner. A mismatch gets
/// the same bounded repair as a missing parameter. Never rewrite Cypher.
pub(super) fn check(draft: Draft, question: &str, context: &str) -> Result<Draft, Rejection> {
    if !draft.statement.contains("title") {
        return Ok(draft);
    }
    let words: Vec<_> = question
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .collect();
    let lower = words.join(" ").to_ascii_lowercase();
    let tokens = lower.split_whitespace().collect::<Vec<_>>();
    if explicit_search(&tokens) {
        return Ok(draft);
    }
    for (label, value) in title_filters(&draft) {
        if named_modifier(&words, &label, &value)
            && let Some(field) = category_field(context, &label)
            && !excluded(&tokens, field)
        {
            return Err(Rejection {
                statement: Some(draft.statement),
                summary: "The draft searched titles for a category name.",
                instruction: format!(
                    "The question uses a named category before the record type. Match its {field} property by equality with the spelling in the question. A title search answers a different question."
                ),
            });
        }
    }
    Ok(draft)
}

// "Show the titles of Mystery books" asks for output, while "by title"
// asks for a search. Yield to explicit search language in the latter case.
fn explicit_search(tokens: &[&str]) -> bool {
    tokens.iter().enumerate().any(|(i, token)| match *token {
        "keyword" | "keywords" | "fulltext" | "full-text" => true,
        "title" | "titles" | "headline" | "headlines" => {
            matches!(
                &tokens[..i],
                [.., "by" | "in" | "whose" | "search" | "with" | "matching"]
                    | [.., "in" | "search" | "with", "the"]
            ) || matches!(
                &tokens[i + 1..],
                [
                    "contains"
                        | "contain"
                        | "matches"
                        | "match"
                        | "includes"
                        | "include"
                        | "search"
                        | "only",
                    ..
                ]
            )
        }
        _ => false,
    })
}

fn excluded(tokens: &[&str], field: &str) -> bool {
    let plural = match field {
        "category" => "categories",
        "section" => "sections",
        "genre" => "genres",
        _ => return false,
    };
    tokens.iter().enumerate().any(|(i, word)| {
        (*word == field || *word == plural)
            && matches!(
                &tokens[..i],
                [.., "across" | "in" | "from", "all"]
                    | [.., "regardless", "of"]
                    | [.., "any" | "ignoring" | "ignore"]
            )
    })
}

fn named_modifier(words: &[&str], label: &str, value: &str) -> bool {
    let name: Vec<_> = value.split_whitespace().collect();
    let plural = format!("{label}s");
    !name.is_empty()
        && words.windows(name.len() + 1).any(|phrase| {
            let (noun, modifier) = phrase.split_last().unwrap();
            (noun.eq_ignore_ascii_case(label) || noun.eq_ignore_ascii_case(&plural))
                && modifier[0].starts_with(char::is_uppercase)
                && modifier
                    .iter()
                    .zip(&name)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
        })
}

/// Inspect only complete metadata records already visible in the prompt.
/// Sample values and previous rows have different record shapes.
fn category_field(context: &str, label: &str) -> Option<&'static str> {
    const FIELDS: [&str; 3] = ["category", "section", "genre"];
    let mut matches = Vec::new();
    for line in context.lines() {
        let record: serde_json::Value = serde_json::from_str(line).ok()?;
        if let Some(yaml) = record["ontology"].as_str() {
            if record["partial"] == true {
                return None;
            }
            let doc = Document::parse(yaml).ok()?;
            for (id, node) in &doc.model().nodes {
                if node.labels.identifier.as_ref().unwrap_or(id) != label {
                    continue;
                }
                for (key, property) in &node.properties {
                    if property.r#type == Neo4jType::String
                        && let Some(field) = FIELDS
                            .iter()
                            .find(|&&f| property.name.as_ref().unwrap_or(key) == f)
                    {
                        matches.push(*field);
                    }
                }
            }
        } else if record["label"] == label && record["properties"].is_object() {
            for field in FIELDS {
                if let Some(types) = record["properties"][field].as_array()
                    && !types.is_empty()
                    && types
                        .iter()
                        .all(|t| t.as_str().map(crate::catalog::base_type) == Some("STRING"))
                {
                    matches.push(field);
                }
            }
        }
    }
    match matches.as_slice() {
        [only] => Some(only),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{result::Value, session::Params};

    #[test]
    fn only_a_matching_named_modifier_with_a_clear_field_needs_repair() {
        let book =
            r#"{"label":"Book","properties":{"genre":["STRING NOT NULL"],"title":["STRING"]}}"#;
        let check_book = |question: &str, schema: &str| {
            let draft = Draft {
                statement: "MATCH (b:Book) WHERE b.title CONTAINS $term RETURN b".into(),
                params: Params::from([("term".into(), Value::String("science fiction".into()))]),
            };
            check(draft, question, schema)
        };
        let question = "Show Science Fiction books.";
        assert!(check_book(question, book).is_err());
        for other in [
            "Show books about science fiction.",
            "Show Science Fiction books by title.",
            "Show Science Fiction books regardless of genre.",
            "Show Science Fiction books across all genres.",
            "Show Science Fiction articles.",
            "List Mystery books.",
        ] {
            assert!(check_book(other, book).is_ok());
        }
        for other in [
            r#"{"label":"Book","properties":{"title":["STRING"]}}"#,
            r#"{"label":"Other","properties":{"category":["STRING"]}}"#,
            r#"{"label":"Book","properties":{"category":["STRING"],"genre":["STRING"]}}"#,
            r#"{"label":"Book","properties":{"genre":["STRING","INTEGER"]}}"#,
            r#"{"label":"Book","sample":{"genre":"Science Fiction"}}"#,
            r#"{"ontology":"nodes: {}","partial":true}"#,
        ] {
            assert!(check_book(question, other).is_ok());
        }
    }
}
