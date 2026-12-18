//! Search by meaning (#93, ADR-0028). Read model metadata and the index
//! dimension locally. Only after the user submits text does the model client
//! see a canonical OpenAI model id and that text. The session never waits
//! for a network call.
use std::sync::Arc;

use crate::engine::{EngineSession, ontology::CustomValue};
use crate::{
    catalog::{VECTOR_INDEX_OPTIONS, declared_dimensions},
    cypher::quote_name,
    inspect::similar::{
        DEFAULT_NEIGHBOURS, SimilarRequest, SimilarSearch, SimilarSource, VectorIndexChoice,
    },
    model::{Embedding, ModelClient, ModelError},
    ontology::{self, Document, StoredDocument},
    result::Value,
    session::{CancelToken, Params, Pending, RunOptions, Session, SessionError},
};

pub const MODELS: [&str; 3] = [
    "text-embedding-3-small",
    "text-embedding-3-large",
    "text-embedding-ada-002",
];
pub const UNSUPPORTED: &str =
    "This embedding model is unsupported. Select a node to use Find similar without a model.";

const SEMANTIC: &str = "CALL db.index.vector.queryNodes($index, $k, $vector) YIELD node, score \
RETURN node, score ORDER BY score DESC, id(node) LIMIT $k";
pub(crate) const NO_DIMENSION: &str =
    "The vector index has no declared dimension. Select a node to use Find similar.";
pub(crate) const CONFLICT: &str =
    "These vectors name different embedding models. Select a node to use Find similar.";
const KEYS: [&str; 2] = ["embedding_model", "embeddingModel"];

/// The only model ids the client may send. Never forward untrusted metadata.
pub fn supported(name: &str) -> Option<&'static str> {
    let name = name.trim();
    let name = name
        .strip_prefix("openai/")
        .or_else(|| name.strip_prefix("openai:"))
        .unwrap_or(name);
    MODELS.into_iter().find(|m| *m == name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Ontology,
    Property,
    Remembered,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub index: String,
    pub dimension: usize,
    /// If absent, ask the person which model created these vectors.
    pub model: Option<(String, Source)>,
}

fn unsupported(message: &str) -> SessionError {
    SessionError::Unsupported {
        message: message.into(),
    }
}

pub(crate) fn model_in_document(
    doc: &Document,
    choice: &VectorIndexChoice,
) -> Result<Option<String>, SessionError> {
    let model = doc.model();
    // A property declaration wins over a node declaration, then a graph default.
    let node = model
        .nodes
        .values()
        .find(|node| node.labels.identifier.as_deref() == Some(&choice.label));
    let property = node.and_then(|node| node.properties.get(&choice.property));
    for map in [
        property.map(|p| &p.extensions.custom),
        node.map(|n| &n.extensions.custom),
        Some(&model.extensions.custom),
    ]
    .into_iter()
    .flatten()
    {
        let mut declared = None;
        for value in KEYS.into_iter().filter_map(|key| map.get(key)) {
            let CustomValue::String(name) = value else {
                return Err(unsupported(UNSUPPORTED));
            };
            let name = name.trim();
            if name.is_empty() {
                return Err(unsupported(UNSUPPORTED));
            }
            if declared.is_some_and(|old| old != name) {
                return Err(unsupported(CONFLICT));
            }
            declared = Some(name);
        }
        if let Some(name) = declared {
            return Ok(Some(name.to_owned()));
        }
    }
    Ok(None)
}

/// A model declaration applies only to nodes that have the indexed property.
/// Read at most two distinct names. Contradictory declarations cannot safely
/// determine which model to send text to.
fn model_statement(label: &str) -> String {
    format!(
        "MATCH (n:{}) WHERE n[$property] IS NOT NULL \
UNWIND $keys AS key WITH n[key] AS model WHERE model IS NOT NULL \
RETURN DISTINCT model LIMIT $limit",
        quote_name(label)
    )
}

