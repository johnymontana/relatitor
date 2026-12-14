//! Date and traversal descriptors shared by the filter compiler and lenses.

use super::profile::PropertyKind;
use crate::catalog::SchemaPattern;
use crate::cypher::quote_name;
use crate::result::{Date, DateTime, LocalDateTime, Value};

/// One relationship of a candidate path: its type, whether it is followed
/// from its start to its end (`forward`) or the other way, and the label it
/// leads to.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PathStep {
    pub rel_type: String,
    pub forward: bool,
    pub to: String,
}

impl PathStep {
    /// The directions in which a schema pattern can be followed from a label.
    pub(super) fn from_pattern(pattern: &SchemaPattern, from: &str) -> impl Iterator<Item = Self> {
        [
            (pattern.from == from).then(|| Self {
                rel_type: pattern.rel_type.clone(),
                forward: true,
                to: pattern.to.clone(),
            }),
            (pattern.to == from).then(|| Self {
                rel_type: pattern.rel_type.clone(),
                forward: false,
                to: pattern.from.clone(),
            }),
        ]
        .into_iter()
        .flatten()
    }

    /// A quoted relationship and its destination. The caller supplies a
    /// variable name from the statement, never a value from the store.
    pub(super) fn pattern_end(&self, name: &str) -> Option<String> {
        if self.to.is_empty() || self.rel_type.is_empty() {
            return None;
        }
        let rel = quote_name(&self.rel_type);
        let label = quote_name(&self.to);
        Some(if self.forward {
            format!("-[:{rel}]->({name}:{label})")
        } else {
            format!("<-[:{rel}]-({name}:{label})")
        })
    }
}

/// A date or date-time property of a label: what drives the lens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TimeProperty {
    pub label: String,
    pub property: String,
    pub kind: PropertyKind,
}

/// A brush choice survives clearing the selected dates. Its point property
/// is resolved from the Map lens only when a count is requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatePath {
    pub step: Option<PathStep>,
    pub date: TimeProperty,
}

/// A read over a brush path, including the current place predicate.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DateRead {
    pub path: DatePath,
    pub point: Option<String>,
}

/// A constraint names exactly one property, either on the filter label
/// or one directed relationship away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateTarget {
    Direct(String),
    Related { step: PathStep, property: String },
}

/// Half-open bounds. Zoned day selections use the stored calendar day,
/// while a whole-year read can compare the instants directly (#411).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DateBounds {
    Dates(Date, Date),
    Local(LocalDateTime, LocalDateTime),
    Zoned(DateTime, DateTime),
    ZonedDays(Date, Date),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateRange {
    pub target: DateTarget,
    pub bounds: DateBounds,
}

impl DateRange {
    pub fn direct(property: impl Into<String>, bounds: DateBounds) -> Self {
        Self {
            target: DateTarget::Direct(property.into()),
            bounds,
        }
    }

    pub fn property(&self) -> &str {
        match &self.target {
            DateTarget::Direct(property) | DateTarget::Related { property, .. } => property,
        }
    }

    pub fn step(&self) -> Option<&PathStep> {
        match &self.target {
            DateTarget::Direct(_) => None,
            DateTarget::Related { step, .. } => Some(step),
        }
    }

    pub fn from(&self) -> Value {
        match &self.bounds {
            DateBounds::Dates(d, _) | DateBounds::ZonedDays(d, _) => Value::Date(*d),
            DateBounds::Local(t, _) => Value::LocalDateTime(*t),
            DateBounds::Zoned(t, _) => Value::DateTime(t.clone()),
        }
    }

    pub fn to(&self) -> Value {
        match &self.bounds {
            DateBounds::Dates(_, d) | DateBounds::ZonedDays(_, d) => Value::Date(*d),
            DateBounds::Local(_, t) => Value::LocalDateTime(*t),
            DateBounds::Zoned(_, t) => Value::DateTime(t.clone()),
        }
    }

    pub(super) fn path(&self, label: &str) -> DatePath {
        let kind = match self.bounds {
            DateBounds::Dates(..) => PropertyKind::Date,
            DateBounds::Local(..) => PropertyKind::DateTime { zoned: false },
            DateBounds::Zoned(..) | DateBounds::ZonedDays(..) => {
                PropertyKind::DateTime { zoned: true }
            }
        };
        DatePath {
            step: self.step().cloned(),
            date: TimeProperty {
                label: self.step().map_or(label, |s| &s.to).to_owned(),
                property: self.property().to_owned(),
                kind,
            },
        }
    }
}
