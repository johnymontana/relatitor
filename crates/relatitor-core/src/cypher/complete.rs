//! Completion for the Cypher editor (issue #22): what to offer at the cursor,
//! read from the schema catalog, the engine's functions and procedures, the
//! Params panel's names and the keywords.
//!
//! [`context_at`] reads the text before the cursor with the display
//! tokenizer, so it guesses as the highlighting does: a name after `:` in a
//! node pattern is a label, in a relationship pattern a relationship type,
//! after `variable.` a property, after `$` a parameter, after `CALL` a
//! procedure, anywhere else a keyword or a function. Inside a string or a
//! comment there is nothing to complete.
//!
//! [`complete`] matches the word being typed, ignoring case, at the start of
//! each name. For a property it offers the properties of the labels and
//! relationship types bound to the variable in the statement first
//! ([`bound_labels`]), then every other property. A name that is not a plain
//! identifier, or is a keyword, goes in quoted by [`quote_name`].
//!
//! The functions and procedures come from the engine, `SHOW FUNCTIONS` and
//! `SHOW PROCEDURES`, through [`load_routines`]: constant statements, with no
//! value in them.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use super::quote::quote_name;
use super::tokenize::{KEYWORDS, Token, TokenKind, is_keyword, tokenize};
use crate::catalog::Catalog;
use crate::result::{ResultSet, Value};
use crate::session::{
    DEFAULT_TIMEOUT, Namespace, Params, Pending, RunOptions, Session, SessionError,
};

/// The statement that lists the engine's functions: columns `name`,
/// `category` and `description` in Relate 1.6.0.
pub const SHOW_FUNCTIONS: &str = "SHOW FUNCTIONS";

/// The statement that lists the engine's procedures: columns `name`,
/// `description`, `mode` and `worksOnSystem` in Relate 1.6.0.
pub const SHOW_PROCEDURES: &str = "SHOW PROCEDURES";

/// The most items [`complete`] returns.
pub const MAX_ITEMS: usize = 200;

/// A function or a procedure the engine offers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Routine {
    pub name: String,
    pub description: String,
}

/// The engine's functions and procedures, each sorted by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Routines {
    pub functions: Vec<Routine>,
    pub procedures: Vec<Routine>,
}

/// Everything completion can offer for one database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct CompletionSource {
    /// Sorted by name.
    pub labels: Vec<String>,
    /// Sorted by name.
    pub relationship_types: Vec<String>,
    /// The property names of each label.
    pub label_properties: BTreeMap<String, Vec<String>>,
    /// The property names of each relationship type.
    pub type_properties: BTreeMap<String, Vec<String>>,
    pub functions: Vec<Routine>,
    pub procedures: Vec<Routine>,
    /// Parameter names, without the `$`, sorted.
    pub parameters: Vec<String>,
}

impl CompletionSource {
    /// The labels, relationship types and properties of `catalog`.
    pub fn from_catalog(catalog: &Catalog) -> Self {
        Self {
            labels: catalog.labels.iter().map(|l| l.name.clone()).collect(),
            relationship_types: catalog
                .relationship_types
                .iter()
                .map(|t| t.name.clone())
                .collect(),
            label_properties: catalog
                .labels
                .iter()
                .map(|l| {
                    let names = l.properties.iter().map(|p| p.name.clone()).collect();
                    (l.name.clone(), names)
                })
                .collect(),
            type_properties: catalog
                .relationship_types
                .iter()
                .map(|t| {
                    let names = t.properties.iter().map(|p| p.name.clone()).collect();
                    (t.name.clone(), names)
                })
                .collect(),
            ..Self::default()
        }
    }

    /// With the engine's functions and procedures.
    pub fn with_routines(mut self, routines: Routines) -> Self {
        self.functions = routines.functions;
        self.procedures = routines.procedures;
        self
    }

    /// With these parameter names, sorted and without repeats.
    pub fn with_parameters(mut self, mut names: Vec<String>) -> Self {
        names.retain(|name| !name.is_empty());
        names.sort();
        names.dedup();
        self.parameters = names;
        self
    }

    /// A hash of everything in the source, to tell cheaply whether it changed.
    pub fn fingerprint(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.hash(&mut hasher);
        hasher.finish()
    }
}

