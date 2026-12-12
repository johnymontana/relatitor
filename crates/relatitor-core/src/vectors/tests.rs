//! Unit tests for vector summaries, badges, grids, profiles and text.

use super::*;
use crate::result::VectorCoordinates;

fn floats(values: &[f64]) -> Value {
    Value::List(values.iter().map(|&v| Value::Float(v)).collect())
}

/// A unit vector of `n` values with `k` equal non-zero values at the start.
fn unit_with(n: usize, k: usize) -> Vec<f64> {
    let x = 1. / (k as f64).sqrt();
    (0..n).map(|i| if i < k { x } else { 0. }).collect()
}

#[test]
fn a_vector_value_is_a_vector() {
    let data = VectorData::from_value(&Value::Vector(Vector::float32(&[0.5, -1.]))).unwrap();
    assert_eq!(
        data.storage,
        VectorStorage::Vector(VectorCoordinateType::Float32)
    );
    assert_eq!(data.values, [0.5, -1.]);
    assert_eq!(data.type_name(), "VECTOR<FLOAT32>(2)");
}

#[test]
fn a_list_of_enough_floats_is_a_vector_and_a_short_one_is_not() {
    let eight = floats(&[0.1; 8]);
    let data = VectorData::from_value(&eight).expect("8 floats are a vector");
    assert_eq!(data.storage, VectorStorage::List);
    assert_eq!(data.type_name(), "LIST<FLOAT>(8)");
    assert!(VectorData::from_value(&floats(&[0.1; 3])).is_none());
    assert!(VectorData::from_value(&floats(&[0.1; MIN_LIST_VECTOR_LEN - 1])).is_none());
    let mut mixed: Vec<Value> = (0..10).map(|_| Value::Float(0.5)).collect();
    mixed[4] = Value::Integer(1);
    assert!(VectorData::from_value(&Value::List(mixed)).is_none());
    assert!(VectorData::from_value(&Value::List(vec![Value::Null; 10])).is_none());
    assert!(VectorData::from_value(&Value::Float(1.)).is_none());
}

#[test]
fn an_integer_vector_reads_as_numbers() {
    let vector = Vector {
        coordinate_type: VectorCoordinateType::Integer8,
        coordinates: VectorCoordinates::Integer(vec![1, -2, 3]),
    };
    let data = VectorData::from_vector(&vector);
    assert_eq!(data.values, [1., -2., 3.]);
    assert_eq!(data.type_name(), "VECTOR<INTEGER8>(3)");
    assert_eq!(raw_array(&data), "[1, -2, 3]");
}

#[test]
fn the_summary_counts_non_zero_values_and_the_norm() {
    let s = summary(&[3., 0., -4., 0.]);
    assert_eq!(s.dimension, 4);
    assert_eq!(s.non_zero, 2);
    assert!((s.norm - 5.).abs() < 1e-12);
    assert_eq!(s.clip, 4., "fewer than 100 values: the largest magnitude");
}

#[test]
fn the_clip_is_a_high_percentile_so_an_outlier_does_not_wash_out_the_rest() {
    let mut values: Vec<f64> = (0..1000).map(|i| ((i % 10) as f64 + 1.) / 10.).collect();
    values[500] = 1000.;
    let s = summary(&values);
    assert!(s.clip <= 1., "clip {} ignores the outlier", s.clip);
    assert!(s.clip >= 0.9);
    assert_eq!(scaled(1000., s.clip), 1.);
    assert_eq!(scaled(-1000., s.clip), -1.);
}

#[test]
fn a_sparse_vector_clips_on_its_non_zero_values() {
    let values = unit_with(1536, 16);
    let s = summary(&values);
    assert!((s.clip - 0.25).abs() < 1e-12);
    assert_eq!(scaled(values[0], s.clip), 1.);
}

#[test]
fn scaling_is_symmetric_around_zero_and_clamped() {
    for v in [0.1, 0.5, 0.99, 2., 1e9] {
        assert_eq!(scaled(v, 1.), -scaled(-v, 1.));
    }
    assert_eq!(scaled(0., 1.), 0.);
    assert_eq!(scaled(0.5, 2.), 0.25);
    assert_eq!(scaled(5., 2.), 1.);
    assert_eq!(scaled(f64::NAN, 1.), 0.);
    assert_eq!(scaled(f64::INFINITY, 1.), 0.);
    assert_eq!(scaled(0.5, 0.), 0.5, "a zero clip reads as 1");
    assert_eq!(scaled(0.5, f64::NAN), 0.5);
}

