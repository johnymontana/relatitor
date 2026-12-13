//! The document shape (issue #40): a label whose nodes chain through one
//! relationship type, with other labels pointing at the chain. The Reader
//! lens reads a document through it.
//!
//! A candidate comes from the schema's patterns
//! ([`SCHEMA_VISUALIZATION`]): a label C (the chunk) with a type T from C to
//! C (the chain, `NEXT_CHUNK`), and a label D (the document) with a type R
//! from C to D (`FROM_DOCUMENT`). A label E with a type M from E to C
//! (`(Entity)-[:FROM_CHUNK]->(Chunk)`) is the mentions, when there is one.
//!
//! The patterns only say that such relationships exist. A chain is a line,
//! so two bounded statements check it: over a sample of at most
//! [`PROFILE_SAMPLE`] T relationships, no chunk has more than one T going
//! out, and none more than one coming in. A self type that branches, such as
//! `KNOWS`, is no chain.
//!
//! The confidence, 0 to 1, is provisional (issue #40):
//!
//! - [`STRUCTURE_WEIGHT`] for the checked chain and a type to a document;
//! - up to [`PART_OF_WEIGHT`] as the number of R relationships comes close
//!   to the number of chunks (each chunk belongs to one document);
//! - [`MENTIONS_WEIGHT`] when another label points at the chunks;
//! - [`TEXT_WEIGHT`] when the chunk label has a property the catalog saw
//!   only as `STRING`: chunks hold text.
//!
//! When several candidates pass, the one with the highest confidence is
//! reported; on a tie, the first by chunk, chain, document and type name.
//!
//! The `findings` fixture's readings also make a candidate:
//! `(Reading)-[:NEXT]->(Reading)` is a line per sensor, and each reading
//! points at its sensor with `FROM`. Structure and counts cannot tell it from
//! a document; it has no mentions and no text, so it scores lower.

use super::Runner;
use super::profile::first;
use crate::catalog::{
    Catalog, PROFILE_SAMPLE, SCHEMA_VISUALIZATION, SchemaPattern, base_types, schema_patterns,
};
use crate::cypher::quote_name;
use crate::result::Value;
use crate::session::{Params, SessionError};

/// The confidence a checked chain and a type to a document give.
pub const STRUCTURE_WEIGHT: f64 = 0.4;
/// The most the count of R relationships against chunks adds.
pub const PART_OF_WEIGHT: f64 = 0.2;
/// What a label pointing at the chunks adds.
pub const MENTIONS_WEIGHT: f64 = 0.2;
/// What a text property on the chunks adds.
pub const TEXT_WEIGHT: f64 = 0.2;

/// A document mapping: which label is the document, which the chunk, which
/// type chains the chunks and which joins a chunk to its document.
#[derive(Debug, Clone, PartialEq)]
pub struct DocumentShape {
    /// The document label (D).
    pub document: String,
    /// The chunk label (C).
    pub chunk: String,
    /// The type that chains chunks, from one to the next (T).
    pub next: String,
    /// The type from a chunk to its document (R).
    pub part_of: String,
    /// The label and type that point at chunks (E, M), when there are any.
    pub mentions: Option<(String, String)>,
    /// 0 to 1. See the module documentation.
    pub confidence: f64,
}

/// A document mapping the patterns allow, before the chain is checked.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Candidate {
    pub chunk: String,
    pub next: String,
    pub document: String,
    pub part_of: String,
    pub mentions: Option<(String, String)>,
}

