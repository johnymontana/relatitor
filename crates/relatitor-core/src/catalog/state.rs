//! What an open database's catalog read has reached (issue #18).
//!
//! The Overview reads a store's catalog in two steps: first cold, from the
//! store's own metadata without opening it (ADR-0037), then through the open
//! session. [`CatalogState`] holds where that stands, in the workspace beside
//! the database, so the Overview, the Schema tab, completion and the sidebar
//! all read the same catalog.

use super::Catalog;
use crate::session::SessionError;

/// Where a database's catalog read stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum CatalogState {
    /// Nothing has been read yet.
    #[default]
    NotRead,
    /// The cold read is in; the load through the session has not finished.
    Cold(Box<Catalog>),
    /// The catalog loaded through the session.
    Loaded(Box<Catalog>),
    /// The load through the session failed, timed out or was stopped. The
    /// cold catalog, if the cold read gave one, is kept.
    Failed {
        cold: Option<Box<Catalog>>,
        error: SessionError,
    },
}

impl CatalogState {
    /// The best catalog there is: the loaded one, otherwise the cold one.
    pub fn catalog(&self) -> Option<&Catalog> {
        match self {
            Self::NotRead => None,
            Self::Cold(catalog) | Self::Loaded(catalog) => Some(catalog),
            Self::Failed { cold, .. } => cold.as_deref(),
        }
    }

    /// Whether the catalog loaded through the session.
    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Loaded(_))
    }

    /// Why the load failed, if it did.
    pub fn error(&self) -> Option<&SessionError> {
        match self {
            Self::Failed { error, .. } => Some(error),
            _ => None,
        }
    }
}
