//! Provenance of a composed graph (docs/design/graph-composition). Every
//! node and relationship that composing writes carries `rt_sources` (store
//! letters) and `rt_status` ([`Status`]). A property whose values differ is
//! left out and `rt_conflicts` holds a JSON object of each value by store,
//! for example `{"status":{"A":"approved","C":"superseded"}}`: Relate stores
//! no maps as property values.
//!
//! This module owns those names, their meanings and the reader
//! ([`provenance`]); composing (the Fleet's compose module) writes them, and the graph,
//! the inspector and Ask read them from here.

use std::fmt;

use serde_json::json;

use crate::result::{Map, Value};

/// Property names the composed graph reserves. A source that already uses
/// one is not composed.
pub const RESERVED: [&str; 3] = [SOURCES, STATUS, CONFLICTS];
pub const SOURCES: &str = "rt_sources";
pub const STATUS: &str = "rt_status";
pub const CONFLICTS: &str = "rt_conflicts";

/// What each reserved property means, for a model reading the schema.
pub const RESERVED_MEANINGS: [(&str, &str); 3] = [
    (
        SOURCES,
        "letters of stores holding the element. A store can omit a field. Never attribute a field value to every listed store. Return the element for inspection when field support is unknown",
    ),
    (
        STATUS,
        "agreed (enough stores hold the record, even when only one supplies a field), added (one source or below quorum) or contradicted (sources disagree)",
    ),
    (
        CONFLICTS,
        "JSON text of the differing values by source letter; the conflicting property itself is left out",
    ),
];

/// A composed element's `rt_status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// Enough stores hold it.
    Agreed,
    /// Held by one store or fewer than the required quorum.
    Added,
    /// The stores disagree about it.
    Contradicted,
}

impl Status {
    pub const ALL: [Status; 3] = [Status::Agreed, Status::Added, Status::Contradicted];

    /// The status an `rt_status` value names.
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.word() == value)
    }

    /// The stored value, which is also the word the legend shows.
    pub fn word(self) -> &'static str {
        match self {
            Self::Agreed => "agreed",
            Self::Added => "added",
            Self::Contradicted => "contradicted",
        }
    }
}

/// Whether a database is composed: some node or relationship property of
/// its schema or catalog is named one of [`RESERVED`].
pub fn is_composed<'a>(property_names: impl IntoIterator<Item = &'a str>) -> bool {
    property_names.into_iter().any(|n| RESERVED.contains(&n))
}

/// The note Ask's context adds for a composed database: what each reserved
/// property means. None when `property_names` are not a composed schema's.
pub fn context_note<'a>(
    property_names: impl IntoIterator<Item = &'a str>,
) -> Option<serde_json::Value> {
    is_composed(property_names).then(|| json!({ "composed": RESERVED_MEANINGS }))
}

/// Each conflicting property's value by store letter, as `rt_conflicts`
/// holds them.
pub type Conflicts = Vec<(String, Vec<(String, String)>)>;

/// Where a composed element came from: its store letters, its status and
/// each conflicting property's value by store letter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provenance {
    pub sources: Vec<String>,
    /// None when the element has no `rt_status`.
    pub status: Option<Status>,
    pub conflicts: Conflicts,
}

/// Why an element's provenance cannot be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProvenanceError {
    /// `rt_sources` is not a list of store letters.
    Sources,
    /// `rt_status` is not one of the [`Status`] words: the value as text.
    Status(String),
    /// `rt_conflicts` is not a JSON object of values by store letter.
    Conflicts,
}

impl fmt::Display for ProvenanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sources => write!(f, "{SOURCES} is not a list of store letters"),
            Self::Status(value) => write!(f, "{STATUS} {value} is not a known status"),
            Self::Conflicts => write!(f, "{CONFLICTS} is not a JSON object of values by store"),
        }
    }
}

/// The provenance in a composed element's properties: None when it has no
/// `rt_sources`, an error when any reserved property is malformed.
pub fn provenance(props: &Map) -> Option<Result<Provenance, ProvenanceError>> {
    let letters = props.get(SOURCES)?;
    Some(read(letters, props))
}

/// Whether store `letter` contributed the element with `props`. An element
/// whose provenance is missing or cannot be read counts as contributed, so
/// a canvas showing one store's contribution keeps it in view.
pub fn contributed_by(props: &Map, letter: &str) -> bool {
    provenance(props).is_none_or(|p| p.map_or(true, |p| p.sources.iter().any(|s| s == letter)))
}

