//! Date and traversal descriptors shared by the filter compiler and lenses.

use super::path::PathStep;
use super::profile::PropertyKind;
use crate::result::{Date, DateTime, LocalDateTime, Value};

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

impl DatePath {
    /// Bind the chosen days to this exact traversal.
    pub(super) fn with_bounds(self, bounds: DateBounds) -> DateRange {
        let property = self.date.property;
        let target = match self.step {
            Some(step) => DateTarget::Related { step, property },
            None => DateTarget::Direct(property),
        };
        DateRange { target, bounds }
    }

    /// Show the place and the direction when the date is on a neighbour.
    pub fn caption(&self, from: &str) -> String {
        match &self.step {
            Some(step) => format!("{from}{}.{}", step.words(), self.date.property),
            None => self.date.name(),
        }
    }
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

impl DateBounds {
    /// The same typed endpoints are displayed on the chip and bound by the compiler.
    pub fn values(&self) -> (Value, Value) {
        match self {
            Self::Dates(a, b) | Self::ZonedDays(a, b) => (Value::Date(*a), Value::Date(*b)),
            Self::Local(a, b) => (Value::LocalDateTime(*a), Value::LocalDateTime(*b)),
            Self::Zoned(a, b) => (Value::DateTime(a.clone()), Value::DateTime(b.clone())),
        }
    }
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
        self.bounds.values().0
    }

    pub fn to(&self) -> Value {
        self.bounds.values().1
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
