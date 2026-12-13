//! Node search for the command palette (issue #53): what the title-bar search
//! field finds when the text typed names nodes rather than actions.
//!
//! [`plan`] reads the catalog once and decides how a store is searched:
//!
//! - **Fulltext.** Every fulltext index on nodes is searched with
//!   `db.index.fulltext.queryNodes`, one statement per index, at most
//!   [`HITS_PER_INDEX`] hits each, best score first ([`FULLTEXT_SEARCH`]).
//!   The procedure takes the index name as a parameter, so the statement is a
//!   constant. Relate 1.6.0 also has the `SEARCH` clause for fulltext
//!   indexes, which gives the same hits and scores, but it needs the index
//!   name written into the statement text (`FULLTEXT INDEX name`), as Find
//!   similar found for vector indexes (`crate::inspect::similar`).
//! - **Fallback.** With no fulltext index, the largest labels, at most
//!   [`FALLBACK_LABELS`], are scanned with a `CONTAINS` match on one
//!   name-like string property each: the caption the person chose for the
//!   label in the graph style, else the first of [`NAME_LIKE`] the label
//!   has. Each scan is compiled by the filter compiler
//!   ([`crate::explore::filter::compile`]), so it is the statement Show
//!   Cypher would show for the same text filter, and keeps at most
//!   [`FALLBACK_HITS`] nodes. It reads every node of the label, so it is
//!   slower, and the palette says so.
//! - **Nothing.** No fulltext index and no label with a name-like property.
//!
//! The text typed is never written into a statement: it travels as a
//! parameter. For a fulltext index it is first made into an index query by
//! [`fulltext_query`], which escapes the index's query syntax
//! ([`escape_fulltext`]), so punctuation typed into the field cannot fail the
//! call, and adds a prefix match on the last word, so a word half typed
//! already finds something.
//!
//! [`search_nodes`] runs every statement of a plan in one job on the
//! session's thread, in order, as a background read: the session's safe mode
//! and the default timeout for each statement (ADR-0048). A cancel stops it
//! between statements, and the engine stops inside one where it next checks.
//!
//! The limits here are provisional (issue #53): they bound the work and the
//! list, and the palette states them in words; they are not protection.

use std::collections::HashMap;

use crate::catalog::{Catalog, Count, EntityKind, IndexKind, LabelEntry};
use crate::explore::filter::{Filter, Output, TextMatch, compile};
use crate::result::{self, Node, Value};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};
use crate::settings::DatabasePreferences;

/// The fewest characters, after trimming, that start a search.
pub const SEARCH_MIN_CHARS: usize = 2;

/// The most hits one fulltext index gives. Provisional.
pub const HITS_PER_INDEX: usize = 20;

/// The most labels the fallback scans. Provisional.
pub const FALLBACK_LABELS: usize = 8;

/// The most hits the fallback keeps from one label. Provisional.
pub const FALLBACK_HITS: usize = 25;

/// The property names the fallback looks for, in order, when the label has no
/// caption chosen. Provisional.
pub const NAME_LIKE: [&str; 6] = ["name", "title", "caption", "label", "displayName", "text"];

/// How many characters of a property a snippet shows.
pub const SNIPPET_WIDTH: usize = 80;

/// The statement that searches one fulltext index. `$text` is an index query
/// made by [`fulltext_query`].
pub const FULLTEXT_SEARCH: &str = "CALL db.index.fulltext.queryNodes($index, $text) \
YIELD node, score RETURN node, score ORDER BY score DESC, id(node) LIMIT $limit";

/// How a store is searched. See the module documentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchPlan {
    Fulltext(Vec<IndexSearch>),
    Contains(Vec<LabelScan>),
    Nothing,
}

impl SearchPlan {
    /// Whether the plan is the slower fallback.
    pub fn is_fallback(&self) -> bool {
        matches!(self, Self::Contains(_))
    }
}

/// One fulltext index on nodes: its name, the labels and the properties it
/// covers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSearch {
    pub index: String,
    pub labels: Vec<String>,
    pub properties: Vec<String>,
}

/// One label the fallback scans, and the property it matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelScan {
    pub label: String,
    pub property: String,
}

