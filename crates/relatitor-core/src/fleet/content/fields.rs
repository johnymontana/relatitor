//! The same field rules apply in the review form and inside each fresh snapshot.

use super::Mode;
use crate::catalog::{PropertyEntry, base_type, base_types};
use std::collections::BTreeMap;

pub type FieldSchema = BTreeMap<String, Vec<PropertyEntry>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Label,
    Name,
    Property,
}

impl Field {
    /// Suggest only properties usable in this role. Keep mixed observations
    /// when at least one observed type can contribute.
    pub fn accepts(self, mode: Mode, entry: &PropertyEntry) -> bool {
        match self {
            Self::Label => false,
            Self::Name => entry.types.iter().any(|t| base_type(t) == "STRING"),
            Self::Property if mode == Mode::Vectors => entry.types.iter().any(|t| {
                t.starts_with("VECTOR")
                    || t.starts_with("LIST<FLOAT")
                    || t.starts_with("LIST<INTEGER")
            }),
            Self::Property => mode == Mode::Values,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Mapping {
    pub label: String,
    pub name: String,
    pub property: String,
    /// Exact sparse keys accepted in this row. A different key disappearing
    /// between review and the comparison still requires a new decision.
    pub unobserved: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FieldIssue {
    Invalid(String),
    Unobserved { label: String, keys: Vec<String> },
}

impl FieldIssue {
    pub fn message(&self) -> String {
        match self {
            Self::Invalid(message) => message.clone(),
            Self::Unobserved { label, keys } => {
                format!(
                    "Unobserved on {label} · {}. Missing values are NULL.",
                    keys.join(", ")
                )
            }
        }
    }
}

impl Mapping {
    pub fn check(&self, mode: Mode, schema: &FieldSchema) -> Result<(), FieldIssue> {
        if self.label.trim().is_empty() {
            return Err(FieldIssue::Invalid("Choose a label.".into()));
        }
        let Some(fields) = schema.get(&self.label) else {
            return Err(FieldIssue::Invalid(format!(
                "Unknown label {}.",
                self.label
            )));
        };
        let mut missing = Vec::new();
        for (role, key) in [(Field::Name, &self.name), (Field::Property, &self.property)] {
            if role == Field::Property && !mode.needs_property() {
                continue;
            }
            if key.trim().is_empty() {
                return Err(FieldIssue::Invalid(
                    match role {
                        Field::Name => "Choose a name property.",
                        _ if mode == Mode::Vectors => "Choose a vector property.",
                        _ => "Choose a property.",
                    }
                    .into(),
                ));
            }
            if let Some(entry) = fields.iter().find(|p| p.name == *key) {
                if !role.accepts(mode, entry) {
                    let expected = if role == Field::Name {
                        "text"
                    } else {
                        "a vector or numeric list"
                    };
                    let types = base_types(&entry.types).join(", ");
                    return Err(FieldIssue::Invalid(format!(
                        "{}.{key} needs {expected}. Observed {types}.",
                        self.label
                    )));
                }
            } else if !self.unobserved.contains(key) && !missing.contains(key) {
                missing.push(key.clone());
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(FieldIssue::Unobserved {
                label: self.label.clone(),
                keys: missing,
            })
        }
    }
}

#[test]
fn comparison_fields_match_role_and_only_allow_the_reviewed_sparse_key() {
    let entry = |name: &str, kind: &str| PropertyEntry {
        name: name.into(),
        types: vec![kind.into()],
        mandatory: Some(false),
    };
    let mut schema = FieldSchema::from([
        (
            "Statement".into(),
            vec![
                entry("id", "STRING NOT NULL"),
                entry("embedding", "VECTOR<FLOAT32>(4)"),
            ],
        ),
        (
            "Decision".into(),
            vec![entry("id", "STRING"), entry("score", "INTEGER")],
        ),
    ]);
    let mut m = Mapping {
        label: "Statement".into(),
        name: "id".into(),
        property: "embedding".into(),
        ..Default::default()
    };
    m.check(Mode::Vectors, &schema).unwrap();
    m.label = "Decision".into();
    assert!(matches!(
        m.check(Mode::Vectors, &schema),
        Err(FieldIssue::Unobserved { .. })
    ));
    m.unobserved.push("embedding".into());
    m.check(Mode::Values, &schema).unwrap();
    m.property = "embdding".into();
    assert!(m.check(Mode::Values, &schema).is_err());
    m.property = "score".into();
    assert!(matches!(
        m.check(Mode::Vectors, &schema),
        Err(FieldIssue::Invalid(_))
    ));
    m.check(Mode::Values, &schema).unwrap();
    m.property = " ".into();
    assert!(matches!(
        m.check(Mode::Values, &schema),
        Err(FieldIssue::Invalid(_))
    ));
    m.check(Mode::Names, &schema).unwrap();
    m.property = "embedding".into();
    schema.get_mut("Decision").unwrap().remove(0);
    assert!(
        matches!(m.check(Mode::Values, &schema), Err(FieldIssue::Unobserved { keys, .. }) if keys == ["id"])
    );
    m.label = "Unknown".into();
    assert!(matches!(
        m.check(Mode::Names, &schema),
        Err(FieldIssue::Invalid(_))
    ));
}
