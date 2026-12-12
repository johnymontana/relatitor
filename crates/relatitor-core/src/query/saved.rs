//! Saved statements for one database (issue #34): a name, the statement and
//! its parameter values, each value with its type.
//!
//! They live in the database's preferences
//! ([`DatabasePreferences::saved_queries`](crate::settings::DatabasePreferences::saved_queries)),
//! which the settings store keeps (ADR-0051). This module is the list's rules:
//! a name is not empty, not too long and not taken (case ignored); saving,
//! renaming and deleting; and the conversion between the Params panel's
//! values and what is saved.
//!
//! Parameter values are saved as they are, since a saved statement is meant to
//! run again with them. A value can be a secret: the sidebar says so beside
//! the name field.

use std::fmt;

use crate::session::Params;
use crate::settings::{SavedParameter, SavedQuery};

/// The longest name, in characters.
pub const MAX_SAVED_NAME: usize = 80;

/// The name given to a statement with no text.
pub const UNTITLED: &str = "Untitled";

/// Why a name was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SavedNameError {
    /// Nothing but spaces.
    Empty,
    /// Longer than [`MAX_SAVED_NAME`] characters.
    TooLong,
    /// Another saved statement of this database has it, case ignored.
    Taken,
}

impl fmt::Display for SavedNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("Give it a name."),
            Self::TooLong => write!(f, "A name can be at most {MAX_SAVED_NAME} characters."),
            Self::Taken => f.write_str("A saved statement already has this name."),
        }
    }
}

impl std::error::Error for SavedNameError {}

/// `name`, trimmed, if `existing` can take it. `except` is the position of
/// the entry being renamed, whose own name does not count as taken.
pub fn check_name(
    existing: &[SavedQuery],
    name: &str,
    except: Option<usize>,
) -> Result<String, SavedNameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(SavedNameError::Empty);
    }
    if name.chars().count() > MAX_SAVED_NAME {
        return Err(SavedNameError::TooLong);
    }
    let lower = name.to_lowercase();
    let taken = existing
        .iter()
        .enumerate()
        .any(|(at, saved)| Some(at) != except && saved.name.trim().to_lowercase() == lower);
    if taken {
        return Err(SavedNameError::Taken);
    }
    Ok(name.to_owned())
}

/// The parameters a saved statement runs with, to load into the Params
/// panel: each name with its value, typed as it was saved.
pub fn params_of(query: &SavedQuery) -> Params {
    query
        .parameters
        .iter()
        .map(|saved| (saved.name.clone(), saved.value.clone()))
        .collect()
}

/// `params` as they are saved, in name order.
pub fn saved_parameters(params: &Params) -> Vec<SavedParameter> {
    params
        .iter()
        .map(|(name, value)| SavedParameter {
            name: name.clone(),
            value: value.clone(),
        })
        .collect()
}

