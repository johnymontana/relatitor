//! The conditions the filter bar's Add control builds (issue #396,
//! ADR-0020): a text match and a property equal to a value, on the shared
//! filter's label. The date range comes from the date picker
//! ([`super::calendar`]) and the area from the Map lens's Box and Circle
//! tools ([`super::area`]); this adds nothing for them.
//!
//! - [`condition_properties`] lists the label's properties a condition can
//!   name, from the catalog's declared types and the type profile: text for
//!   the text match, and the kind the typed value is read as for the
//!   equality.
//! - [`text_condition`] makes the text match. Provisional (issue #396): when
//!   a fulltext index on the label covers the property, the match uses that
//!   index, as the palette's pinned search does; otherwise it keeps the nodes
//!   whose property contains the text, ignoring case.
//! - [`equals_condition`] reads the typed value as the property's kind, with
//!   the Params panel's parser ([`parse_param`]).
//! - [`equals_choices_statement`] counts the property's commonest values
//!   over the filter without its own equality, at most [`EQUALS_CHOICES`] of
//!   them, for the value picker. The cap is how many the picker lists, not a
//!   protection; the statement timeout bounds the work (ADR-0048).
//! - [`add_text`] and [`add_equals`] put a condition on the frame's filter.
//!   The filter holds one condition of each kind: a second replaces the
//!   first.
//!
//! The app builds no Cypher: every statement comes from
//! [`compile`](super::filter::compile), with every value a parameter.

use std::fmt;

use super::TypeProfile;
use super::filter::{CompiledFilter, Filter, FilterError, Output, PropertyEquals, TextMatch};
use super::frame::ExploreFrame;
use super::profile::PropertyKind;
use crate::catalog::{Catalog, Owner, base_types};
use crate::query::{ParamError, ParamKind, parse_param};
use crate::result::Value;

/// How many of a property's commonest values the value picker lists.
pub const EQUALS_CHOICES: usize = 20;

/// One property of a label that a condition can name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionProperty {
    pub name: String,
    /// The kind a typed value is read as, from the declared type.
    pub kind: ParamKind,
    /// Whether a text match can search it: it holds strings.
    pub text: bool,
    /// Whether an equality can name it: not long text, which nobody types
    /// whole.
    pub equals: bool,
}

/// The properties of `label` a condition can name, in the catalog's order:
/// those whose one declared type is `STRING`, `INTEGER`, `FLOAT`, `BOOLEAN`,
/// `DATE`, `ZONED DATETIME` or `LOCAL DATETIME`. A property seen with more
/// than one type, points, vectors, lists and the other types are left out.
/// Strings can be searched as text; long text, as the type profile names
/// it, cannot be matched for equality.
pub fn condition_properties(
    catalog: &Catalog,
    profile: Option<&TypeProfile>,
    label: &str,
) -> Vec<ConditionProperty> {
    let Some(entry) = catalog.label(label) else {
        return Vec::new();
    };
    let owner = Owner::Label(label.to_owned());
    entry
        .properties
        .iter()
        .filter_map(|property| {
            let bases = base_types(&property.types);
            let [base] = bases.as_slice() else {
                return None;
            };
            let kind = match *base {
                "STRING" => ParamKind::String,
                "INTEGER" => ParamKind::Integer,
                "FLOAT" => ParamKind::Float,
                "BOOLEAN" => ParamKind::Boolean,
                "DATE" => ParamKind::Date,
                "ZONED DATETIME" | "LOCAL DATETIME" => ParamKind::Datetime,
                _ => return None,
            };
            let long_text = profile
                .and_then(|p| p.of(&owner, &property.name))
                .is_some_and(|t| t.kind == PropertyKind::LongText);
            Some(ConditionProperty {
                name: property.name.clone(),
                kind,
                text: kind == ParamKind::String,
                equals: !long_text,
            })
        })
        .collect()
}