pub fn resolve(
    session: &Session,
    choice: VectorIndexChoice,
    remembered: Option<String>,
    options: RunOptions,
) -> Pending<Target> {
    let preview = session.ontology_preview();
    session.submit(move |engine, cancel| {
        let options = RunOptions {
            safe_mode: None,
            ..options.as_background()
        };
        let dimensions = read_dimensions(engine, &options, cancel)?;
        let dimension = dimension(&dimensions, &choice)?;
        let document = ontology::read_document(engine, &options, cancel, preview)?;
        resolve_target(
            engine, cancel, &options, choice, dimension, &document, remembered,
        )
    })
}

pub(crate) fn dimensions(session: &Session) -> Pending<Vec<(String, u32)>> {
    session.submit(|engine, cancel| read_dimensions(engine, &RunOptions::background(), cancel))
}

fn read_dimensions(
    engine: &mut dyn EngineSession,
    options: &RunOptions,
    cancel: &CancelToken,
) -> Result<Vec<(String, u32)>, SessionError> {
    let indexes = engine.run(VECTOR_INDEX_OPTIONS, &Params::new(), options, cancel)?;
    declared_dimensions(&indexes)
}

pub(crate) fn dimension(
    dimensions: &[(String, u32)],
    choice: &VectorIndexChoice,
) -> Result<usize, SessionError> {
    dimensions
        .iter()
        .find(|(name, _)| *name == choice.index)
        .map(|(_, n)| *n as usize)
        .filter(|n| *n > 0)
        .ok_or_else(|| unsupported(NO_DIMENSION))
}

pub(crate) fn resolve_observed(
    session: &Session,
    choice: VectorIndexChoice,
    dimension: usize,
    document: Arc<StoredDocument>,
    remembered: Option<String>,
) -> Pending<Target> {
    session.submit(move |engine, cancel| {
        resolve_target(
            engine,
            cancel,
            &RunOptions::background(),
            choice,
            dimension,
            &document,
            remembered,
        )
    })
}

fn resolve_target(
    engine: &mut dyn EngineSession,
    cancel: &CancelToken,
    options: &RunOptions,
    choice: VectorIndexChoice,
    dimension: usize,
    document: &StoredDocument,
    remembered: Option<String>,
) -> Result<Target, SessionError> {
    let mut target = Target {
        index: choice.index.clone(),
        dimension,
        model: None,
    };
    match document {
        StoredDocument::Valid(doc) => {
            if let Some(name) = model_in_document(doc, &choice)? {
                target.model = Some((name, Source::Ontology));
                return Ok(target);
            }
        }
        StoredDocument::Invalid { .. } => {
            return Err(unsupported(
                "The ontology could not be read. Check it in Ontology.",
            ));
        }
        StoredDocument::Absent | StoredDocument::PreviewDisabled => {}
    }
    if cancel.is_cancelled() {
        return Err(SessionError::Cancelled);
    }
    let params = Params::from([
        ("property".into(), Value::String(choice.property.clone())),
        (
            "keys".into(),
            Value::List(KEYS.map(|key| Value::String(key.into())).into()),
        ),
        ("limit".into(), Value::Integer(2)),
    ]);
    let data = engine.run(&model_statement(&choice.label), &params, options, cancel)?;
    target.model = match data.rows.as_slice() {
        [] => remembered.map(|m| (m, Source::Remembered)),
        [row] => match row.as_slice() {
            [Value::String(name)] if !name.trim().is_empty() => {
                Some((name.trim().to_owned(), Source::Property))
            }
            _ => return Err(unsupported(UNSUPPORTED)),
        },
        _ => return Err(unsupported(CONFLICT)),
    };
    Ok(target)
}

impl Target {
    /// Call from a background worker after explaining what is sent. A failed
    /// validation cannot produce a request for the index.
    pub fn embed(
        &self,
        client: &dyn ModelClient,
        text: &str,
        cancel: &CancelToken,
    ) -> Result<SimilarRequest, String> {
        let Some((name, _)) = &self.model else {
            return Err("Choose the model that created these vectors.".into());
        };
        let embedding = embed_text(client, name, text, cancel)?;
        self.request(&embedding)
    }

