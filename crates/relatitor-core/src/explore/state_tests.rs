//! The cached type profile and its key (issue #40).

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use super::profile::TypeProfile;
use super::state::*;
use crate::engine::RelateEngine;
use crate::session::{Location, Session, SessionError, SessionKind};

fn key(seconds: u64, checkpoint: Option<u64>) -> ProfileKey {
    ProfileKey {
        snapshot: SystemTime::UNIX_EPOCH + Duration::from_secs(seconds),
        kind: SessionKind::Snapshot,
        checkpoint,
    }
}

#[test]
fn a_new_state_needs_a_profile_for_any_key() {
    let state = ExploreState::new();
    assert_eq!(state.profile_state(), &ProfileState::NotRead);
    assert!(state.needs_profile(&key(1, Some(3))));
    assert!(state.profile(&key(1, Some(3))).is_none());
}

#[test]
fn a_profile_is_kept_for_its_key_only() {
    let mut state = ExploreState::new();
    let first = key(1, Some(3));
    state.begin(first);
    assert!(!state.needs_profile(&first), "loading");
    assert!(state.profile(&first).is_none());
    assert!(state.finish(first, Ok(TypeProfile::default())));
    assert!(!state.needs_profile(&first));
    assert_eq!(state.profile(&first).map(|p| p.properties.len()), Some(0));

    // A new checkpoint, a new snapshot or another kind is another key.
    for other in [
        key(1, Some(4)),
        key(2, Some(3)),
        key(1, None),
        ProfileKey {
            kind: SessionKind::Live,
            ..first
        },
    ] {
        assert!(state.needs_profile(&other), "{other:?}");
        assert!(state.profile(&other).is_none(), "{other:?}");
    }
}

#[test]
fn a_result_for_an_old_key_is_dropped() {
    let mut state = ExploreState::new();
    let old = key(1, Some(3));
    let new = key(1, Some(4));
    state.begin(old);
    state.begin(new);
    assert!(!state.finish(old, Ok(TypeProfile::default())));
    assert_eq!(state.profile_state(), &ProfileState::Loading(new));
    assert!(state.finish(new, Err(SessionError::Cancelled)));
    assert_eq!(
        state.profile_state(),
        &ProfileState::Failed(new, SessionError::Cancelled)
    );
    // A failed read is not retried for the same key, but is for a new one.
    assert!(!state.needs_profile(&new));
    assert!(state.needs_profile(&key(1, Some(5))));
    // Nothing is loading: a late result is dropped.
    assert!(!state.finish(new, Ok(TypeProfile::default())));
}

#[test]
fn a_clone_shares_the_profile() {
    let mut state = ExploreState::new();
    let k = key(1, None);
    state.begin(k);
    state.finish(k, Ok(TypeProfile::default()));
    let copy = state.clone();
    let (Some(a), Some(b)) = (state.profile(&k), copy.profile(&k)) else {
        panic!("both have the profile");
    };
    assert!(Arc::ptr_eq(a, b));
}

#[test]
fn a_store_in_memory_has_no_checkpoint() {
    let session = Session::open_snapshot(&RelateEngine, &Location::Memory).expect("in memory");
    let k = ProfileKey::of(&RelateEngine, &session).expect("a key");
    assert_eq!(k.checkpoint, None);
    assert_eq!(k.kind, SessionKind::Snapshot);
    assert_eq!(k.snapshot, session.snapshot_time());
}