/// Why a condition was not added, in words the filter bar shows under its
/// field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionError {
    /// The filter has no label yet.
    NoLabel,
    /// No property is chosen.
    NoProperty,
    /// The property is not one the condition can name on this label.
    UnknownProperty(String),
    /// The text to match is empty.
    NoText,
    /// The value is empty.
    NoValue,
    /// The value does not read as the property's kind.
    Value(ParamError),
}

impl fmt::Display for ConditionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLabel => f.write_str("Choose a label first."),
            Self::NoProperty => f.write_str("Choose a property."),
            Self::UnknownProperty(name) => write!(f, "{name} cannot be used here."),
            Self::NoText => f.write_str("Type the text to match."),
            Self::NoValue => f.write_str("Type a value to match."),
            Self::Value(err) => write!(f, "The value {err}."),
        }
    }
}

impl std::error::Error for ConditionError {}

/// The text match on `label`'s `property` for `text`: through a fulltext
/// index on the label that covers the property when the catalog has one,
/// else `CONTAINS`, ignoring case (provisional, issue #396).
pub fn text_condition(
    catalog: &Catalog,
    label: &str,
    property: &str,
    text: &str,
) -> Result<TextMatch, ConditionError> {
    if property.is_empty() {
        return Err(ConditionError::NoProperty);
    }
    if text.trim().is_empty() {
        return Err(ConditionError::NoText);
    }
    Ok(TextMatch {
        text: text.to_owned(),
        property: Some(property.to_owned()),
        index: super::filter::fulltext_index_for(catalog, label, Some(property)),
    })
}

/// The equality of `property` with `text` read as its kind. An empty value
/// and a null are refused: nothing equals null.
pub fn equals_condition(
    property: &ConditionProperty,
    text: &str,
) -> Result<PropertyEquals, ConditionError> {
    if property.name.is_empty() {
        return Err(ConditionError::NoProperty);
    }
    if text.trim().is_empty() {
        return Err(ConditionError::NoValue);
    }
    let value = parse_param(property.kind, text).map_err(ConditionError::Value)?;
    equals_value(property, value)
}

/// The equality of `property` with `value`, as the value picker gives it.
/// A null is refused.
pub fn equals_value(
    property: &ConditionProperty,
    value: Value,
) -> Result<PropertyEquals, ConditionError> {
    if value == Value::Null {
        return Err(ConditionError::NoValue);
    }
    Ok(PropertyEquals {
        property: property.name.clone(),
        value,
    })
}

/// The statement that counts `property`'s commonest values over `filter`
/// without its own equality, most first, at most [`EQUALS_CHOICES`] of them,
/// in columns `value` and `count`. Its rows read with
/// [`summary_rows`](super::calendar::summary_rows).
pub fn equals_choices_statement(
    filter: &Filter,
    property: &str,
) -> Result<CompiledFilter, FilterError> {
    let mut filter = filter.clone();
    filter.equals = None;
    super::filter::compile(
        &filter,
        &Output::CountsByProperty {
            property: property.to_owned(),
            limit: EQUALS_CHOICES,
        },
    )
}

/// Puts the text match on the frame's filter, replacing one already there.
/// Refused while no label is chosen.
pub fn add_text(frame: &mut ExploreFrame, text: TextMatch) -> Result<(), ConditionError> {
    let filter = frame.filter.as_mut().ok_or(ConditionError::NoLabel)?;
    filter.text = Some(text);
    Ok(())
}

/// Puts the equality on the frame's filter, replacing one already there.
/// Refused while no label is chosen.
pub fn add_equals(frame: &mut ExploreFrame, equals: PropertyEquals) -> Result<(), ConditionError> {
    let filter = frame.filter.as_mut().ok_or(ConditionError::NoLabel)?;
    filter.equals = Some(equals);
    Ok(())
}

#[cfg(test)]
#[path = "conditions_tests.rs"]
mod tests;
