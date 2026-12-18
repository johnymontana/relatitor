//! Local questions for a new Ask conversation (#722). Only cached metadata
//! belongs here, even when the database permits sharing property samples.
use crate::catalog::{Catalog, SchemaPattern};
use crate::cypher::quote_name;

pub struct Starter {
    pub question: String,
    pub schema: String,
}

/// Keep the buttons short without truncating a name into a different one.
fn short(name: &str) -> bool {
    name.chars().take(33).count() <= 32
        && !name.trim().is_empty()
        && !name.chars().any(char::is_control)
}

/// Use only observed patterns from this catalog's snapshot. A type name alone
/// does not establish a relationship between two labels.
pub fn schema_starters(catalog: &Catalog, observed: &[SchemaPattern]) -> Vec<Starter> {
    let mut starters = Vec::new();
    if catalog.label("Person").is_some()
        && catalog.label("Company").is_some()
        && catalog.relationship_type("WORKS_AT").is_some()
        && observed
            .iter()
            .any(|p| p.from == "Person" && p.rel_type == "WORKS_AT" && p.to == "Company")
    {
        starters.push(Starter {
            question: "How many people work at each company?".into(),
            schema: "Person — WORKS_AT → Company".into(),
        });
    } else if let Some(rel) = catalog.relationship_types.iter().find(|r| short(&r.name)) {
        let name = quote_name(&rel.name);
        starters.push(Starter {
            question: format!("How many {name} relationships are there?"),
            schema: format!("Relationship type {name}"),
        });
    }
    for (i, label) in catalog
        .labels
        .iter()
        .filter(|l| short(&l.name))
        .take(2)
        .enumerate()
    {
        let name = quote_name(&label.name);
        starters.push(Starter {
            question: if i == 0 {
                format!("How many nodes have the label {name}?")
            } else {
                format!("Show me up to ten nodes with the label {name}.")
            },
            schema: format!("Node label {name}"),
        });
    }
    starters
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{CatalogSource, Count, LabelEntry, RelationshipTypeEntry};

    fn catalog(labels: &[&str]) -> Catalog {
        Catalog {
            source: CatalogSource::Open,
            nodes: Count::Unknown,
            relationships: Count::Unknown,
            labels: labels
                .iter()
                .map(|s| LabelEntry {
                    name: s.to_string(),
                    count: Count::Known(1),
                    properties: vec![],
                })
                .collect(),
            relationship_types: vec![],
            indexes: vec![],
            constraints: vec![],
        }
    }

    #[test]
    fn schema_starters_use_whole_quoted_names_without_needing_links() {
        assert!(schema_starters(&catalog(&[]), &[]).is_empty());
        let c = catalog(&["", "A\nB", "Café `東京`", &"Z".repeat(100)]);
        let suggestions = schema_starters(&c, &[]);
        assert_eq!(suggestions.len(), 1);
        assert_eq!(
            suggestions[0].question,
            "How many nodes have the label `Café ``東京```?"
        );
        assert_eq!(suggestions[0].schema, "Node label `Café ``東京```");
    }

    #[test]
    fn schema_starters_require_both_labels_the_type_and_the_observed_direction() {
        let mut c = catalog(&["City", "Company", "Person"]);
        let link = [SchemaPattern::new("Person", "WORKS_AT", "Company")];
        let offers_jobs = |c: &Catalog, observed: &[SchemaPattern]| {
            schema_starters(c, observed)
                .iter()
                .any(|s| s.question.contains("work at each company"))
        };
        assert!(!offers_jobs(&c, &link));
        c.relationship_types.push(RelationshipTypeEntry {
            name: "WORKS_AT".into(),
            count: Count::Known(1),
            properties: vec![],
        });
        assert!(!offers_jobs(&c, &[]));
        assert!(!offers_jobs(
            &c,
            &[SchemaPattern::new("Company", "WORKS_AT", "Person")]
        ));
        assert!(!offers_jobs(
            &c,
            &[SchemaPattern::new("Person", "VISITS", "Company")]
        ));
        assert!(offers_jobs(&c, &link));
        assert_eq!(schema_starters(&c, &link).len(), 3);
        c.labels.pop();
        assert!(!offers_jobs(&c, &link));
    }
}
