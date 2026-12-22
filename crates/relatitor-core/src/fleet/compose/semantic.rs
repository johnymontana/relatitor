//! Suggested semantic matches between composed stores (ADR-0028, ADR-0033).
//!
//! Each candidate's text is the `name` of a node of a composed label. One
//! OpenAI model embeds every candidate. Nothing is sent before the user
//! approves the [`Disclosure`], which lists every text, the model and the
//! store each text comes from: only an [`Approval`] built from it can make a
//! request, and it sends exactly the texts it lists.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use super::{
    AcceptedMatch, ComposeError, LabelFilter, MatchEnd, NAME_PROPERTY, NodeRef, Plan,
    ReviewedSource, paged, read_all,
};
use crate::engine::EngineSession;
use crate::explore::meaning::{UNSUPPORTED, embed_text, supported};
use crate::model::ModelClient;
use crate::result::Value;
use crate::session::{CancelToken, SessionError};
use crate::store::FileId;

/// Embedding requests in flight at once.
const EMBED_AT_ONCE: usize = 4;

/// One node whose name may be compared.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub node: NodeRef,
    pub label: String,
    pub text: String,
}

/// The candidates of one composed store.
#[derive(Clone, Debug)]
pub struct StoreCandidates {
    source: ReviewedSource,
    pub letter: String,
    pub path: PathBuf,
    pub candidates: Vec<Candidate>,
}

