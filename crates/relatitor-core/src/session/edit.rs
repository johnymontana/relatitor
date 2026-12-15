//! Taking and releasing the writer lease for interactive edits (#66).

use super::{OpenConfig, Session, SessionError, StoreForm};
use crate::engine::RelateEngine;

fn changed_store() -> SessionError {
    SessionError::Unsupported {
        message: "The original database could not be verified at this path. Close it and reopen the database before editing.".into(),
    }
}

/// A refused edit and the reader to put back. A bundle cannot be reopened
/// if another process claimed it in between. In that case show Retry.
#[derive(Debug)]
pub struct EditRefusal {
    pub reason: SessionError,
    pub reader: Result<Session, SessionError>,
}

impl Session {
    /// Captured before opening the reader and kept through a verified edit
    /// handoff. Fleet can keep this handle while its short-lived reader closes.
    pub(crate) fn original_file(&self) -> Option<std::sync::Arc<same_file::Handle>> {
        self.reader_file.clone()
    }

    /// Only a database explicitly switched into interactive edit mode may
    /// receive a staged commit. Internal settings writers are excluded.
    pub fn is_editor(&self) -> bool {
        self.reader_kind.is_some()
    }

    /// Enters edit mode from an existing reader, preserving its guardrails.
    /// The returned session serves the read views as well. Ordinary queries
    /// remain read-only and only the core can submit a staged transaction.
    /// This may wait for the old session to end. Call off the UI thread.
    pub fn enter_edit(self) -> Result<Self, Box<EditRefusal>> {
        if self.store.form == StoreForm::Remote {
            return Err(Box::new(EditRefusal {
                reason: SessionError::Unsupported {
                    message: "Editing requires a local database. Remote sessions are read-only."
                        .into(),
                },
                reader: Ok(self),
            }));
        }
        if !self.kind.is_read_only() || self.store.form == StoreForm::Memory {
            return Err(Box::new(EditRefusal {
                reason: SessionError::Unsupported {
                    message: "Enter edit mode from a read-only store on disk.".into(),
                },
                reader: Ok(self),
            }));
        }
        if self.store.unbootstrapped_vault() {
            return Err(Box::new(EditRefusal {
                reason: SessionError::Unsupported {
                    message: super::Store::VAULT_READ_ONLY.into(),
                },
                reader: Ok(self),
            }));
        }
        let location = self.store.location.clone();
        // A path can be renamed, replaced by a sync client or point through
        // a symlink. Never approve a change from the old graph on a new one.
        // Preserve the original snapshot if verification fails before open.
        let original = self.reader_file.clone();
        let unchanged = || {
            original.as_deref().is_some_and(|expected| {
                location
                    .as_path()
                    .and_then(|p| same_file::Handle::from_path(p).ok())
                    .as_ref()
                    == Some(expected)
            })
        };
        if !unchanged() {
            return Err(Box::new(EditRefusal {
                reason: changed_store(),
                reader: Ok(self),
            }));
        }
        let reader_kind = self.kind;
        let safe = self.safe_mode();
        let preview = self.ontology_preview;
        let limits = self.limit_choices();
        // A .rl writer excludes even its own reader. Keep a directory
        // reader until the lease is ours so a refusal loses no snapshot.
        let reader = (self.store.form != StoreForm::Bundle).then_some(self);
        let config = OpenConfig::editor()
            .with_safe_mode(safe)
            .with_limits(limits)
            .with_ontology_preview(preview);
        let writer = Self::open_existing_writer(&RelateEngine, &location, config);
        // A bundle must give up the reader while the lease is acquired.
        // Before exposing any writer, check again. A failed handoff must
        // not attach a different reader to the old workspace either.
        if !unchanged() {
            return Err(Box::new(EditRefusal {
                reason: changed_store(),
                reader: reader.ok_or_else(changed_store),
            }));
        }
        match writer {
            Ok(mut editor) => {
                editor.reader_kind = Some(reader_kind);
                editor.reader_file = original;
                Ok(editor)
            }
            Err(reason) => Err(Box::new(EditRefusal {
                reason,
                reader: match reader {
                    Some(session) => Ok(session),
                    None => Self::open(
                        &RelateEngine,
                        &location,
                        OpenConfig::new(reader_kind)
                            .with_safe_mode(safe)
                            .with_limits(limits)
                            .with_ontology_preview(preview),
                    )
                    .and_then(|reopened| {
                        if reopened.reader_file == original {
                            Ok(reopened)
                        } else {
                            Err(changed_store())
                        }
                    }),
                },
            })),
        }
    }

    /// Releases the lease before reopening the previous snapshot or live
    /// reader. An open error here means the lease has already gone.
    /// As for [`Self::enter_edit`], call off the UI thread.
    pub fn leave_edit(self) -> Result<Self, SessionError> {
        let Some(kind) = self.reader_kind else {
            return Ok(self);
        };
        let location = self.store.location.clone();
        let config = OpenConfig::new(kind)
            .with_limits(self.limit_choices())
            .with_safe_mode(self.safe_mode())
            .with_ontology_preview(self.ontology_preview);
        drop(self);
        Self::open(&RelateEngine, &location, config)
    }
}