/// How a store is searched, from its catalog and, when they are loaded, its
/// preferences (for the caption chosen for each label). A cold catalog lists
/// indexes but no labels: it can plan a fulltext search, and no fallback.
pub fn plan(catalog: &Catalog, prefs: Option<&DatabasePreferences>) -> SearchPlan {
    let indexes: Vec<IndexSearch> = catalog
        .indexes
        .iter()
        .filter(|index| index.kind == IndexKind::Fulltext && index.entity == EntityKind::Node)
        .filter(|index| !index.properties.is_empty())
        .map(|index| IndexSearch {
            index: index.name.clone(),
            labels: index.labels_or_types.clone(),
            properties: index.properties.clone(),
        })
        .collect();
    if !indexes.is_empty() {
        return SearchPlan::Fulltext(indexes);
    }
    // The largest labels first; unknown counts last; then by name.
    let mut labels: Vec<&LabelEntry> = catalog.labels.iter().collect();
    labels.sort_by(|a, b| {
        let count = |l: &LabelEntry| match l.count {
            Count::Known(n) => Some(n),
            Count::Unknown => None,
        };
        count(b).cmp(&count(a)).then_with(|| a.name.cmp(&b.name))
    });
    let scans: Vec<LabelScan> = labels
        .into_iter()
        .filter_map(|label| {
            let property = scan_property(label, prefs)?;
            Some(LabelScan {
                label: label.name.clone(),
                property,
            })
        })
        .take(FALLBACK_LABELS)
        .collect();
    if scans.is_empty() {
        SearchPlan::Nothing
    } else {
        SearchPlan::Contains(scans)
    }
}

/// The property the fallback matches on `label`: the caption chosen for it,
/// when the label has that property, else the first name-like property it
/// has with string values.
fn scan_property(label: &LabelEntry, prefs: Option<&DatabasePreferences>) -> Option<String> {
    let caption = prefs
        .and_then(|prefs| prefs.graph_style.labels.get(&label.name))
        .and_then(|style| style.caption.as_deref());
    if let Some(caption) = caption
        && label.properties.iter().any(|p| p.name == caption)
    {
        return Some(caption.to_owned());
    }
    NAME_LIKE
        .iter()
        .find(|name| {
            label.properties.iter().any(|p| {
                p.name == **name
                    && p.types
                        .iter()
                        .any(|t| t.to_uppercase().starts_with("STRING"))
            })
        })
        .map(|name| (*name).to_owned())
}

/// Where one statement's hits come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchSource {
    Index(IndexSearch),
    Scan(LabelScan),
}

/// One statement of a search, its parameters, and where its hits come from.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchStatement {
    pub statement: String,
    pub params: Params,
    pub source: SearchSource,
    /// The most rows it returns: a search that returns this many may have
    /// more.
    pub limit: usize,
}

fn integer(n: usize) -> Value {
    Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

/// The statements that search `plan` for `text`, in order. Empty for
/// [`SearchPlan::Nothing`] and for text with nothing to search after
/// trimming. Every value, the text included, is a parameter.
pub fn statements(plan: &SearchPlan, text: &str) -> Vec<SearchStatement> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    match plan {
        SearchPlan::Nothing => Vec::new(),
        SearchPlan::Fulltext(indexes) => {
            let query = fulltext_query(text);
            if query.is_empty() {
                return Vec::new();
            }
            indexes
                .iter()
                .map(|index| SearchStatement {
                    statement: FULLTEXT_SEARCH.to_owned(),
                    params: Params::from([
                        ("index".to_owned(), Value::String(index.index.clone())),
                        ("text".to_owned(), Value::String(query.clone())),
                        ("limit".to_owned(), integer(HITS_PER_INDEX)),
                    ]),
                    source: SearchSource::Index(index.clone()),
                    limit: HITS_PER_INDEX,
                })
                .collect()
        }
        SearchPlan::Contains(scans) => scans
            .iter()
            .filter_map(|scan| {
                let compiled = compile(
                    &Filter {
                        text: Some(contains_match(text, &scan.property)),
                        ..Filter::label(&scan.label)
                    },
                    &Output::Nodes {
                        limit: FALLBACK_HITS,
                    },
                )
                .ok()?;
                Some(SearchStatement {
                    statement: compiled.statement,
                    params: compiled.params,
                    source: SearchSource::Scan(scan.clone()),
                    limit: FALLBACK_HITS,
                })
            })
            .collect(),
    }
}

/// The text match the fallback compiles for `property`: also what the
/// palette pins as a filter chip for a fallback group.
pub fn contains_match(text: &str, property: &str) -> TextMatch {
    TextMatch {
        text: text.trim().to_owned(),
        property: Some(property.to_owned()),
        index: None,
    }
}

/// The text match that pins a fulltext search of `index` as a filter chip:
/// the same index query the search ran, so the lens finds the same nodes.
pub fn index_match(text: &str, index: &str) -> TextMatch {
    TextMatch {
        text: fulltext_query(text),
        property: None,
        index: Some(index.to_owned()),
    }
}

/// The characters a fulltext index query gives a meaning to.
const FULLTEXT_SPECIAL: &[char] = &[
    '+', '-', '&', '|', '!', '(', ')', '{', '}', '[', ']', '^', '"', '~', '*', '?', ':', '\\', '/',
];

