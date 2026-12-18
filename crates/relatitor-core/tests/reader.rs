//! Source Reader against the real fixture and a custom mapping.
mod support;
use relatitor_core::{
    edit::{Change, Stage},
    engine::RelateEngine,
    explore::reader::{self, MatchBy},
    session::{Location, RunOptions, Session},
    settings::DocumentMapping,
};

fn roles() -> DocumentMapping {
    DocumentMapping {
        document_label: "Document".into(),
        chunk_label: "Chunk".into(),
        chunk_to_document: "FROM_DOCUMENT".into(),
        next_chunk: "NEXT_CHUNK".into(),
        chunk_to_entity: "FROM_CHUNK".into(),
    }
}

#[test]
fn ordered_chunks_unmatched_entities_and_staged_corrections() {
    let Some(path) = support::fixture_rl("document") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let read = || {
        reader::load(&session, roles(), None, RunOptions::background())
            .wait()
            .unwrap()
    };
    let library = read();
    assert_eq!(library.documents.len(), 1);
    let source = &library.documents[0];
    assert_eq!(source.title, "Notes on a river survey");
    assert_eq!(source.chunks.len(), 10);
    assert!(source.chunks[0].text.contains("north bridge"));
    assert!(source.chunks[9].text.contains("estuary"));
    assert_eq!(
        source
            .chunks
            .iter()
            .map(|c| c.entities.len())
            .sum::<usize>(),
        14
    );
    let first = &source.chunks[0];
    let (matches, absent) = reader::highlights(first);
    assert_eq!(&first.text[matches[0].bytes.clone()], "north bridge");
    assert!(absent.is_empty());
    let second = &source.chunks[1];
    let (matches, absent) = reader::highlights(second);
    assert!(matches.is_empty());
    assert_eq!(second.name(absent[0]), Some("river"));
    let summary = second.extraction(None);
    assert_eq!(summary.mentions, 0);
    assert!(summary.located.is_empty());
    assert_eq!(summary.unlocated, ["river (Waterway)"]);
    let c = &source.chunks[2];
    for by in [MatchBy::Position, MatchBy::Text] {
        let copy = read();
        let (_, found) = source.anchor(second).locate(&copy, by).unwrap();
        assert_eq!(found.extraction(Some(second)), summary);
        assert_eq!(source.anchor(c).locate(&copy, by).unwrap().1.id, c.id);
    }
    let filter = relatitor_core::explore::filter::Filter {
        equals: Some(relatitor_core::explore::filter::PropertyEquals {
            property: "index".into(),
            value: relatitor_core::result::Value::Integer(2),
        }),
        ..relatitor_core::explore::filter::Filter::label("Chunk")
    };
    let subset = reader::load(&session, roles(), Some(filter), RunOptions::background())
        .wait()
        .unwrap();
    assert_eq!(subset.documents[0].chunks.len(), 1);
    assert_eq!(subset.documents[0].chunks[0].position, 2);
    let mut stage = Stage::default();
    reader::unlink(&mut stage, &c.entities[0]).unwrap();
    assert!(matches!(
        stage.changes().next(),
        Some(Change::DeleteRelationship { .. })
    ));
    assert!(reader::unlink(&mut stage, &c.entities[0]).is_err());
    let changes = reader::Corrections::new(&stage);
    let mill = c.entities[0].id;
    let river = c.entities[1].id;
    assert!(changes.merge_targets(source, mill).is_none());
    let targets = changes.merge_targets(source, river).unwrap();
    assert!(!targets.iter().any(|(_, id)| [mill, river].contains(id)));
    assert!(targets.iter().any(|(_, id)| *id == first.entities[0].id));
    stage.undo();
    reader::rename(&mut stage, &c.entities[0], "Water mill").unwrap();
    assert!(matches!(stage.changes().next(),Some(Change::SetProperty{key,..}) if key=="name"));
    stage.undo();
    reader::merge(
        &session,
        c.entities[0].id,
        c.entities[1].id,
        RunOptions::background(),
    )
    .wait()
    .unwrap()
    .stage(&mut stage)
    .unwrap();
    assert_eq!(
        stage
            .changes()
            .filter(|c| matches!(c, Change::CreateRelationship { .. }))
            .count(),
        2
    );
    assert!(
        stage
            .changes()
            .any(|c| matches!(c, Change::DeleteNode { detach: false, .. }))
    );
    assert_eq!(read().documents[0].chunks[2].entities.len(), 2);
    assert!(stage.undo());
    assert!(stage.is_empty());
}

#[test]
fn chain_order_wins_over_ids_and_entity_relationships_are_kept() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("docs");
    {
        let db = relate::Database::open(path.to_str().unwrap()).unwrap();
        db.connect().unwrap().query("CREATE (d:Book {title:'Book'}), (b:Part {body:'Last', embedding:[0.0,1.0]}), (a:Part {body:'Lee met Sam', embedding:[1.0,0.0]}), (a)-[:OF]->(d), (b)-[:OF]->(d), (a)-[:NEXT]->(b), (l:Person {name:'Lee'})-[:SOURCE]->(a),(s:Person {name:'Sam'})-[:SOURCE]->(a),(l)-[:MET]->(s)").unwrap();
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let roles = DocumentMapping {
        document_label: "Book".into(),
        chunk_label: "Part".into(),
        chunk_to_document: "OF".into(),
        next_chunk: "NEXT".into(),
        chunk_to_entity: "SOURCE".into(),
    };
    let library = reader::load(&session, roles.clone(), None, RunOptions::background())
        .wait()
        .unwrap();
    let chunks = &library.documents[0].chunks;
    assert_eq!(chunks[0].text, "Lee met Sam");
    assert_eq!(chunks[1].text, "Last");
    assert_eq!(chunks[0].similarity(&chunks[1]), Some(0.5));
    assert_eq!(chunks[0].relationships[0].kind, "MET");
    // Only an explicit commit on this disposable custom fixture may write.
    let editor = session.enter_edit().unwrap();
    let mut stage = Stage::default();
    let a = chunks[0].entities[0].id;
    let b = chunks[0].entities[1].id;
    reader::merge(&editor, a, b, RunOptions::background())
        .wait()
        .unwrap()
        .stage(&mut stage)
        .unwrap();
    stage
        .commit(&editor, true, RunOptions::background(), None, None)
        .wait()
        .unwrap();
    let merged = reader::load(&editor, roles, None, RunOptions::background())
        .wait()
        .unwrap();
    let c = &merged.documents[0].chunks[0];
    assert_eq!(c.entities.len(), 1);
    assert_eq!(c.entities[0].id, b);
    assert_eq!(c.relationships[0].start, b);
    assert_eq!(c.relationships[0].end, b);
}
