//! The type profile cached per open database (issue #40, ADR-0020).
//!
//! A profile is read once for a store as a session sees it, and kept beside
//! the database in the workspace. [`ProfileKey`] says which store state it
//! was read from: when the session last loaded the store, how the session
//! holds it, and the store's checkpoint. A new snapshot (safe mode changed,
//! the store reopened) or a new checkpoint makes a new key, and the cached
//! profile no longer answers for it.
//!
//! The checkpoint is read from the store's own metadata without opening it
//! ([`Engine::checkpoint`]). A session that follows a writer live also sees
//! the writer's commits before they are checkpointed; those do not change
//! the key, so the profile is read again only at the next checkpoint, as the
//! issue asks.

use std::sync::Arc;
use std::time::SystemTime;

use super::TypeProfile;
use super::frame::ExploreFrame;
use crate::engine::Engine;
use crate::session::{Session, SessionError, SessionKind};

/// The store state a profile was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProfileKey {
    /// When the session last loaded the store ([`Session::snapshot_time`]).
    pub snapshot: SystemTime,
    pub kind: SessionKind,
    /// The store's last checkpoint; `None` for a store in memory or one with
    /// no checkpoint yet.
    pub checkpoint: Option<u64>,
}

impl ProfileKey {
    /// The key of `session`'s store as it is now: its snapshot time, its
    /// kind, and the checkpoint `engine` reads from the store's metadata.
    pub fn of(engine: &dyn Engine, session: &Session) -> Result<Self, SessionError> {
        Ok(Self {
            snapshot: session.snapshot_time(),
            kind: session.kind(),
            checkpoint: engine.checkpoint(&session.store().location)?,
        })
    }
}

/// Where a database's type profile stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum ProfileState {
    /// Not asked for yet.
    #[default]
    NotRead,
    /// Being read for this key.
    Loading(ProfileKey),
    /// Read for this key. Shared, so a clone of the state stays cheap.
    Loaded(ProfileKey, Arc<TypeProfile>),
    /// Reading for this key failed, timed out or was stopped.
    Failed(ProfileKey, SessionError),
}

impl ProfileState {
    /// The key the state is for, if any.
    pub fn key(&self) -> Option<&ProfileKey> {
        match self {
            Self::NotRead => None,
            Self::Loading(key) | Self::Loaded(key, _) | Self::Failed(key, _) => Some(key),
        }
    }
}

/// What the Explore tab keeps about one open database: the type profile, and
/// the frame (issue #42): the lens showing and the filter the lenses share.
/// Each lens's own state comes with its issue.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExploreState {
    profile: ProfileState,
    /// The most recent plot for each vector property at this checkpoint.
    projections:
        std::collections::HashMap<super::projection::Property, Arc<super::projection::Projection>>,
    /// The lens showing and the shared filter. Dropped with the database.
    pub frame: ExploreFrame,
}

impl ExploreState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where the type profile stands.
    pub fn profile_state(&self) -> &ProfileState {
        &self.profile
    }

    /// Whether a profile should be read for `key`: none has been asked for,
    /// or the one there is (loading, loaded or failed) is for another key. A
    /// failed read for the same key is not retried by itself.
    pub fn needs_profile(&self, key: &ProfileKey) -> bool {
        self.profile.key() != Some(key)
    }

    /// A read for `key` has started. Any profile for another key is dropped.
    pub fn begin(&mut self, key: ProfileKey) {
        self.projections.clear();
        self.profile = ProfileState::Loading(key);
    }

    /// A read for `key` has ended. Kept only when it is the read in progress;
    /// a result for an older key is dropped. Returns whether it was kept.
    pub fn finish(&mut self, key: ProfileKey, result: Result<TypeProfile, SessionError>) -> bool {
        if self.profile != ProfileState::Loading(key) {
            return false;
        }
        self.profile = match result {
            Ok(profile) => ProfileState::Loaded(key, Arc::new(profile)),
            Err(err) => ProfileState::Failed(key, err),
        };
        true
    }

    /// A projection belongs to this open database and this exact profile.
    pub fn projection(
        &self,
        key: &ProfileKey,
        property: &super::projection::Property,
    ) -> Option<&Arc<super::projection::Projection>> {
        self.profile(key)?;
        self.projections.get(property)
    }

    /// A delayed answer from an older checkpoint cannot replace a current plot.
    pub fn keep_projection(
        &mut self,
        key: ProfileKey,
        projection: Arc<super::projection::Projection>,
    ) -> bool {
        if self.profile(&key).is_none() {
            return false;
        }
        self.projections
            .insert(projection.property.clone(), projection);
        true
    }

    /// The profile read for `key`, if there is one.
    pub fn profile(&self, key: &ProfileKey) -> Option<&Arc<TypeProfile>> {
        match &self.profile {
            ProfileState::Loaded(k, profile) if k == key => Some(profile),
            _ => None,
        }
    }
}