/// The name a new saved statement is offered: its first line that is not
/// blank, trimmed, cut to [`MAX_SAVED_NAME`] characters with `…`, or
/// [`UNTITLED`].
pub fn default_name(statement: &str) -> String {
    let Some(line) = statement.lines().map(str::trim).find(|l| !l.is_empty()) else {
        return UNTITLED.to_owned();
    };
    if line.chars().count() <= MAX_SAVED_NAME {
        return line.to_owned();
    }
    let cut: String = line.chars().take(MAX_SAVED_NAME - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Adds `query` to the end of `list` under its trimmed name, and returns its
/// position. A name the list cannot take is refused and nothing changes.
pub fn save(list: &mut Vec<SavedQuery>, mut query: SavedQuery) -> Result<usize, SavedNameError> {
    query.name = check_name(list, &query.name, None)?;
    list.push(query);
    Ok(list.len() - 1)
}

/// Renames entry `index` of `list` to `name`, trimmed. A name another entry
/// has is refused; an index past the end changes nothing.
pub fn rename(list: &mut [SavedQuery], index: usize, name: &str) -> Result<(), SavedNameError> {
    let name = check_name(list, name, Some(index))?;
    if let Some(saved) = list.get_mut(index) {
        saved.name = name;
    }
    Ok(())
}

/// Removes entry `index` of `list` and returns it, or `None` past the end.
pub fn delete(list: &mut Vec<SavedQuery>, index: usize) -> Option<SavedQuery> {
    (index < list.len()).then(|| list.remove(index))
}

/// The position in `list` of the entry named `name`, case ignored.
pub fn find(list: &[SavedQuery], name: &str) -> Option<usize> {
    let lower = name.trim().to_lowercase();
    list.iter()
        .position(|saved| saved.name.trim().to_lowercase() == lower)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result::{Date, Value};

    fn saved(name: &str) -> SavedQuery {
        SavedQuery {
            name: name.into(),
            statement: "RETURN 1".into(),
            parameters: Vec::new(),
        }
    }

    #[test]
    fn names_are_trimmed_bounded_and_unique_ignoring_case() {
        let list = vec![saved("People"), saved("Knows")];
        assert_eq!(check_name(&list, "  Places ", None), Ok("Places".into()));
        assert_eq!(check_name(&list, "   ", None), Err(SavedNameError::Empty));
        assert_eq!(check_name(&list, "", None), Err(SavedNameError::Empty));
        assert_eq!(
            check_name(&list, "people", None),
            Err(SavedNameError::Taken)
        );
        assert_eq!(
            check_name(&list, " KNOWS ", None),
            Err(SavedNameError::Taken)
        );
        // Renaming entry 0 to its own name, in another case, is fine.
        assert_eq!(check_name(&list, "PEOPLE", Some(0)), Ok("PEOPLE".into()));
        assert_eq!(
            check_name(&list, "Knows", Some(0)),
            Err(SavedNameError::Taken)
        );
        let long = "é".repeat(MAX_SAVED_NAME);
        assert_eq!(check_name(&list, &long, None), Ok(long.clone()));
        let longer = "é".repeat(MAX_SAVED_NAME + 1);
        assert_eq!(
            check_name(&list, &longer, None),
            Err(SavedNameError::TooLong)
        );
    }

    #[test]
    fn refusals_are_sentences() {
        assert_eq!(SavedNameError::Empty.to_string(), "Give it a name.");
        assert_eq!(
            SavedNameError::TooLong.to_string(),
            "A name can be at most 80 characters."
        );
        assert_eq!(
            SavedNameError::Taken.to_string(),
            "A saved statement already has this name."
        );
    }

    #[test]
    fn save_rename_and_delete() {
        let mut list = Vec::new();
        assert_eq!(save(&mut list, saved(" People ")), Ok(0));
        assert_eq!(list[0].name, "People");
        assert_eq!(save(&mut list, saved("Knows")), Ok(1));
        assert_eq!(save(&mut list, saved("people")), Err(SavedNameError::Taken));
        assert_eq!(list.len(), 2, "a refused save changes nothing");

        assert_eq!(rename(&mut list, 1, "people"), Err(SavedNameError::Taken));
        assert_eq!(list[1].name, "Knows");
        assert_eq!(rename(&mut list, 1, " Friends "), Ok(()));
        assert_eq!(list[1].name, "Friends");
        assert_eq!(rename(&mut list, 9, "Elsewhere"), Ok(()), "past the end");
        assert_eq!(find(&list, "FRIENDS"), Some(1));
        assert_eq!(find(&list, "nobody"), None);

        assert_eq!(delete(&mut list, 5), None);
        assert_eq!(delete(&mut list, 0).map(|q| q.name), Some("People".into()));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Friends");
    }

    #[test]
    fn default_names_are_the_first_line_cut_short() {
        assert_eq!(default_name("MATCH (n) RETURN n"), "MATCH (n) RETURN n");
        assert_eq!(
            default_name("\n   \n  MATCH (n)\nRETURN n"),
            "MATCH (n)",
            "the first line that is not blank"
        );
        assert_eq!(default_name("   "), UNTITLED);
        assert_eq!(default_name(""), UNTITLED);
        let long = format!("RETURN '{}'", "x".repeat(200));
        let name = default_name(&long);
        assert_eq!(name.chars().count(), MAX_SAVED_NAME);
        assert!(name.ends_with('…'));
        assert!(check_name(&[], &name, None).is_ok());
    }

    /// Every kind of value comes back as it went in: an integer stays an
    /// integer, a float a float, a date a date.
    #[test]
    fn parameters_round_trip_with_their_types() {
        let params = Params::from([
            ("int".to_owned(), Value::Integer(3)),
            ("float".to_owned(), Value::Float(3.0)),
            ("text".to_owned(), Value::String("3".into())),
            ("flag".to_owned(), Value::Boolean(false)),
            ("none".to_owned(), Value::Null),
            (
                "day".to_owned(),
                Value::Date(Date {
                    year: 2026,
                    month: 12,
                    day: 12,
                }),
            ),
            (
                "list".to_owned(),
                Value::List(vec![Value::Integer(1), Value::String("two".into())]),
            ),
        ]);
        let saved_params = saved_parameters(&params);
        let names: Vec<&str> = saved_params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            ["day", "flag", "float", "int", "list", "none", "text"],
            "in name order"
        );
        let query = SavedQuery {
            name: "typed".into(),
            statement: "RETURN $int, $float".into(),
            parameters: saved_params,
        };
        let back = params_of(&query);
        assert_eq!(back, params);
        assert_eq!(back["int"], Value::Integer(3));
        assert_eq!(back["float"], Value::Float(3.0));
        assert_ne!(back["int"], back["float"]);
        assert!(params_of(&saved("none")).is_empty());
    }
}
