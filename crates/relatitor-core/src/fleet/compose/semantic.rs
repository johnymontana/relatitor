//! Suggested semantic matches between composed stores (ADR-0028, ADR-0033).
//!
//! Each candidate's text is the name property of its Contents field mapping.
//! One OpenAI model embeds every candidate, unless every store records the
//! same model for its stored vectors, which are then reused. Nothing is sent
//! before the user approves the [`Disclosure`], which lists every text, the
//! model and the store each text comes from: only an [`Approval`] built from
//! it can make a request, and it sends exactly the texts it lists.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::super::{
    content::{Mapping, Mode},
    context::source_letters,
    read::{Event, Reads, wait},
};
use super::{NodeRef, Plan};
use crate::cypher::quote_name;
use crate::engine::EngineSession;
use crate::explore::meaning::{UNSUPPORTED, embed_text, model_in_document, supported};
use crate::inspect::similar::VectorIndexChoice;
use crate::model::ModelClient;
use crate::ontology::{self, Document};
use crate::result::Value;
use crate::session::{CancelToken, Params, RunOptions, SessionError};
use crate::settings::{AcceptedMatch, MatchEnd, StoreIdentity};

const PAGE: i64 = 5_000;

/// One node whose text may be compared.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub node: NodeRef,
    pub label: String,
    pub text: String,
    /// The stored vector, when the mapping names a vector property.
    pub vector: Option<Vec<f64>>,
}

/// The candidates of one composed store.
#[derive(Clone, Debug)]
pub struct StoreCandidates {
    pub letter: String,
    pub path: PathBuf,
    /// The embedding model this store records for every mapped vector
    /// property, when it records one supported model.
    pub model: Option<&'static str>,
    pub candidates: Vec<Candidate>,
}

