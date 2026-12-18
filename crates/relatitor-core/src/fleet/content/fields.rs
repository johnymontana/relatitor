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

#[derive(Clone, Copy)]
pub(super) enum Requirement {
    Text,
    Value,
    Vector,
}

impl Requirement {
    fn prompt(self) -> &'static str {
        match self {
            Self::Text => "Choose a name property.",
            Self::Value => "Choose a property.",
            Self::Vector => "Choose a vector property.",
        }
    }
    fn expected(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Value => "a value",
            Self::Vector => "a vector or numeric list",
        }
    }
    fn accepts(self, entry: &PropertyEntry) -> bool {
        match self {
            Self::Text => entry.types.iter().any(|t| base_type(t) == "STRING"),
            Self::Vector => entry.types.iter().any(|t| {
                t.starts_with("VECTOR")
                    || t.starts_with("LIST<FLOAT")
                    || t.starts_with("LIST<INTEGER")
            }),
            Self::Value => true,
        }
    }
}

impl Field {
    pub(super) fn requirement(self, mode: Mode) -> Option<Requirement> {
        match (self, mode) {
            (Self::Name, _) => Some(Requirement::Text),
            (Self::Property, Mode::Vectors) => Some(Requirement::Vector),
            (Self::Property, Mode::Values) => Some(Requirement::Value),
            _ => None,
        }
    }
    pub fn accepts(self, mode: Mode, entry: &PropertyEntry) -> bool {
        self.requirement(mode).is_some_and(|r| r.accepts(entry))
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
    fn required(&self, mode: Mode) -> impl Iterator<Item = (Requirement, &String)> {
        [(Field::Name, &self.name), (Field::Property, &self.property)]
            .into_iter()
            .filter_map(move |(role, key)| Some((role.requirement(mode)?, key)))
    }

    pub(super) fn check_required(&self, mode: Mode) -> Result<(), FieldIssue> {
        if self.label.trim().is_empty() {
            return Err(FieldIssue::Invalid("Choose a label.".into()));
        }
        for (rule, key) in self.required(mode) {
            if key.trim().is_empty() {
                return Err(FieldIssue::Invalid(rule.prompt().into()));
            }
        }
        Ok(())
    }
    pub fn check(&self, mode: Mode, schema: &FieldSchema) -> Result<(), FieldIssue> {
        self.check_required(mode)?;
        let Some(fields) = schema.get(&self.label) else {
            return Err(FieldIssue::Invalid(format!(
                "Unknown label {}.",
                self.label
            )));
        };
        let mut missing = Vec::new();
        for (rule, key) in self.required(mode) {
            if let Some(entry) = fields.iter().find(|p| p.name == *key) {
                if !rule.accepts(entry) {
                    let expected = rule.expected();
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