/// `text` with every character the index query syntax gives a meaning to
/// escaped with a backslash, and in lower case, so `AND`, `OR` and `NOT` are
/// words and not operators. The index folds case itself, so lower case finds
/// the same nodes.
pub fn escape_fulltext(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        if FULLTEXT_SPECIAL.contains(&c) {
            escaped.push('\\');
            escaped.push(c);
        } else {
            escaped.extend(c.to_lowercase());
        }
    }
    escaped
}

/// The index query for `text`: each word escaped, then the last word again
/// as a prefix (`word*`), so `ocea` finds `oceans`. Whole-word matches score
/// higher than prefix ones. Empty when `text` has no word.
pub fn fulltext_query(text: &str) -> String {
    let words: Vec<String> = text.split_whitespace().map(escape_fulltext).collect();
    let Some(last) = words.last() else {
        return String::new();
    };
    format!("{} {last}*", words.join(" "))
}

/// One node found.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeHit {
    pub node: Node,
    /// The label the hit is listed under: the label the index or scan
    /// covers, one of the node's.
    pub label: String,
    /// What the row says: the label's chosen caption, else the first of
    /// `name`, `title`, `caption` and `label`, else `#id`.
    pub caption: String,
    /// The index's score; none for the fallback, which has no score.
    pub score: Option<f64>,
    /// A window of `property` around the first match.
    pub snippet: String,
    /// The property the snippet is from.
    pub property: String,
    /// The fulltext index that found it; none for the fallback.
    pub index: Option<String>,
}

impl NodeHit {
    /// The node's element id, as the selection names nodes.
    pub fn element_id(&self) -> String {
        self.node.id.to_string()
    }
}

/// A score as the palette shows it: three decimals.
pub fn score_text(score: f64) -> String {
    format!("{score:.3}")
}

/// What one search found.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SearchOutcome {
    pub hits: Vec<NodeHit>,
    /// The search was the slower fallback.
    pub fallback: bool,
    /// At least one statement returned its limit: there may be more.
    pub capped: bool,
}

impl SearchOutcome {
    /// How many labels the hits are listed under.
    pub fn label_count(&self) -> usize {
        group_by_label(&self.hits).len()
    }
}

/// The hits grouped by label: each label once, with the indices of its hits
/// in the order found. Labels come best score first; without scores, in the
/// order they were first found.
pub fn group_by_label(hits: &[NodeHit]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>, Option<f64>)> = Vec::new();
    for (at, hit) in hits.iter().enumerate() {
        match groups.iter_mut().find(|(label, _, _)| *label == hit.label) {
            Some((_, members, best)) => {
                members.push(at);
                if let Some(score) = hit.score {
                    *best = Some(best.map_or(score, |b: f64| b.max(score)));
                }
            }
            None => groups.push((hit.label.clone(), vec![at], hit.score)),
        }
    }
    // A stable sort: equal scores, and no scores, keep the order found.
    groups.sort_by(|a, b| {
        let (a, b) = (
            a.2.unwrap_or(f64::NEG_INFINITY),
            b.2.unwrap_or(f64::NEG_INFINITY),
        );
        b.partial_cmp(&a).unwrap_or(std::cmp::Ordering::Equal)
    });
    groups
        .into_iter()
        .map(|(label, members, _)| (label, members))
        .collect()
}

/// A window of at most `width` characters of `text` around the first match of
/// any word of `query`, ignoring case, with `…` where text was cut. Line
/// breaks and runs of spaces become one space. Without a match, the start.
/// Cuts only between characters.
pub fn snippet(text: &str, query: &str, width: usize) -> String {
    let chars: Vec<char> = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    if chars.len() <= width {
        return chars.into_iter().collect();
    }
    let folded: Vec<char> = chars.iter().map(|c| fold(*c)).collect();
    let mut found: Option<(usize, usize)> = None;
    for word in query.split_whitespace() {
        let word: Vec<char> = word.trim_end_matches('*').chars().map(fold).collect();
        if word.is_empty() {
            continue;
        }
        if let Some(at) = folded
            .windows(word.len())
            .position(|w| w == word.as_slice())
            && found.is_none_or(|(best, _)| at < best)
        {
            found = Some((at, word.len()));
        }
    }
    let (at, len) = found.unwrap_or((0, 0));
    let width = width.max(1);
    let start = at
        .saturating_sub(width.saturating_sub(len) / 3)
        .min(chars.len() - width);
    let end = (start + width).min(chars.len());
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.extend(&chars[start..end]);
    if end < chars.len() {
        out.push('…');
    }
    out
}