/// What the word at the cursor is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionContext {
    /// After `:` in a node pattern, or in a label predicate such as `n:`.
    Label,
    /// After `:` in a relationship pattern.
    RelationshipType,
    /// After `name.`: a property of `variable`, or a function or procedure in
    /// the namespace `variable` (such as `db.schema`).
    Property { variable: String },
    /// After `$`.
    Parameter,
    /// After `CALL`.
    Procedure,
    /// Anywhere else: keywords and functions.
    General,
}

/// What an item is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Label,
    RelationshipType,
    Property,
    Parameter,
    Function,
    Procedure,
    Keyword,
}

/// One thing completion offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    /// The name as shown.
    pub label: String,
    pub kind: ItemKind,
    /// The text that replaces [`Completions::replace`].
    pub insert: String,
    /// A word on where it comes from: the label of a property, the
    /// description of a function.
    pub detail: Option<String>,
}

/// What to offer at the cursor, and the bytes of the text an accepted item
/// replaces: the part of the word before the cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Completions {
    pub items: Vec<CompletionItem>,
    pub replace: Range<usize>,
}

/// The context at byte `cursor` of `text`, and the bytes of the word being
/// typed there (from its start to the cursor; empty right after `:`, `.` or
/// `$`). `None` inside a string, a comment or a number.
pub fn context_at(text: &str, cursor: usize) -> Option<(CompletionContext, Range<usize>)> {
    let mut cursor = cursor.min(text.len());
    while !text.is_char_boundary(cursor) {
        cursor -= 1;
    }
    // A name character after the cursor shows what the tokenizer would make of
    // a word typed there: it joins the word already typed, or starts one.
    let probe = format!("{}x", &text[..cursor]);
    let tokens = tokenize(&probe);
    let (last, before) = tokens.split_last()?;
    let start = last.range.start.min(cursor);
    // The probe did not join what is before it, though that is a name
    // character: the end of a number, such as `1`.
    let after_name_char = text[..cursor]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_alphanumeric() || c == '_');
    if start == cursor && after_name_char {
        return None;
    }
    let context = match last.kind {
        TokenKind::Label => CompletionContext::Label,
        TokenKind::RelationshipType => CompletionContext::RelationshipType,
        TokenKind::Parameter => return Some((CompletionContext::Parameter, start + 1..cursor)),
        TokenKind::Property => CompletionContext::Property {
            variable: qualifier(&probe, before),
        },
        TokenKind::Identifier | TokenKind::Keyword => {
            let previous = significant(before).next_back();
            let after_call = previous.is_some_and(|token| {
                token.kind == TokenKind::Keyword
                    && probe[token.range.clone()].eq_ignore_ascii_case("CALL")
            });
            if after_call {
                CompletionContext::Procedure
            } else {
                CompletionContext::General
            }
        }
        _ => return None,
    };
    Some((context, start..cursor))
}

/// The tokens that are not spaces or comments.
fn significant(tokens: &[Token]) -> impl DoubleEndedIterator<Item = &Token> {
    tokens
        .iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
}

/// The dotted names before a property: `m` in `m.na`, `db.schema` in
/// `db.schema.no`. Empty when no name is there, as after `)` or a number.
fn qualifier(text: &str, before: &[Token]) -> String {
    let mut names = Vec::new();
    let mut tokens = significant(before).rev();
    loop {
        match tokens.next() {
            Some(dot) if dot.kind == TokenKind::Punctuation && &text[dot.range.clone()] == "." => {}
            _ => break,
        }
        match tokens.next() {
            Some(name) if matches!(name.kind, TokenKind::Identifier | TokenKind::Property) => {
                names.push(unquote(&text[name.range.clone()]));
            }
            _ => break,
        }
    }
    names.reverse();
    names.join(".")
}

/// A name as written, without its backticks; a doubled backtick inside is
/// one. A name with no closing backtick yet is read up to the end.
fn unquote(name: &str) -> String {
    match name.strip_prefix('`') {
        Some(rest) => rest
            .strip_suffix('`')
            .filter(|_| !rest.is_empty())
            .unwrap_or(rest)
            .replace("``", "`"),
        None => name.to_owned(),
    }
}