    /// Fleet shares a response across indexes with the same model. Each
    /// index still requires its own dimension check before a local scan.
    pub(crate) fn request(&self, embedding: &Embedding) -> Result<SimilarRequest, String> {
        let n = embedding.vector.len();
        if n != self.dimension {
            let model = self
                .model
                .as_ref()
                .and_then(|(name, _)| supported(name))
                .unwrap_or("The model");
            return Err(format!(
                "{model} returned {n} dimensions. The index requires {}. Check the embedding model. No search ran.",
                self.dimension
            ));
        }
        if embedding.vector.iter().any(|v| !v.is_finite())
            || embedding.vector.iter().all(|v| *v == 0.)
        {
            return Err("The model returned an invalid or all-zero vector. No search ran.".into());
        }
        Ok(SimilarRequest {
            search: SimilarSearch {
                index: self.index.clone(),
                source: SimilarSource::Meaning,
            },
            statement: SEMANTIC,
            params: Params::from([
                ("index".into(), Value::String(self.index.clone())),
                ("k".into(), Value::Integer(DEFAULT_NEIGHBOURS as i64)),
                (
                    "vector".into(),
                    Value::List(
                        embedding
                            .vector
                            .iter()
                            .map(|&v| Value::Float(f64::from(v)))
                            .collect(),
                    ),
                ),
            ]),
            count: DEFAULT_NEIGHBOURS,
        })
    }
}

pub(crate) fn embed_text(
    client: &dyn ModelClient,
    model: &str,
    text: &str,
    cancel: &CancelToken,
) -> Result<Embedding, String> {
    let model = supported(model).ok_or_else(|| UNSUPPORTED.to_owned())?;
    if text.trim().is_empty() {
        return Err("Type something to search for.".into());
    }
    if cancel.is_cancelled() {
        return Err(ModelError::Cancelled.to_string());
    }
    let embedding = client
        .embed(model, text, cancel)
        .map_err(|e| e.to_string())?;
    if cancel.is_cancelled() {
        return Err(ModelError::Cancelled.to_string());
    }
    Ok(embedding)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{Embedding, RecordedClient, RecordedReply},
        ontology::PINNED_SCHEMA_URI,
    };

    #[test]
    fn model_is_scoped_to_vector_property_and_label() {
        let yaml = format!(
            "schema: {PINNED_SCHEMA_URI}\nversion: '1'\nid: items\nnodes:\n  item:\n    label: Item\n    properties:\n      vec:\n        type: VECTOR<FLOAT32>\n        dimension: 8\n        extensions:\n          custom:\n            embedding_model: openai/text-embedding-3-small\n"
        );
        let mut choice = VectorIndexChoice {
            index: "idx".into(),
            property: "vec".into(),
            label: "Item".into(),
        };
        let name = model_in_document(&Document::parse(&yaml).unwrap(), &choice)
            .unwrap()
            .unwrap();
        assert_eq!(supported(&name), Some(MODELS[0]));
        let conflict = format!("{yaml}            embeddingModel: text-embedding-3-large\n");
        assert!(
            matches!(model_in_document(&Document::parse(conflict).unwrap(), &choice),Err(SessionError::Unsupported{message}) if message==CONFLICT)
        );
        choice.property = "another".into();
        assert_eq!(
            model_in_document(&Document::parse(&yaml).unwrap(), &choice).unwrap(),
            None
        );
        choice.property = "vec".into();
        choice.label = "Other".into();
        assert_eq!(
            model_in_document(&Document::parse(&yaml).unwrap(), &choice).unwrap(),
            None
        );
    }

    #[test]
    fn unsupported_does_not_send_text_and_mismatch_never_yields_an_index_request() {
        let client = RecordedClient::new([RecordedReply::Embedding(Embedding {
            vector: vec![1.; 3],
            usage: Default::default(),
        })]);
        let mut target = Target {
            index: "i".into(),
            dimension: 8,
            model: Some(("unknown".into(), Source::Property)),
        };
        let cancel = CancelToken::new();
        assert_eq!(
            target.embed(&client, "abc", &cancel).unwrap_err(),
            UNSUPPORTED
        );
        assert!(client.take_requests().is_empty());
        target.model = Some((MODELS[0].into(), Source::Remembered));
        let error = target.embed(&client, "abc", &cancel).unwrap_err();
        assert!(error.contains("3 dimensions") && error.contains("requires 8"));
        cancel.cancel();
        assert!(target.embed(&client, "abc", &cancel).is_err());
        assert_eq!(client.take_requests().len(), 1);
    }
}