/// One character in lower case, kept one character long so positions agree.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The text of a property as a snippet shows it.
fn property_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => Some(s.clone()),
        other => Some(result::table::cell_text(other)).filter(|t| !t.is_empty()),
    }
}

/// The caption of `node` listed under `label`.
fn caption(node: &Node, label: &str, captions: &HashMap<String, String>) -> String {
    captions
        .get(label)
        .map(String::as_str)
        .into_iter()
        .chain(result::CAPTION_KEYS)
        .find_map(|key| node.properties.get(key).and_then(property_text))
        .unwrap_or_else(|| format!("#{}", node.id))
}

/// The chosen caption property of each label, from the preferences.
pub fn chosen_captions(prefs: Option<&DatabasePreferences>) -> HashMap<String, String> {
    prefs
        .map(|prefs| {
            prefs
                .graph_style
                .labels
                .iter()
                .filter_map(|(label, style)| Some((label.clone(), style.caption.clone()?)))
                .collect()
        })
        .unwrap_or_default()
}

/// The hit for `node` found through `source` for `text`.
fn hit(
    node: Node,
    score: Option<f64>,
    source: &SearchSource,
    text: &str,
    captions: &HashMap<String, String>,
) -> NodeHit {
    let (label, property, index) = match source {
        SearchSource::Index(index) => {
            let label = node
                .labels
                .iter()
                .find(|l| index.labels.contains(l))
                .or(node.labels.first())
                .cloned()
                .unwrap_or_default();
            // The covered property that holds a word typed, else the first
            // one the node has.
            let words: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase()).collect();
            let present: Vec<&String> = index
                .properties
                .iter()
                .filter(|p| node.properties.get(*p).and_then(property_text).is_some())
                .collect();
            let property = present
                .iter()
                .find(|p| {
                    node.properties
                        .get(**p)
                        .and_then(property_text)
                        .is_some_and(|t| {
                            let t = t.to_lowercase();
                            words.iter().any(|w| t.contains(w.as_str()))
                        })
                })
                .or(present.first())
                .map(|p| (*p).clone())
                .or_else(|| index.properties.first().cloned())
                .unwrap_or_default();
            (label, property, Some(index.index.clone()))
        }
        SearchSource::Scan(scan) => (scan.label.clone(), scan.property.clone(), None),
    };
    let snippet = node
        .properties
        .get(&property)
        .and_then(property_text)
        .map(|t| snippet(&t, text, SNIPPET_WIDTH))
        .unwrap_or_default();
    NodeHit {
        caption: caption(&node, &label, captions),
        node,
        label,
        score,
        snippet,
        property,
        index,
    }
}

fn unexpected(what: &str) -> SessionError {
    SessionError::Engine {
        message: format!("the search returned {what}"),
    }
}

/// Searches `plan` for `text` on the session's thread and returns at once:
/// every statement of [`statements`], in order, in one job, so another read
/// queued meanwhile waits for one search, not one index. It runs as a
/// background read with the timeout of `options` (the default when it has
/// none) for each statement and the session's own safe mode, so the store is
/// never opened again for it. A cancel stops it before the next statement. A
/// node found by two indexes is listed once, under the first.
///
/// `captions` are the chosen caption properties by label
/// ([`chosen_captions`]).
pub fn search_nodes(
    session: &Session,
    plan: SearchPlan,
    text: String,
    captions: HashMap<String, String>,
    options: RunOptions,
) -> Pending<SearchOutcome> {
    let options = RunOptions {
        safe_mode: session.safe_mode(),
        ..options.as_background()
    };
    let fallback = plan.is_fallback();
    let to_run = statements(&plan, &text);
    session.submit(move |engine, cancel| {
        let mut outcome = SearchOutcome {
            fallback,
            ..SearchOutcome::default()
        };
        for statement in &to_run {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let result = engine.run(&statement.statement, &statement.params, &options, cancel)?;
            if result.rows.len() >= statement.limit {
                outcome.capped = true;
            }
            for row in &result.rows {
                let (node, score) = match (row.first(), row.get(1)) {
                    (Some(Value::Node(node)), Some(Value::Float(score))) => {
                        (node.clone(), Some(*score))
                    }
                    (Some(Value::Node(node)), Some(Value::Integer(score))) => {
                        (node.clone(), Some(*score as f64))
                    }
                    (Some(Value::Node(node)), None) => (node.clone(), None),
                    other => return Err(unexpected(&format!("{other:?}, not a node"))),
                };
                if outcome.hits.iter().any(|h| h.node.id == node.id) {
                    continue;
                }
                outcome
                    .hits
                    .push(hit(node, score, &statement.source, &text, &captions));
            }
        }
        Ok(outcome)
    })
}

#[cfg(test)]
mod tests;
