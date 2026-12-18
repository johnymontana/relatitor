//! Suggested semantic matches between composed stores (ADR-0028, ADR-0033).
//!
//! Each candidate's text is the `name` of a node of a composed label. One
//! OpenAI model embeds every candidate. Nothing is sent before the user
//! approves the [`Disclosure`], which lists every text, the model and the
//! store each text comes from: only an [`Approval`] built from it can make a
//! request, and it sends exactly the texts it lists.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::super::{
    context::source_letters,
    read::{Event, Reads, wait},
};
use super::{NAME_PROPERTY, NodeRef, PAGE, Plan, filter};
use crate::engine::EngineSession;
use crate::explore::meaning::{UNSUPPORTED, embed_text, supported};
use crate::model::ModelClient;
use crate::result::Value;
use crate::session::{CancelToken, Params, RunOptions, SessionError};
use crate::settings::{AcceptedMatch, MatchEnd, StoreIdentity};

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
    pub letter: String,
    pub path: PathBuf,
    pub candidates: Vec<Candidate>,
}

/// Blocking. Read the named nodes of each source's composed labels in one
/// snapshot per store.
pub fn candidates(
    plan: &Plan,
    settings: Option<&Path>,
    cancel: &CancelToken,
) -> Result<Vec<StoreCandidates>, String> {
    let rows: Vec<_> = plan.sources.iter().map(|s| s.row.clone()).collect();
    let labels: Vec<_> = plan.sources.iter().map(|s| s.labels.clone()).collect();
    let reads = Reads::start_jobs(
        &rows,
        settings,
        |_| Ok(()),
        move |i, session, cancel| {
            let labels = labels[i].clone();
            let pending =
                session.submit(move |engine, cancel| read_store(engine, i, &labels, cancel));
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
            let candidates = result
                .unwrap_or(Err(SessionError::Cancelled))
                .map_err(|e| format!("{}: {e}", row.name()))?;
            Ok(StoreCandidates {
                letter: source_letters(i),
                path: row.path.clone(),
                candidates,
            })
        })
        .collect()
}

fn read_store(
    engine: &mut dyn EngineSession,
    store: usize,
    labels: &BTreeSet<String>,
    cancel: &CancelToken,
) -> Result<Vec<Candidate>, SessionError> {
    let options = RunOptions::background();
    let statement = format!(
        "MATCH (n) WHERE {} UNWIND labels(n) AS l WITH n, l WHERE $all OR l IN $labels \
         RETURN id(n), l, n[$name] ORDER BY id(n), l SKIP $offset LIMIT $limit",
        filter("n")
    );
    let mut candidates = Vec::new();
    let mut offset = 0;
    loop {
        let params = Params::from([
            ("all".into(), Value::Boolean(labels.is_empty())),
            (
                "labels".into(),
                Value::List(labels.iter().cloned().map(Value::String).collect()),
            ),
            ("name".into(), Value::String(NAME_PROPERTY.into())),
            ("offset".into(), Value::Integer(offset)),
            ("limit".into(), Value::Integer(PAGE)),
        ]);
        let rows = engine.run(&statement, &params, &options, cancel)?.rows;
        let count = rows.len() as i64;
        for row in rows {
            let [Value::Integer(id), Value::String(label), text] = row.as_slice() else {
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
                label: label.clone(),
                text: text.trim().to_owned(),
            });
        }
        if count < PAGE {
            break;
        }
        offset += PAGE;
    }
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
    /// Every text to embed, in the order sent: one request each.
    pub texts: Vec<Disclosed>,
    stores: Vec<StoreCandidates>,
}

/// Describe what matching would send to the approved OpenAI `model`.
pub fn disclose(stores: Vec<StoreCandidates>, model: &str) -> Result<Disclosure, String> {
    let model = supported(model).ok_or_else(|| UNSUPPORTED.to_owned())?;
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
        let Disclosure { model, stores, .. } = self.0;
        let mut vectors: Vec<Vec<Vec<f64>>> = Vec::new();
        for store in &stores {
            let mut embedded = Vec::new();
            for candidate in &store.candidates {
                let embedding = embed_text(client, model, &candidate.text, cancel)?;
                embedded.push(embedding.vector.iter().map(|&v| f64::from(v)).collect());
            }
            vectors.push(embedded);
        }
        let mut seen = BTreeSet::new();
        let mut suggestions = Vec::new();
        for (s, from) in stores.iter().enumerate() {
            for (t, to) in stores.iter().enumerate().filter(|(t, _)| *t != s) {
                for (a, va) in from.candidates.iter().zip(&vectors[s]) {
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
    /// The match to keep in settings and add to [`Plan::matches`], ends
    /// ordered by canonical path.
    pub fn accepted(&self, at: SystemTime) -> AcceptedMatch {
        let end = |e: &Endpoint| MatchEnd {
            path: StoreIdentity::from_path(&e.path, None).path,
            text: e.text.clone(),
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