/// The labels and the relationship types `variable` is bound to in `text`:
/// each `variable:Name` (with `|`, `&` and `!` between names), as in
/// `(m:Person)`, `[r:KNOWS]` or `WHERE m:Person`. In order, without repeats.
pub fn bound_labels(text: &str, variable: &str) -> (Vec<String>, Vec<String>) {
    let (mut labels, mut types) = (Vec::new(), Vec::new());
    if variable.is_empty() {
        return (labels, types);
    }
    let tokens = tokenize(text);
    let tokens: Vec<&Token> = significant(&tokens).collect();
    for (at, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Identifier || unquote(&text[token.range.clone()]) != variable {
            continue;
        }
        let is_colon =
            |t: &&Token| t.kind == TokenKind::Punctuation && &text[t.range.clone()] == ":";
        if !tokens.get(at + 1).is_some_and(is_colon) {
            continue;
        }
        for next in &tokens[at + 2..] {
            let name = unquote(&text[next.range.clone()]);
            match next.kind {
                TokenKind::Label if !labels.contains(&name) => labels.push(name),
                TokenKind::RelationshipType if !types.contains(&name) => types.push(name),
                TokenKind::Label | TokenKind::RelationshipType => {}
                TokenKind::Punctuation
                    if matches!(&text[next.range.clone()], ":" | "|" | "&" | "!") => {}
                _ => break,
            }
        }
    }
    (labels, types)
}

/// Whether `name` is an identifier: a letter or `_`, then letters, digits
/// and `_`.
fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// `name` as it goes into the statement: as it is when it is an identifier
/// and not a keyword, else quoted. Quoted always when the user started the
/// name with a backtick.
fn written(name: &str, quoted: bool) -> String {
    if !quoted && is_identifier(name) && !is_keyword(name) {
        name.to_owned()
    } else {
        quote_name(name)
    }
}

/// A label, relationship type or property key as completion writes it into
/// a statement: as it is when it is an identifier and not a keyword, else in
/// backticks ([`quote_name`]). For the Query sidebar's inserts (issue #34).
///
/// ```
/// use relatitor_core::cypher::written_name;
///
/// assert_eq!(written_name("Person"), "Person");
/// assert_eq!(written_name("My Label"), "`My Label`");
/// assert_eq!(written_name("Match"), "`Match`");
/// ```
pub fn written_name(name: &str) -> String {
    written(name, false)
}

/// A parameter name as it goes after `$`: a keyword needs no quoting there.
fn written_parameter(name: &str, quoted: bool) -> String {
    if !quoted && is_identifier(name) {
        name.to_owned()
    } else {
        quote_name(name)
    }
}

/// Whether `name` starts with `prefix`, ignoring case.
fn matches(name: &str, prefix: &str) -> bool {
    name.to_lowercase().starts_with(&prefix.to_lowercase())
}