fn read(letters: &Value, props: &Map) -> Result<Provenance, ProvenanceError> {
    let Value::List(letters) = letters else {
        return Err(ProvenanceError::Sources);
    };
    let sources = letters
        .iter()
        .map(|v| match v {
            Value::String(s) => Ok(s.clone()),
            _ => Err(ProvenanceError::Sources),
        })
        .collect::<Result<_, _>>()?;
    let status = props.get(STATUS).map(status_of).transpose()?;
    let conflicts = match props.get(CONFLICTS) {
        None => Vec::new(),
        Some(Value::String(json)) => conflicts(json).ok_or(ProvenanceError::Conflicts)?,
        Some(_) => return Err(ProvenanceError::Conflicts),
    };
    Ok(Provenance {
        sources,
        status,
        conflicts,
    })
}

/// The [`Status`] an `rt_status` value names, or the value as text.
pub fn status_of(value: &Value) -> Result<Status, ProvenanceError> {
    match value {
        Value::String(text) => Status::parse(text),
        _ => None,
    }
    .ok_or_else(|| ProvenanceError::Status(crate::result::table::cell_text(value)))
}

fn conflicts(json: &str) -> Option<Conflicts> {
    let object: serde_json::Map<String, serde_json::Value> = serde_json::from_str(json).ok()?;
    object
        .into_iter()
        .map(|(property, values)| {
            let values = values
                .as_object()?
                .iter()
                .map(|(letter, value)| {
                    let value = value
                        .as_str()
                        .map_or_else(|| value.to_string(), str::to_owned);
                    (letter.clone(), value)
                })
                .collect();
            Some((property, values))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(entries: &[(&str, Value)]) -> Map {
        entries
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    fn text(s: &str) -> Value {
        Value::String(s.into())
    }

    fn letters(of: &[&str]) -> Value {
        Value::List(of.iter().map(|s| text(s)).collect())
    }

    #[test]
    fn reads_sources_status_and_conflicts() {
        let found = provenance(&props(&[
            (SOURCES, letters(&["A", "C"])),
            (STATUS, text("contradicted")),
            (CONFLICTS, text(r#"{"status":{"A":"approved","C":2}}"#)),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!(found.sources, ["A", "C"]);
        assert_eq!(found.status, Some(Status::Contradicted));
        assert_eq!(
            found.conflicts,
            [(
                "status".to_owned(),
                vec![
                    ("A".to_owned(), "approved".to_owned()),
                    ("C".to_owned(), "2".to_owned())
                ]
            )]
        );
        assert_eq!(provenance(&props(&[("name", text("a"))])), None);
    }

    #[test]
    fn a_malformed_sources_entry_is_an_error() {
        let found = provenance(&props(&[
            (SOURCES, Value::List(vec![text("A"), Value::Integer(2)])),
            (STATUS, text("agreed")),
        ]));
        assert_eq!(found, Some(Err(ProvenanceError::Sources)));
        let found = provenance(&props(&[(SOURCES, text("AB"))]));
        assert_eq!(found, Some(Err(ProvenanceError::Sources)));
    }

    #[test]
    fn malformed_conflicts_json_is_an_error() {
        for bad in [
            text("{not json"),
            text(r#"["status"]"#),
            text(r#"{"status":"approved"}"#),
            Value::Integer(1),
        ] {
            let found = provenance(&props(&[
                (SOURCES, letters(&["A"])),
                (CONFLICTS, bad.clone()),
            ]));
            assert_eq!(found, Some(Err(ProvenanceError::Conflicts)), "{bad:?}");
        }
    }

    #[test]
    fn an_unknown_status_is_an_error_that_names_it() {
        let found = provenance(&props(&[
            (SOURCES, letters(&["A"])),
            (STATUS, text("disputed")),
        ]));
        let Some(Err(error)) = found else {
            panic!("an unknown status is reported");
        };
        assert_eq!(error, ProvenanceError::Status("disputed".into()));
        assert!(error.to_string().contains("disputed"));
        assert!(status_of(&Value::Integer(3)).is_err());
    }

    #[test]
    fn status_words_round_trip() {
        let words: Vec<&str> = Status::ALL.iter().map(|s| s.word()).collect();
        assert_eq!(words, ["agreed", "added", "contradicted"]);
        for status in Status::ALL {
            assert_eq!(Status::parse(status.word()), Some(status));
        }
        assert_eq!(Status::parse("other"), None);
    }

    #[test]
    fn the_context_note_is_for_composed_property_names_only() {
        let note = context_note(["name", STATUS]).expect("a composed note");
        let text = note.to_string();
        assert!(text.contains("below quorum"));
        for name in RESERVED {
            assert!(text.contains(name), "{name} missing from {text}");
        }
        assert_eq!(context_note(["name", "status"]), None);
    }
}