/// Blocking. Read the named nodes of each source's composed labels in one
/// snapshot per store, from the stores the preview admits: an excluded
/// store, one over the node cap among them, contributes no candidate.
pub fn candidates(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Vec<StoreCandidates>, ComposeError> {
    let reads = read_all(plan, settings, cancel, read_candidates)?;
    Ok(reads
        .into_iter()
        .zip(&plan.sources)
        .filter_map(|(read, source)| {
            let store = read.preview.store();
            Some(StoreCandidates {
                source: ReviewedSource::from(&source.row),
                letter: store.letter.clone(),
                path: store.path.clone(),
                candidates: read.admitted?.data,
            })
        })
        .collect())
}

fn read_candidates(
    engine: &mut dyn EngineSession,
    filter: &LabelFilter,
    store: usize,
    cancel: &CancelToken,
) -> Result<Vec<Candidate>, SessionError> {
    let statement = format!(
        "MATCH (n) WHERE {} UNWIND labels(n) AS l WITH n, l WHERE $all OR l IN $labels \
         RETURN id(n), l, n[$name] ORDER BY id(n), l",
        LabelFilter::on("n")
    );
    let mut params = filter.params();
    params.insert("name".into(), Value::String(NAME_PROPERTY.into()));
    let mut candidates = Vec::new();
    paged(engine, &statement, params, cancel, |row| {
        let [Value::Integer(id), Value::String(label), text] = row.as_slice() else {
            return Err(SessionError::Engine {
                message: "Unexpected row while reading match candidates.".into(),
            });
        };
        if let Value::String(text) = text
            && !text.trim().is_empty()
        {
            candidates.push(Candidate {
                node: NodeRef { store, id: *id },
                label: label.clone(),
                text: text.trim().to_owned(),
            });
        }
        Ok(())
    })?;
    Ok(candidates)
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
    /// Every text to embed, one request each, in the order listed: a few
    /// are in flight at once.
    pub texts: Vec<Disclosed>,
    stores: Vec<StoreCandidates>,
}

/// Describe what matching would send to the approved OpenAI `model`.
pub fn disclose(mut stores: Vec<StoreCandidates>, model: &str) -> Result<Disclosure, String> {
    let model = supported(model).ok_or_else(|| UNSUPPORTED.to_owned())?;
    // Candidate matching only compares equal labels across sources. Never
    // ask to send names which cannot possibly have a peer.
    let mut holders = BTreeMap::<String, BTreeSet<usize>>::new();
    for store in &stores {
        for c in &store.candidates {
            holders
                .entry(c.label.clone())
                .or_default()
                .insert(c.node.store);
        }
    }
    for store in &mut stores {
        store.candidates.retain(|c| holders[&c.label].len() >= 2);
    }
    stores.retain(|s| !s.candidates.is_empty());
    if stores.is_empty() {
        return Err("No named nodes share a label across two readable stores.".into());
    }
    let texts = stores
        .iter()
        .flat_map(|store| {
            store.candidates.iter().map(|candidate| Disclosed {
                letter: store.letter.clone(),
                path: store.path.clone(),
                label: candidate.label.clone(),
                text: candidate.text.clone(),
            })
        })
        .collect();
    Ok(Disclosure {
        model,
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
    file_id: Option<FileId>,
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
            model,
            stores,
            texts,
        } = self.0;
        // A review can stay open while a file is replaced. Refuse the
        // entire disclosure before starting any embedding worker.
        for store in &stores {
            store.source.verify().map_err(|e| e.to_string())?;
        }
        let mut embedded = embed_all(client, model, &texts, cancel)?.into_iter();
        let vectors: Vec<Vec<Vec<f64>>> = stores
            .iter()
            .map(|store| embedded.by_ref().take(store.candidates.len()).collect())
            .collect();
        let mut seen = BTreeSet::new();
        let mut suggestions = Vec::new();
        for (s, from) in stores.iter().enumerate() {
            for (t, to) in stores.iter().enumerate().filter(|(t, _)| *t != s) {
                for (a, va) in from.candidates.iter().zip(&vectors[s]) {
                    if cancel.is_cancelled() {
                        return Err(SessionError::Cancelled.to_string());
                    }
                    let best = to
                        .candidates
                        .iter()
                        .zip(&vectors[t])
                        .filter(|(b, _)| b.label == a.label)
                        .filter_map(|(b, vb)| Some((b, cosine(va, vb)?)))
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

/// Embed every disclosed text, at most [`EMBED_AT_ONCE`] at a time, and
/// return the vectors in the disclosed order. The first failure stops the
/// requests not yet sent.
fn embed_all(
    client: &dyn ModelClient,
    model: &str,
    texts: &[Disclosed],
    cancel: &CancelToken,
) -> Result<Vec<Vec<f64>>, String> {
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let mut done: Vec<(usize, Result<Vec<f64>, String>)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..EMBED_AT_ONCE.min(texts.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    while !failed.load(Ordering::Relaxed) && !cancel.is_cancelled() {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(disclosed) = texts.get(i) else { break };
                        let vector = embed_text(client, model, &disclosed.text, cancel)
                            .map(|e| e.vector.iter().map(|&v| f64::from(v)).collect());
                        failed.fetch_or(vector.is_err(), Ordering::Relaxed);
                        out.push((i, vector));
                    }
                    out
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| {
                w.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    if cancel.is_cancelled() {
        return Err(SessionError::Cancelled.to_string());
    }
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, vector)| vector).collect()
}

fn endpoint(store: &StoreCandidates, candidate: &Candidate) -> Endpoint {
    Endpoint {
        node: candidate.node,
        letter: store.letter.clone(),
        path: store.source.path.clone(),
        file_id: store.source.file_id,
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
    /// The match to keep in settings and add to [`Plan::matches`], ends
    /// ordered by canonical path.
    pub fn accepted(&self) -> AcceptedMatch {
        let end = |e: &Endpoint| MatchEnd {
            path: e.path.clone(),
            text: e.text.clone(),
            file_id: e.file_id,
        };
        let (mut left, mut right) = (end(&self.left), end(&self.right));
        if right.path < left.path {
            std::mem::swap(&mut left, &mut right);
        }
        AcceptedMatch {
            label: self.label.clone(),
            left,
            right,
        }
    }
}

#[test]
fn accepting_above_a_threshold_keeps_exactly_the_scores_at_or_above_it() {
    let end = |store, text: &str| Endpoint {
        node: NodeRef { store, id: 0 },
        letter: String::new(),
        path: PathBuf::new(),
        text: text.into(),
        file_id: None,
    };
    let all = [0.95, 0.86, 0.85, 0.5].map(|score| Suggestion {
        label: "Concept".into(),
        left: end(0, "a"),
        right: end(1, "b"),
        score,
        model: "text-embedding-3-small",
    });
    let scores = |t| {
        accept_above(&all, t)
            .iter()
            .map(|s| s.score)
            .collect::<Vec<_>>()
    };
    assert_eq!(scores(0.86), [0.95, 0.86]);
    assert_eq!(scores(0.0), [0.95, 0.86, 0.85, 0.5]);
    assert!(scores(0.99).is_empty());
}