/// The first line of a description, or `None` when it is empty.
fn summary(description: &str) -> Option<String> {
    let line = description.lines().next().unwrap_or_default().trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// What to offer at byte `cursor` of `text`, from `source`. Empty inside a
/// string or a comment.
pub fn complete(source: &CompletionSource, text: &str, cursor: usize) -> Completions {
    let Some((context, replace)) = context_at(text, cursor) else {
        return Completions::default();
    };
    let typed = &text[replace.clone()];
    let quoted = typed.starts_with('`');
    let prefix = unquote(typed);
    let mut items = Vec::new();
    let push = |items: &mut Vec<CompletionItem>, label: &str, kind, insert, detail| {
        if matches(label, &prefix) && !items.iter().any(|i: &CompletionItem| i.label == label) {
            items.push(CompletionItem {
                label: label.to_owned(),
                kind,
                insert,
                detail,
            });
        }
    };
    match &context {
        CompletionContext::Label => {
            for label in &source.labels {
                push(
                    &mut items,
                    label,
                    ItemKind::Label,
                    written(label, quoted),
                    None,
                );
            }
        }
        CompletionContext::RelationshipType => {
            for name in &source.relationship_types {
                let insert = written(name, quoted);
                push(&mut items, name, ItemKind::RelationshipType, insert, None);
            }
        }
        CompletionContext::Parameter => {
            for name in &source.parameters {
                // The name being typed is in the statement, so it is in the
                // list too; it is no completion of itself.
                if *name != prefix {
                    let insert = written_parameter(name, quoted);
                    push(&mut items, name, ItemKind::Parameter, insert, None);
                }
            }
        }
        CompletionContext::Property { variable } => {
            let (labels, types) = bound_labels(text, variable);
            let bound = labels
                .iter()
                .filter_map(|l| Some((l, source.label_properties.get(l)?)))
                .chain(
                    types
                        .iter()
                        .filter_map(|t| Some((t, source.type_properties.get(t)?))),
                );
            for (owner, properties) in bound {
                for name in properties {
                    let insert = written(name, quoted);
                    push(
                        &mut items,
                        name,
                        ItemKind::Property,
                        insert,
                        Some(owner.clone()),
                    );
                }
            }
            if !variable.is_empty() {
                let namespace = format!("{variable}.");
                let routines = source
                    .functions
                    .iter()
                    .map(|r| (r, ItemKind::Function))
                    .chain(source.procedures.iter().map(|r| (r, ItemKind::Procedure)));
                for (routine, kind) in routines {
                    if let Some(rest) = routine.name.strip_prefix(&namespace) {
                        push(
                            &mut items,
                            rest,
                            kind,
                            rest.to_owned(),
                            summary(&routine.description),
                        );
                    }
                }
            }
            let every = source
                .label_properties
                .iter()
                .chain(source.type_properties.iter());
            for (owner, properties) in every {
                for name in properties {
                    let insert = written(name, quoted);
                    push(
                        &mut items,
                        name,
                        ItemKind::Property,
                        insert,
                        Some(owner.clone()),
                    );
                }
            }
        }
        CompletionContext::Procedure => {
            for routine in &source.procedures {
                let detail = summary(&routine.description);
                push(
                    &mut items,
                    &routine.name,
                    ItemKind::Procedure,
                    routine.name.clone(),
                    detail,
                );
            }
        }
        CompletionContext::General => {
            for keyword in KEYWORDS {
                push(
                    &mut items,
                    keyword,
                    ItemKind::Keyword,
                    (*keyword).to_owned(),
                    None,
                );
            }
            for routine in &source.functions {
                let detail = summary(&routine.description);
                push(
                    &mut items,
                    &routine.name,
                    ItemKind::Function,
                    routine.name.clone(),
                    detail,
                );
            }
        }
    }
    items.truncate(MAX_ITEMS);
    Completions { items, replace }
}

/// The options the routine lists load with: the caller's safe mode and
/// timeout (the default when it has none; ADR-0048), no row limit, the data
/// namespace.
fn routine_options(options: RunOptions) -> RunOptions {
    RunOptions {
        timeout: options.timeout.or(Some(DEFAULT_TIMEOUT)),
        row_limit: None,
        safe_mode: options.safe_mode,
        namespace: Namespace::Data,
    }
}

/// The engine's functions and procedures, in one job on the session's
/// thread: [`SHOW_FUNCTIONS`], then [`SHOW_PROCEDURES`]. Returns at once.
pub fn load_routines(session: &Session, options: RunOptions) -> Pending<Routines> {
    let options = routine_options(options);
    session.submit(move |engine, cancel| {
        let functions = engine.run(SHOW_FUNCTIONS, &Params::new(), &options, cancel)?;
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let procedures = engine.run(SHOW_PROCEDURES, &Params::new(), &options, cancel)?;
        Ok(Routines {
            functions: routines(&functions, SHOW_FUNCTIONS)?,
            procedures: routines(&procedures, SHOW_PROCEDURES)?,
        })
    })
}

/// The `name` and `description` columns of a `SHOW` result, sorted by name.
/// A missing description is empty; a missing `name` column is an error.
pub(crate) fn routines(result: &ResultSet, statement: &str) -> Result<Vec<Routine>, SessionError> {
    let name_at = result
        .column_index("name")
        .ok_or_else(|| SessionError::Engine {
            message: format!("`{statement}` returned no `name` column"),
        })?;
    let description_at = result.column_index("description");
    let text = |row: &[Value], at: usize| match row.get(at) {
        Some(Value::String(text)) => Some(text.clone()),
        _ => None,
    };
    let mut routines: Vec<Routine> = result
        .rows
        .iter()
        .filter_map(|row| {
            Some(Routine {
                name: text(row, name_at)?,
                description: description_at
                    .and_then(|at| text(row, at))
                    .unwrap_or_default(),
            })
        })
        .collect();
    routines.sort_by(|a, b| a.name.cmp(&b.name));
    routines.dedup_by(|a, b| a.name == b.name);
    Ok(routines)
}

#[cfg(test)]
mod tests;
