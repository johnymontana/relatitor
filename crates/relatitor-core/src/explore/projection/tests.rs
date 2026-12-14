use super::*;
use crate::explore::state::{ExploreState, ProfileKey};
use crate::session::SessionKind;
use std::sync::Arc;
use std::time::{Instant, SystemTime};

fn property(dimension: usize) -> Property {
    Property {
        label: "Item".into(),
        name: "embedding".into(),
        dimension,
    }
}

fn run(sample: Sample) -> Projection {
    sample.finish(&CancelToken::new(), &mut |_| {}).unwrap()
}

#[test]
fn two_axes_separate_a_rotated_plane_with_known_variance() {
    let mut sample = Sample::new(property(5));
    for (id, (a, b)) in [(3., 1.), (-3., 1.), (3., -1.), (-3., -1.)]
        .into_iter()
        .enumerate()
    {
        sample
            .insert(id as i64, vec![10. + a + b, 10. + a - b, 3., 2., 1.])
            .unwrap();
    }
    let plot = run(sample);
    assert!((plot.variance[0] - 0.9).abs() < 1e-10);
    assert!((plot.variance[1] - 0.1).abs() < 1e-10);
    let p = plot.points;
    assert!((p[0].x - p[2].x).abs() < 1e-10);
    assert!((p[0].y - p[1].y).abs() < 1e-10);
    assert!((p[0].x.abs() - 3. * 2f64.sqrt()).abs() < 1e-10);
    assert!((p[0].y.abs() - 2f64.sqrt()).abs() < 1e-10);
}

#[test]
fn zero_wrong_shape_and_nonfinite_rows_are_counted_separately() {
    let mut sample = Sample::new(property(2));
    for row in [[0., 0.], [f64::NAN, 1.], [2., 3.], [2., 3.]] {
        sample.insert(1, row.into()).unwrap();
    }
    sample.insert(5, vec![3.]).unwrap();
    let plot = run(sample);
    assert_eq!(
        (
            plot.skipped_zero,
            plot.skipped_invalid,
            plot.skipped_dimension
        ),
        (1, 1, 1)
    );
    assert_eq!(plot.variance, [0., 0.]);
    assert_eq!(plot.points.len(), 2);
    assert!(plot.points.iter().all(|p| p.x == 0. && p.y == 0.));
    assert!(run(Sample::new(property(8))).points.is_empty());
}

#[test]
fn sampling_is_repeatable_and_includes_late_ids() {
    fn sample() -> Sample {
        let mut s = Sample::new(property(1));
        for i in 1..=MAX_POINTS + 1000 {
            s.insert(i as i64, vec![i as f64]).unwrap();
        }
        s
    }
    let a = run(sample());
    assert!(a.sampled());
    assert_eq!(a.points.len(), MAX_POINTS);
    assert!(a.points.iter().any(|p| p.id > MAX_POINTS as i64));
    assert!((a.variance[0] - 1.).abs() < 1e-10);
    assert_eq!(a.variance[1], 0.);
    assert_eq!(a, run(sample()));
}

#[test]
fn cancelling_during_iteration_yields_no_partial_plot() {
    let mut s = Sample::new(property(2));
    s.insert(1, vec![1., 2.]).unwrap();
    s.insert(2, vec![3., 4.]).unwrap();
    let token = CancelToken::new();
    let result = s.finish(&token, &mut |event| {
        assert!(matches!(event, Progress::Projecting { pass: 1, .. }));
        token.cancel();
    });
    assert_eq!(result, Err(SessionError::Cancelled));
}

#[test]
fn a_checkpoint_or_database_change_cannot_reuse_a_previous_plot() {
    let key = ProfileKey {
        snapshot: SystemTime::UNIX_EPOCH,
        kind: SessionKind::Snapshot,
        checkpoint: Some(1),
    };
    let mut state = ExploreState::new();
    state.begin(key);
    assert!(state.finish(key, Ok(Default::default())));
    let p = Arc::new(run(Sample::new(property(8))));
    assert!(state.keep_projection(key, p.clone()));
    assert!(Arc::ptr_eq(
        state.projection(&key, &p.property).unwrap(),
        &p
    ));
    assert!(state.projection(&key, &property(16)).is_none());
    assert!(ExploreState::new().projection(&key, &p.property).is_none());
    state.begin(ProfileKey {
        checkpoint: Some(2),
        ..key
    });
    assert!(!state.keep_projection(key, p.clone()));
    assert!(state.projection(&key, &p.property).is_none());
}

#[test]
#[ignore = "manual 20,000 by 384 timing"]
fn timing() {
    let mut s = Sample::new(property(384));
    let mut seed = 42;
    for id in 0..MAX_POINTS {
        s.insert(
            id as i64,
            (0..384)
                .map(|_| (next(&mut seed) >> 11) as f64 / (1u64 << 53) as f64)
                .collect(),
        )
        .unwrap();
    }
    let start = Instant::now();
    let plot = run(s);
    eprintln!(
        "PCA, 20,000 × 384, excluding input generation: {:?}",
        start.elapsed()
    );
    assert_eq!(plot.points.len(), MAX_POINTS);
    assert!(!plot.sampled());
    assert!(plot.variance[0] >= plot.variance[1] && plot.variance[1] > 0.);
}
