//! Use typed row keys and values. Dots in a label, empty properties and
//! ordering of type names cannot change the meaning of a comparison.

use super::{Column, State};
use crate::catalog::{Catalog, ConstraintEntry, Count, EntityKind, IndexEntry};
use crate::result::group_thousands;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    All,
    Labels,
    Catalog,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    pub differences: bool,
    pub section: Section,
}

impl Filter {
    pub fn includes(self, row: &Record) -> bool {
        if self.differences && !row.differs() {
            return false;
        }
        match self.section {
            Section::All => true,
            Section::Labels => matches!(row.metric, Metric::Label(_, _)),
            Section::Catalog => matches!(row.metric, Metric::Index(_) | Metric::Constraint(_)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Metric {
    Nodes,
    Relationships,
    Label(String, Option<String>),
    RelationshipType(String),
    Index(String),
    Constraint(String),
}

impl Metric {
    pub fn title(&self) -> String {
        match self {
            Self::Nodes => "Nodes".into(),
            Self::Relationships => "Relationships".into(),
            Self::Label(label, None) => format!("Label · {label}"),
            Self::Label(label, Some(prop)) => format!("{label} · {prop}"),
            Self::RelationshipType(name) => format!("Type · {name}"),
            Self::Index(name) => format!("Index · {name}"),
            Self::Constraint(name) => format!("Constraint · {name}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Difference {
    Missing,
    Extra,
    Type,
    Count,
}

impl Difference {
    pub fn word(self) -> &'static str {
        match self {
            Self::Missing => "Missing",
            Self::Extra => "Extra",
            Self::Type => "Different type",
            Self::Count => "Different count",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cell {
    pub value: String,
    pub difference: Option<Difference>,
}

pub struct Record {
    pub metric: Metric,
    pub cells: Vec<Cell>,
}

impl Record {
    pub fn differs(&self) -> bool {
        self.cells.iter().any(|c| c.difference.is_some())
    }
}

#[derive(PartialEq, Eq)]
enum Value<'a> {
    Count(Count),
    Property(Vec<&'a str>),
    Index(&'a IndexEntry),
    Constraint(&'a ConstraintEntry, Option<&'a str>),
}

fn entity(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Node => "Node",
        EntityKind::Relationship => "Relationship",
    }
}

impl Value<'_> {
    fn display(&self) -> String {
        match self {
            Self::Count(Count::Known(n)) => group_thousands(*n as usize),
            Self::Count(Count::Unknown) => "Unknown".into(),
            Self::Property(types) => types.join(" | "),
            Self::Index(i) => format!(
                "{} · {} · {} ({})",
                i.kind,
                entity(i.entity),
                i.labels_or_types.join(", "),
                i.properties.join(", ")
            ),
            Self::Constraint(c, declared) => format!(
                "{} · {} · {} ({}){}",
                c.kind,
                entity(c.entity),
                c.label_or_type,
                c.properties.join(", "),
                declared.map_or_else(String::new, |t| format!(" · {t}"))
            ),
        }
    }
}

type Values<'a> = BTreeMap<Metric, Vec<Option<Value<'a>>>>;

fn insert<'a>(
    values: &mut Values<'a>,
    catalog: &'a Catalog,
    declarations: &'a BTreeMap<String, String>,
    index: usize,
    n: usize,
) {
    let mut put = |key, value| {
        values
            .entry(key)
            .or_insert_with(|| (0..n).map(|_| None).collect())[index] = Some(value)
    };
    put(Metric::Nodes, Value::Count(catalog.nodes));
    put(Metric::Relationships, Value::Count(catalog.relationships));
    for label in &catalog.labels {
        put(
            Metric::Label(label.name.clone(), None),
            Value::Count(label.count),
        );
        for property in &label.properties {
            let mut types: Vec<_> = property.types.iter().map(String::as_str).collect();
            types.sort_unstable();
            types.dedup();
            put(
                Metric::Label(label.name.clone(), Some(property.name.clone())),
                Value::Property(types),
            );
        }
    }
    for rel in &catalog.relationship_types {
        put(
            Metric::RelationshipType(rel.name.clone()),
            Value::Count(rel.count),
        );
    }
    for index in &catalog.indexes {
        put(Metric::Index(index.name.clone()), Value::Index(index));
    }
    for c in &catalog.constraints {
        put(
            Metric::Constraint(c.name.clone()),
            Value::Constraint(c, declarations.get(&c.name).map(String::as_str)),
        );
    }
}

fn compare(a: Option<&Value<'_>>, b: Option<&Value<'_>>) -> Option<Difference> {
    match (a, b) {
        (None, None) => None,
        (Some(_), None) => Some(Difference::Missing),
        (None, Some(_)) => Some(Difference::Extra),
        (Some(a), Some(b)) if a == b => None,
        (Some(Value::Count(Count::Unknown)), _) | (_, Some(Value::Count(Count::Unknown))) => None,
        (Some(Value::Count(_)), Some(Value::Count(_))) => Some(Difference::Count),
        _ => Some(Difference::Type),
    }
}

pub(super) fn align(columns: &[Column]) -> Vec<Record> {
    let mut values = Values::new();
    let empty = BTreeMap::new();
    for (i, col) in columns.iter().enumerate() {
        if let Some(catalog) = col.catalog() {
            let declarations = match &col.state {
                State::Ready(data) => &data.1,
                _ => &empty,
            };
            insert(&mut values, catalog, declarations, i, columns.len());
        }
    }
    let reference = columns.iter().position(|c| c.state.ready());
    values
        .into_iter()
        .map(|(metric, values)| {
            let cells = values
                .iter()
                .enumerate()
                .map(|(i, value)| {
                    // An unavailable schema is not an absent label. A missing
                    // label is one difference, not a cascade of missing properties.
                    let difference = reference.and_then(|base| {
                        if !columns[i].state.ready() {
                            return None;
                        }
                        if let Metric::Label(label, Some(_)) = &metric
                            && [i, base].iter().any(|&j| {
                                columns[j]
                                    .catalog()
                                    .is_none_or(|c| c.label(label).is_none())
                            })
                        {
                            return None;
                        }
                        compare(values[base].as_ref(), value.as_ref())
                    });
                    Cell {
                        value: value.as_ref().map_or_else(|| "—".into(), Value::display),
                        difference,
                    }
                })
                .collect();
            Record { metric, cells }
        })
        .collect()
}