#[test]
fn values_that_are_not_finite_read_as_zero() {
    let s = summary(&[f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.]);
    assert_eq!(s.dimension, 4);
    assert_eq!(s.non_zero, 1);
    assert_eq!(s.norm, 1.);
    assert_eq!(s.clip, 1.);
    assert_eq!(badges(&s, None), [VectorBadge::Sparse]);
    let all_nan = summary(&[f64::NAN; 8]);
    assert_eq!(all_nan.norm, 0.);
    assert_eq!(all_nan.clip, 1.);
}

#[test]
fn a_dense_unit_vector_has_no_badge() {
    let s = summary(&unit_with(384, 384));
    assert!(badges(&s, None).is_empty());
    assert!(badges(&s, Some(384)).is_empty());
}

#[test]
fn a_sparse_vector_is_badged_sparse() {
    let s = summary(&unit_with(1536, 16));
    assert_eq!(badges(&s, None), [VectorBadge::Sparse]);
    // At the threshold, a quarter non-zero, it is still sparse; above, not.
    assert_eq!(
        badges(&summary(&unit_with(8, 2)), None),
        [VectorBadge::Sparse]
    );
    assert!(badges(&summary(&unit_with(8, 3)), None).is_empty());
}

#[test]
fn an_all_zero_vector_is_only_all_zero() {
    let s = summary(&[0.; 8]);
    assert_eq!(s.non_zero, 0);
    assert_eq!(s.clip, 1.);
    assert_eq!(badges(&s, None), [VectorBadge::AllZero]);
}

#[test]
fn a_vector_off_unit_length_is_not_normalized() {
    let values = unit_with(8, 8);
    assert!(badges(&summary(&values), None).is_empty());
    let values: Vec<f64> = values.iter().map(|v| v * 1.05).collect();
    assert_eq!(
        badges(&summary(&values), None),
        [VectorBadge::NotNormalized]
    );
    // Within the tolerance.
    let near: Vec<f64> = unit_with(8, 8).iter().map(|v| v * 1.004).collect();
    assert!(badges(&summary(&near), None).is_empty());
}

#[test]
fn the_index_dimension_is_checked_only_when_given() {
    let s = summary(&unit_with(8, 8));
    assert!(badges(&s, None).is_empty());
    assert!(badges(&s, Some(8)).is_empty());
    assert_eq!(
        badges(&s, Some(16)),
        [VectorBadge::WrongDimension {
            expected: 16,
            found: 8
        }]
    );
}

#[test]
fn empty_and_one_value_vectors_are_handled() {
    let empty = summary(&[]);
    assert_eq!((empty.dimension, empty.non_zero, empty.norm), (0, 0, 0.));
    assert!(badges(&empty, None).is_empty());
    assert_eq!(
        badges(&empty, Some(4)),
        [VectorBadge::WrongDimension {
            expected: 4,
            found: 0
        }]
    );
    assert_eq!(quilt_grid(0), (0, 0));
    assert!(profile(&[]).is_empty());

    let one = summary(&[1.]);
    assert!(badges(&one, None).is_empty());
    assert_eq!(quilt_grid(1), (1, 1));
    assert_eq!(profile(&[2.]), [2.]);
}

#[test]
fn badges_have_words_and_warnings_are_marked() {
    assert_eq!(VectorBadge::Sparse.label(), "Sparse");
    assert_eq!(VectorBadge::AllZero.label(), "All zero");
    assert_eq!(VectorBadge::NotNormalized.label(), "Not normalized");
    let wrong = VectorBadge::WrongDimension {
        expected: 1536,
        found: 384,
    };
    assert_eq!(wrong.label(), "Wrong dimension · 384, index expects 1536");
    assert!(wrong.is_warning());
    assert!(VectorBadge::AllZero.is_warning());
    assert!(!VectorBadge::Sparse.is_warning());
    assert!(!VectorBadge::NotNormalized.is_warning());
}

#[test]
fn the_quilt_is_24_by_16_for_384_and_48_by_32_for_1536() {
    assert_eq!(quilt_grid(384), (24, 16));
    assert_eq!(quilt_grid(1536), (48, 32));
    assert_eq!(quilt_grid(8), (4, 2));
}

#[test]
fn every_quilt_holds_its_values_with_less_than_a_row_to_spare() {
    for n in 1..=4096 {
        let (columns, rows) = quilt_grid(n);
        assert!(columns * rows >= n, "{n}: {columns} x {rows}");
        assert!(columns * (rows - 1) < n, "{n}: a whole empty row");
        assert!(columns >= rows, "{n}: wider than tall");
    }
}