/// Every candidate in `patterns`, sorted: each self type T on a label C,
/// with each type R from C to another label D. The mentions are the first
/// pattern, by label and type, from a label other than C and D into C.
pub fn candidates(patterns: &[SchemaPattern]) -> Vec<Candidate> {
    let mut out = Vec::new();
    for chain in patterns.iter().filter(|p| p.from == p.to) {
        let chunk = &chain.from;
        for part_of in patterns
            .iter()
            .filter(|p| &p.from == chunk && &p.to != chunk && p.rel_type != chain.rel_type)
        {
            let mentions = patterns
                .iter()
                .filter(|p| {
                    &p.to == chunk
                        && &p.from != chunk
                        && p.from != part_of.to
                        && p.rel_type != chain.rel_type
                })
                .min()
                .map(|p| (p.from.clone(), p.rel_type.clone()));
            out.push(Candidate {
                chunk: chunk.clone(),
                next: chain.rel_type.clone(),
                document: part_of.to.clone(),
                part_of: part_of.rel_type.clone(),
                mentions,
            });
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The two statements that check a chain: the most T relationships going
/// out of one chunk, then coming in, over a sample. Each returns one row with
/// `most`, null when there are none.
pub fn chain_statements(chunk: &str, next: &str) -> [(String, Params); 2] {
    let (c, t) = (quote_name(chunk), quote_name(next));
    let params = || Params::from([("sample".to_owned(), Value::Integer(PROFILE_SAMPLE as i64))]);
    [
        (
            format!(
                "MATCH (a:{c})-[:{t}]->() WITH a LIMIT $sample \
                 WITH a, count(*) AS c RETURN max(c) AS most"
            ),
            params(),
        ),
        (
            format!(
                "MATCH ()-[:{t}]->(b:{c}) WITH b LIMIT $sample \
                 WITH b, count(*) AS c RETURN max(c) AS most"
            ),
            params(),
        ),
    ]
}

/// The confidence of a candidate whose chain has been checked, from the
/// catalog's counts and properties.
pub fn confidence(candidate: &Candidate, catalog: &Catalog) -> f64 {
    let mut score = STRUCTURE_WEIGHT;
    let chunks = catalog
        .label(&candidate.chunk)
        .and_then(|l| l.count.known());
    let part_of = catalog
        .relationship_type(&candidate.part_of)
        .and_then(|t| t.count.known());
    if let (Some(chunks), Some(part_of)) = (chunks, part_of) {
        let most = chunks.max(part_of);
        if most > 0 {
            let closeness = 1. - chunks.abs_diff(part_of) as f64 / most as f64;
            score += PART_OF_WEIGHT * closeness;
        }
    }
    if candidate.mentions.is_some() {
        score += MENTIONS_WEIGHT;
    }
    let text = catalog.label(&candidate.chunk).is_some_and(|label| {
        label
            .properties
            .iter()
            .any(|p| base_types(&p.types) == ["STRING"])
    });
    if text {
        score += TEXT_WEIGHT;
    }
    score.clamp(0., 1.)
}

/// Whether the two results of [`chain_statements`] make a line: at least one
/// T, and at most one out of and into each chunk.
pub fn is_chain(most_out: &Value, most_in: &Value) -> bool {
    let one = |v: &Value| matches!(v, Value::Integer(1));
    one(most_out) && one(most_in)
}

/// Reads the schema's patterns and checks each candidate, on the profile's
/// session thread. The best candidate, or `None`.
pub(crate) fn detect(
    runner: &mut Runner<'_>,
    catalog: &Catalog,
) -> Result<Option<DocumentShape>, SessionError> {
    let result = runner.run(SCHEMA_VISUALIZATION, Params::new())?;
    let patterns = schema_patterns(&result)?;
    let mut checked: Vec<((String, String), bool)> = Vec::new();
    let mut best: Option<DocumentShape> = None;
    for candidate in candidates(&patterns) {
        let pair = (candidate.chunk.clone(), candidate.next.clone());
        let chain = match checked.iter().find(|(p, _)| *p == pair) {
            Some((_, chain)) => *chain,
            None => {
                let [out, into] = chain_statements(&candidate.chunk, &candidate.next);
                let most_out = runner.run(&out.0, out.1)?;
                let most_out = first(&most_out, &out.0, "most")?.clone();
                let most_in = runner.run(&into.0, into.1)?;
                let most_in = first(&most_in, &into.0, "most")?.clone();
                let chain = is_chain(&most_out, &most_in);
                checked.push((pair, chain));
                chain
            }
        };
        if !chain {
            continue;
        }
        let confidence = confidence(&candidate, catalog);
        if best.as_ref().is_none_or(|b| confidence > b.confidence) {
            best = Some(DocumentShape {
                document: candidate.document,
                chunk: candidate.chunk,
                next: candidate.next,
                part_of: candidate.part_of,
                mentions: candidate.mentions,
                confidence,
            });
        }
    }
    Ok(best)
}
