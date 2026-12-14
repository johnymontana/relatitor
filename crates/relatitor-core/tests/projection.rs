//! Projection reads exercise the actual Relate vector and list representations.
mod support;

use relatitor_core::{
    engine::RelateEngine,
    explore::projection::{Progress, Property, project},
    session::{Location, RunOptions, Session},
};
use std::sync::mpsc;

#[test]
fn the_same_vectors_as_a_list_or_a_native_vector_project_the_same_way() {
    let Some(path) = support::fixture_rl("vectors") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let read = |name: &str| {
        let (tx, rx) = mpsc::channel();
        let property = Property {
            label: "Item".into(),
            name: name.into(),
            dimension: 8,
        };
        let plot = project(&session, property, RunOptions::default(), move |step| {
            tx.send(step).unwrap()
        })
        .wait()
        .unwrap();
        let events: Vec<_> = rx.try_iter().collect();
        assert_eq!(events.first(), Some(&Progress::Reading { examined: 20 }));
        assert_eq!(events.last(), Some(&Progress::Complete));
        assert_eq!(plot.skipped_zero, 1);
        assert_eq!(plot.points.len(), 19);
        assert!(!plot.sampled());
        plot
    };
    let vectors = read("embedding");
    let lists = read("embeddingList");
    assert_eq!(vectors, read("embedding"));
    for (a, b) in vectors.points.iter().zip(lists.points) {
        assert_eq!(a.id, b.id);
        // FLOAT32 storage rounds the source values before projection.
        assert!((a.x.abs() - b.x.abs()).abs() < 1e-4);
        assert!((a.y.abs() - b.y.abs()).abs() < 1e-4);
    }
}

#[test]
fn ordered_pages_include_each_node_once_and_stop_at_the_initial_limit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("batch");
    {
        let db = relate::Database::open_with(
            path.to_str().unwrap(),
            relate::OpenOptions::with_mode(relate::OpenMode::Writable),
        )
        .unwrap();
        db.connect().unwrap().query("UNWIND range(1, 1025) AS i CREATE (:Item {v: [toFloat(i),1.0,2.0,3.0,4.0,5.0,6.0,7.0]})").unwrap();
        db.checkpoint().unwrap();
    }
    let session = Session::open_snapshot(&RelateEngine, &Location::path(path)).unwrap();
    let (tx, rx) = mpsc::channel();
    let property = Property {
        label: "Item".into(),
        name: "v".into(),
        dimension: 8,
    };
    let plot = project(&session, property, RunOptions::default(), move |step| {
        if let Progress::Reading { examined } = step {
            tx.send(examined).unwrap();
        }
    })
    .wait()
    .unwrap();
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [512, 1024, 1025]);
    assert_eq!(plot.points.len(), 1025);
    assert!(plot.points.windows(2).all(|p| p[0].id < p[1].id));
}