#[test]
fn the_profile_has_96_bars_of_means() {
    let values: Vec<f64> = (0..1536).map(|i| (i / 16) as f64).collect();
    let bars = profile(&values);
    assert_eq!(bars.len(), PROFILE_BUCKETS);
    for (i, bar) in bars.iter().enumerate() {
        assert_eq!(*bar, i as f64);
    }
    // An uneven split still covers every value once.
    let ones = vec![1.; 1000];
    assert!(profile(&ones).iter().all(|&b| b == 1.));
    // Fewer values than buckets: one bar each, non-finite as zero.
    assert_eq!(profile(&[1., f64::NAN, -1.]), [1., 0., -1.]);
}

#[test]
fn comparison_counts_shared_non_zero_and_uses_the_rebounded_scale() {
    let a = [1., 0., 1., 0.];
    let same = compare(&a, &a).unwrap();
    assert_eq!(same.shared_non_zero, 2);
    assert!((same.similarity.unwrap() - 1.).abs() < 1e-12);

    let orthogonal = compare(&[1., 0.], &[0., 1.]).unwrap();
    assert_eq!(orthogonal.shared_non_zero, 0);
    assert!((orthogonal.similarity.unwrap() - 0.5).abs() < 1e-12);

    let opposite = compare(&[1., 2.], &[-1., -2.]).unwrap();
    assert!(opposite.similarity.unwrap().abs() < 1e-12);

    assert!(compare(&[1.], &[1., 2.]).is_none(), "dimensions differ");
    let zero = compare(&[0., 0.], &[1., 0.]).unwrap();
    assert_eq!(zero.similarity, None, "the zero vector has no direction");
}

#[test]
fn identical_vector_properties_are_found_across_storage_types() {
    let values = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
    let vector = Value::Vector(Vector {
        coordinate_type: VectorCoordinateType::Float64,
        coordinates: VectorCoordinates::Float(values.to_vec()),
    });
    let list = floats(&values);
    let other = floats(&[0.; 8]);
    let name = Value::String("x".into());
    let properties = [
        ("embedding", &vector),
        ("name", &name),
        ("embeddingList", &list),
        ("other", &other),
    ];
    assert_eq!(
        identical_pairs(&properties),
        [("embedding", "embeddingList")]
    );
    assert!(identical_pairs(&[("a", &vector), ("b", &other)]).is_empty());
}

#[test]
fn the_type_line_names_storage_dimension_non_zero_and_norm() {
    let data = VectorData {
        storage: VectorStorage::Vector(VectorCoordinateType::Float32),
        values: unit_with(1536, 16),
    };
    assert_eq!(
        type_line(&data, &summary(&data.values)),
        "VECTOR<FLOAT32>(1536) · 16 non-zero · norm 1.00"
    );
    let list = VectorData {
        storage: VectorStorage::List,
        values: vec![3., 4., 0., 0., 0., 0., 0., 0.],
    };
    assert_eq!(
        type_line(&list, &summary(&list.values)),
        "LIST<FLOAT>(8) · 2 non-zero · norm 5.00"
    );
    let dense = VectorData {
        storage: VectorStorage::List,
        values: vec![0.001; 2000],
    };
    assert!(type_line(&dense, &summary(&dense.values)).contains("2,000 non-zero"));
}

#[test]
fn the_readout_gives_the_index_and_the_value() {
    assert_eq!(readout(412, 0.0731), "dim 412 · 0.0731");
    assert_eq!(readout(0, -0.5), "dim 0 · -0.5000");
    assert_eq!(readout(3, 0.), "dim 3 · 0.0000");
    assert_eq!(readout(3, 1e-7), "dim 3 · 1.000e-7");
    assert_eq!(readout(3, f64::NAN), "dim 3 · NaN");
    assert_eq!(readout(3, f64::NEG_INFINITY), "dim 3 · -Infinity");
}

#[test]
fn copy_gives_the_raw_array_at_the_stored_precision() {
    let data = VectorData::from_vector(&Vector::float32(&[0.12, -0.5, 0., 1.]));
    assert_eq!(raw_array(&data), "[0.12, -0.5, 0.0, 1.0]");
    let list = VectorData {
        storage: VectorStorage::List,
        values: vec![0.1 + 0.2, 1e300, f64::NAN],
    };
    assert_eq!(raw_array(&list), "[0.30000000000000004, 1e300, null]");
    let parsed: Vec<Option<f64>> = serde_json::from_str(&raw_array(&list)).expect("valid JSON");
    assert_eq!(parsed, [Some(0.1 + 0.2), Some(1e300), None]);
    assert_eq!(
        raw_array(&VectorData {
            storage: VectorStorage::List,
            values: vec![]
        }),
        "[]"
    );
}