/// Blocking. Read candidates from each store of the plan in one snapshot,
/// with `mappings[i]` the Contents field mappings of `plan.sources[i]`.
pub fn candidates(
    plan: &Plan,
    mappings: &[Vec<Mapping>],
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Vec<StoreCandidates>, String> {
    if mappings.len() != plan.sources.len() {
        return Err("Choose fields for each database.".into());
    }
    for mapping in mappings.iter().flatten() {
        mapping
            .check_required(Mode::Names)
            .map_err(|issue| issue.message())?;
    }
    let rows: Vec<_> = plan.sources.iter().map(|s| s.row.clone()).collect();
    let jobs = mappings.to_vec();
    let reads = Reads::start_jobs(
        &rows,
        settings,
        |_| Ok(()),
        move |i, session, cancel| {
            let mappings = jobs[i].clone();
            let pending =
                session.submit(move |engine, cancel| read_store(engine, i, &mappings, cancel));
            wait(pending, cancel)
        },
    )
    .map_err(|e| format!("Could not start reading. {e}"))?;
    let mut results: Vec<_> = (0..rows.len()).map(|_| None).collect();
    while let Some(event) = reads.wait(cancel).map_err(|e| e.to_string())? {
        if let Event::Done(i, result) = event {
            results[i] = Some(result);
        }
    }
    results
        .into_iter()
        .zip(&rows)
        .enumerate()
        .map(|(i, (result, row))| {
            let (model, candidates) = result
                .unwrap_or(Err(SessionError::Cancelled))
                .map_err(|e| format!("{}: {e}", row.name()))?;
            Ok(StoreCandidates {
                letter: source_letters(i),
                path: row.path.clone(),
                model,
                candidates,
            })
        })
        .collect()
}

type StoreRead = (Option<&'static str>, Vec<Candidate>);

fn read_store(
    engine: &mut dyn EngineSession,
    store: usize,
    mappings: &[Mapping],
    cancel: &CancelToken,
) -> Result<StoreRead, SessionError> {
    let options = RunOptions::background();
    let document =
        ontology::read(engine, &options, cancel)?.and_then(|yaml| Document::parse(&yaml).ok());
    let mut models = BTreeSet::new();
    let mut candidates = Vec::new();
    for mapping in mappings {
        let vectors = !mapping.property.trim().is_empty();
        let declared = document.as_ref().filter(|_| vectors).and_then(|doc| {
            let choice = VectorIndexChoice {
                index: String::new(),
                label: mapping.label.clone(),
                property: mapping.property.clone(),
            };
            model_in_document(doc, &choice).ok().flatten()
        });
        models.insert(declared.as_deref().and_then(supported));
        let statement = format!(
            "MATCH (n:{}) RETURN id(n), n[$name], {} ORDER BY id(n) SKIP $offset LIMIT $limit",
            quote_name(&mapping.label),
            if vectors { "n[$property]" } else { "null" }
        );
        let mut offset = 0;
        loop {
            let params = Params::from([
                ("name".into(), Value::String(mapping.name.clone())),
                ("property".into(), Value::String(mapping.property.clone())),
                ("offset".into(), Value::Integer(offset)),
                ("limit".into(), Value::Integer(PAGE)),
            ]);
            let rows = engine.run(&statement, &params, &options, cancel)?.rows;
            let count = rows.len() as i64;
            for row in rows {
                let [Value::Integer(id), text, vector] = row.as_slice() else {
                    return Err(SessionError::Engine {
                        message: "Unexpected row while reading match candidates.".into(),
                    });
                };
                let Value::String(text) = text else { continue };
                if text.trim().is_empty() {
                    continue;
                }
                candidates.push(Candidate {
                    node: NodeRef { store, id: *id },
                    label: mapping.label.clone(),
                    text: text.trim().to_owned(),
                    vector: vector
                        .vector_coordinates()
                        .filter(|v| !v.is_empty() && v.iter().all(|x| x.is_finite())),
                });
            }
            if count < PAGE {
                break;
            }
            offset += PAGE;
        }
    }
    let model = match models.into_iter().collect::<Vec<_>>().as_slice() {
        [Some(model)] => Some(*model),
        _ => None,
    };
    Ok((model, candidates))
}

/// One text that would leave the device, and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Disclosed {
    pub letter: String,
    pub path: PathBuf,
    pub label: String,
    pub text: String,
}

/// What semantic matching sends, shown before anything is sent.
#[derive(Clone, Debug)]
pub struct Disclosure {
    pub model: &'static str,
    /// Every store records `model`, so its stored vectors are reused.
    pub reuses_stored_vectors: bool,
    /// Every text to embed, in the order sent: one request each.
    pub texts: Vec<Disclosed>,
    stores: Vec<StoreCandidates>,
}

/// Describe what matching would send. `model` is the approved OpenAI model
/// used unless every store records one same model.
pub fn disclose(mut stores: Vec<StoreCandidates>, model: &str) -> Result<Disclosure, String> {
    let recorded = stores.first().and_then(|s| s.model);
    let reused = recorded.filter(|m| stores.iter().all(|s| s.model == Some(m)));
    let model = match reused {
        Some(model) => model,
        None => supported(model).ok_or_else(|| UNSUPPORTED.to_owned())?,
    };
    let mut texts = Vec::new();
    for store in &mut stores {
        for candidate in &mut store.candidates {
            if reused.is_none() {
                candidate.vector = None;
            }
            if candidate.vector.is_none() {
                texts.push(Disclosed {
                    letter: store.letter.clone(),
                    path: store.path.clone(),
                    label: candidate.label.clone(),
                    text: candidate.text.clone(),
                });
            }
        }
    }
    Ok(Disclosure {
        model,
        reuses_stored_vectors: reused.is_some(),
        texts,
        stores,
    })
}

impl Disclosure {
    /// The user reviewed this disclosure and agreed to send it.
    pub fn approve(self) -> Approval {
        Approval(self)
    }
}

/// The only way to send text: built from the reviewed [`Disclosure`].
pub struct Approval(Disclosure);

/// One end of a suggestion.
#[derive(Clone, Debug, PartialEq)]
pub struct Endpoint {
    pub node: NodeRef,
    pub letter: String,
    pub path: PathBuf,
    pub text: String,
}

/// A suggested match between nodes of one label in two stores.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub label: String,
    pub left: Endpoint,
    pub right: Endpoint,
    /// Cosine similarity of the two vectors.
    pub score: f64,
    pub model: &'static str,
}

