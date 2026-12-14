//! Search by meaning uses a recorded embedding, then a real Relate vector index.
mod support;

use relatitor_core::{
    engine::RelateEngine,
    explore::meaning::{MODELS, Source, resolve},
    inspect::similar::{VectorIndexChoice, find_similar},
    model::{Embedding, RecordedClient, RecordedReply, RecordedRequest},
    ontology::{self, ConfirmedEdit, Document, PINNED_SCHEMA_URI},
    result::Value,
    session::{CancelToken, Location, RunOptions, Session},
};

fn choice() -> VectorIndexChoice {
    VectorIndexChoice {
        index: "item_embedding".into(),
        label: "Item".into(),
        property: "embedding".into(),
    }
}

#[test]
fn only_typed_text_is_embedded_then_the_real_index_ranks_hits() {
    let Some(path) = support::fixture_rl("vectors") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let options = RunOptions::background();
    let target = resolve(&session, choice(), None, options).wait().unwrap();
    assert_eq!(target.model, None);
    assert_eq!(target.dimension, 8);
    let target = resolve(&session, choice(), Some(MODELS[0].into()), options)
        .wait()
        .unwrap();
    assert_eq!(target.model, Some((MODELS[0].into(), Source::Remembered)));
    let client = RecordedClient::new([RecordedReply::Embedding(Embedding {
        vector: vec![0., 0., 0., 1., 0., 0., 0., 0.],
        usage: Default::default(),
    })]);
    let text = "coastal redwoods";
    let request = target.embed(&client, text, &CancelToken::new()).unwrap();
    assert!(
        client.take_requests()
            == [RecordedRequest::Embedding {
                model: MODELS[0].into(),
                text: text.into()
            }]
    );
    let hits = find_similar(&session, &request, options).wait().unwrap();
    assert_eq!(hits.len(), 10);
    assert!(hits.windows(2).all(|p| p[0].score >= p[1].score));
    assert_eq!(hits[0].node.properties["id"], Value::Integer(18));
}

#[test]
fn stored_model_precedes_saved_choice_and_ontology_precedes_property() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("named.rl");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        let mut conn = db.connect().unwrap();
        conn.query("CREATE VECTOR INDEX item_embedding FOR (i:Item) ON (i.embedding) OPTIONS {indexConfig:{`vector.dimensions`: 8, `vector.similarity_function`:'cosine'}}").unwrap();
        conn.query("CREATE (:Item {embedding: vector([1.0,2.0,3.0,4.0,5.0,6.0,7.0,8.0],8,FLOAT32), embeddingModel:'text-embedding-3-small'})").unwrap();
        conn.query("CREATE (:Item {embeddingModel:'not indexed'})")
            .unwrap();
        db.checkpoint().unwrap();
    }
    let options = RunOptions::background();
    let read = || {
        let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
        resolve(&session, choice(), Some(MODELS[2].into()), options)
            .wait()
            .unwrap()
    };
    assert_eq!(read().model, Some((MODELS[0].into(), Source::Property)));
    let yaml = format!(
        "schema: {PINNED_SCHEMA_URI}\nversion: '1'\nid: items\nextensions:\n  custom:\n    embedding_model: text-embedding-3-large\n"
    );
    let doc = Document::parse(yaml).unwrap();
    ontology::commit(&path, None, ConfirmedEdit::Save(&doc), options).unwrap();
    assert_eq!(read().model, Some((MODELS[1].into(), Source::Ontology)));
}
