//! Issue #32: the `vectors` fixture reads as vectors with the right badges.
//!
//! Items 0 to 17 are dense and not normalized, item 18 is sparse (one value of
//! eight) and item 19 is all zero, in both `embedding` (`VECTOR<FLOAT32>(8)`)
//! and `embeddingList` (the same values as `LIST<FLOAT>`). The test skips with
//! a message when the fixture has not been built (`scripts/build-fixtures.sh`),
//! unless `RELATITOR_REQUIRE_FIXTURES=1`.

mod support;

use relatitor_core::engine::RelateEngine;
use relatitor_core::result::{Value, VectorCoordinateType};
use relatitor_core::session::{Location, Params, RunOptions, Session};
use relatitor_core::vectors::{
    VectorBadge, VectorData, VectorStorage, badges, identical_pairs, summary,
};

#[test]
fn the_vectors_fixture_has_dense_sparse_and_all_zero_vectors() {
    let Some(path) = support::fixture("vectors") else {
        return;
    };
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path))
        .expect("open the fixture read-only");
    let result = session
        .run(
            "MATCH (i:Item) RETURN i.id AS id, i.embedding AS embedding, \
             i.embeddingList AS list ORDER BY i.id LIMIT 20",
            Params::new(),
            RunOptions::default(),
        )
        .wait()
        .expect("read the items");
    assert_eq!(result.rows.len(), 20);
    for row in &result.rows {
        let [Value::Integer(id), embedding, list] = row.as_slice() else {
            panic!("unexpected row {row:?}");
        };
        let expected: &[VectorBadge] = match id {
            0..=17 => &[VectorBadge::NotNormalized],
            18 => &[VectorBadge::Sparse],
            19 => &[VectorBadge::AllZero],
            other => panic!("unexpected item {other}"),
        };
        let vector = VectorData::from_value(embedding).expect("embedding is a vector");
        assert_eq!(
            vector.storage,
            VectorStorage::Vector(VectorCoordinateType::Float32)
        );
        let listed = VectorData::from_value(list).expect("embeddingList is a vector");
        assert_eq!(listed.storage, VectorStorage::List);
        for data in [&vector, &listed] {
            assert_eq!(data.dimension(), 8, "item {id}");
            let s = summary(&data.values);
            assert_eq!(badges(&s, None), expected, "item {id}, {:?}", data.storage);
            assert_eq!(
                badges(&s, Some(8)),
                expected,
                "the index is 8 dimensions: item {id}"
            );
            let wrong = badges(&s, Some(16));
            assert_eq!(
                wrong.last(),
                Some(&VectorBadge::WrongDimension {
                    expected: 16,
                    found: 8
                }),
                "item {id}"
            );
        }
        // The two properties hold the same values. FLOAT32 rounds some of the
        // list's values, so compare at that precision.
        let rounded: Vec<f64> = listed.values.iter().map(|&v| v as f32 as f64).collect();
        assert_eq!(vector.values, rounded, "item {id}");
        if listed.values == vector.values {
            assert_eq!(
                identical_pairs(&[("embedding", embedding), ("embeddingList", list)]),
                [("embedding", "embeddingList")]
            );
        }
    }
}