impl Approval {
    /// Blocking. Embed exactly the disclosed texts, then suggest each
    /// candidate's nearest node of its label in every other store, highest
    /// score first.
    pub fn suggest(
        self,
        client: &dyn ModelClient,
        cancel: &CancelToken,
    ) -> Result<Vec<Suggestion>, String> {
        let Disclosure {
            model, mut stores, ..
        } = self.0;
        for candidate in stores.iter_mut().flat_map(|s| &mut s.candidates) {
            if candidate.vector.is_none() {
                let embedding = embed_text(client, model, &candidate.text, cancel)?;
                candidate.vector = Some(embedding.vector.iter().map(|&v| f64::from(v)).collect());
            }
        }
        let mut seen = BTreeSet::new();
        let mut suggestions = Vec::new();
        for (s, from) in stores.iter().enumerate() {
            for (t, to) in stores.iter().enumerate().filter(|(t, _)| *t != s) {
                for a in &from.candidates {
                    let best = to
                        .candidates
                        .iter()
                        .filter(|b| b.label == a.label)
                        .filter_map(|b| Some((b, cosine(a.vector.as_ref()?, b.vector.as_ref()?)?)))
                        .max_by(|x, y| x.1.total_cmp(&y.1));
                    let Some((b, score)) = best else { continue };
                    let ((left, l), (right, r)) = if s < t {
                        ((from, a), (to, b))
                    } else {
                        ((to, b), (from, a))
                    };
                    if seen.insert((l.node.store, l.node.id, r.node.store, r.node.id)) {
                        suggestions.push(Suggestion {
                            label: a.label.clone(),
                            left: endpoint(left, l),
                            right: endpoint(right, r),
                            score,
                            model,
                        });
                    }
                }
            }
        }
        suggestions.sort_by(|x, y| y.score.total_cmp(&x.score));
        Ok(suggestions)
    }
}

fn endpoint(store: &StoreCandidates, candidate: &Candidate) -> Endpoint {
    Endpoint {
        node: candidate.node,
        letter: store.letter.clone(),
        path: store.path.clone(),
        text: candidate.text.clone(),
    }
}

fn cosine(a: &[f64], b: &[f64]) -> Option<f64> {
    if a.len() != b.len() {
        return None;
    }
    let dot: f64 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norms =
        a.iter().map(|x| x * x).sum::<f64>().sqrt() * b.iter().map(|x| x * x).sum::<f64>().sqrt();
    (norms > 0.).then(|| dot / norms)
}

/// Accept all above a threshold: exactly the suggestions scoring at least it.
pub fn accept_above(suggestions: &[Suggestion], threshold: f64) -> Vec<Suggestion> {
    suggestions
        .iter()
        .filter(|s| s.score >= threshold)
        .cloned()
        .collect()
}

impl Suggestion {
    /// The match to add to [`Plan::matches`].
    pub fn pair(&self) -> (NodeRef, NodeRef) {
        (self.left.node, self.right.node)
    }

    /// The match to keep in settings, ends ordered by canonical path.
    pub fn accepted(&self, at: SystemTime) -> AcceptedMatch {
        let end = |e: &Endpoint| MatchEnd {
            path: StoreIdentity::from_path(&e.path, None).path,
            text: e.text.clone(),
            keys_json: None,
        };
        let (mut left, mut right) = (end(&self.left), end(&self.right));
        if right.path < left.path {
            std::mem::swap(&mut left, &mut right);
        }
        AcceptedMatch {
            label: self.label.clone(),
            left,
            right,
            score: self.score,
            model: self.model.into(),
            accepted_at: at,
        }
    }
}

/// Find kept matches again in fresh candidates, by canonical path, label and
/// compared text. Returns the matches found and those no longer found.
pub fn relocate(
    accepted: &[AcceptedMatch],
    stores: &[StoreCandidates],
) -> (Vec<(NodeRef, NodeRef)>, Vec<AcceptedMatch>) {
    let canonical: Vec<_> = stores
        .iter()
        .map(|s| StoreIdentity::from_path(&s.path, None).path)
        .collect();
    let find = |label: &str, end: &MatchEnd| {
        let store = canonical.iter().position(|p| *p == end.path)?;
        stores[store]
            .candidates
            .iter()
            .find(|c| c.label == label && c.text == end.text)
            .map(|c| c.node)
    };
    let mut found = Vec::new();
    let mut missing = Vec::new();
    for m in accepted {
        match (find(&m.label, &m.left), find(&m.label, &m.right)) {
            (Some(a), Some(b)) => found.push((a, b)),
            _ => missing.push(m.clone()),
        }
    }
    (found, missing)
}
