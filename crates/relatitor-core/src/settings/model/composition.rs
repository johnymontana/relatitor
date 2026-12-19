//! Accepted matches for graph composition (version 14): one `Composition`
//! per ontology name, with its `AcceptedMatch` nodes.

use std::path::PathBuf;

use super::super::database::Composition;
use super::super::writer::Replace;
use super::{Rows, Statement, int, map, path_value, statement, text};
use crate::fleet::compose::{AcceptedMatch, MatchEnd};
use crate::result::Value;
use crate::session::{Params, SessionError};

const READ_COMPOSITION: &str = "MATCH (c:Composition {key: $key}) \
     WHERE c.ontology_name = $name RETURN count(c)";
const READ_ACCEPTED_MATCHES: &str = "MATCH (c:Composition {key: $key})-[:HAS_ACCEPTED_MATCH]->\
     (m:AcceptedMatch) WHERE c.ontology_name = $name \
     RETURN m.label, m.left_path, m.left_text, m.right_path, m.right_text \
     ORDER BY id(m)";
const DELETE_COMPOSITION_MATCHES: &str = "MATCH (:Composition {key: $key})-\
     [:HAS_ACCEPTED_MATCH]->(m) DETACH DELETE m";
const DELETE_COMPOSITION: &str = "MATCH (c:Composition {key: $key}) DETACH DELETE c";
const CREATE_COMPOSITION: &str = "CREATE (:Composition {key: $key, ontology_name: $name})";
const CREATE_ACCEPTED_MATCHES: &str = "MATCH (c:Composition {key: $key}) \
     UNWIND $items AS item CREATE (c)-[:HAS_ACCEPTED_MATCH]->(:AcceptedMatch {\
     label: item.label, left_path: item.left_path, left_text: item.left_text, \
     right_path: item.right_path, right_text: item.right_text})";

fn composition_params(name: &str) -> Params {
    Params::from([
        ("key".to_owned(), Value::String(Composition::key(name))),
        ("name".to_owned(), Value::String(name.to_owned())),
    ])
}

/// The group's composition, or `None` when none is saved. A row of the
/// wrong shape is an error: dropping it would lose a reviewed match.
pub(in crate::settings) fn read_composition(
    session: &dyn Rows,
    name: &str,
) -> Result<Option<Composition>, SessionError> {
    let rows = session.rows(READ_COMPOSITION, composition_params(name))?;
    if !rows
        .first()
        .and_then(|row| int(row.first()?))
        .is_some_and(|n| n > 0)
    {
        return Ok(None);
    }
    let matches = session
        .rows(READ_ACCEPTED_MATCHES, composition_params(name))?
        .into_iter()
        .map(|row| accepted_match(&row).ok_or_else(malformed))
        .collect::<Result<_, _>>()?;
    Ok(Some(Composition {
        ontology_name: name.to_owned(),
        matches,
    }))
}

fn accepted_match(row: &[Value]) -> Option<AcceptedMatch> {
    let [label, lp, lt, rp, rt] = row else {
        return None;
    };
    let end = |path: &Value, text_value: &Value| {
        Some(MatchEnd {
            path: PathBuf::from(text(path)?),
            text: text(text_value)?,
        })
    };
    Some(AcceptedMatch {
        label: text(label)?,
        left: end(lp, lt)?,
        right: end(rp, rt)?,
    })
}

fn malformed() -> SessionError {
    SessionError::Engine {
        message: "A saved accepted match could not be read.".into(),
    }
}

/// Replace the group's composition and its accepted matches.
impl Replace for Composition {
    fn key(&self) -> String {
        format!("composition:{}", Composition::key(&self.ontology_name))
    }

    fn statements(&self) -> Vec<Statement> {
        let key = || ("key", Value::String(Composition::key(&self.ontology_name)));
        let matches = self
            .matches
            .iter()
            .map(|m| {
                map([
                    ("label", Value::String(m.label.clone())),
                    ("left_path", path_value(&m.left.path)),
                    ("left_text", Value::String(m.left.text.clone())),
                    ("right_path", path_value(&m.right.path)),
                    ("right_text", Value::String(m.right.text.clone())),
                ])
            })
            .collect();
        vec![
            statement(DELETE_COMPOSITION_MATCHES, [key()]),
            statement(DELETE_COMPOSITION, [key()]),
            statement(
                CREATE_COMPOSITION,
                [key(), ("name", Value::String(self.ontology_name.clone()))],
            ),
            statement(
                CREATE_ACCEPTED_MATCHES,
                [key(), ("items", Value::List(matches))],
            ),
        ]
    }
}
