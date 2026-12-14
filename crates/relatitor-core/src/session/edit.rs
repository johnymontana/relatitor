//! Taking and releasing the writer lease for interactive edits (#66).

use super::{OpenConfig, Session, SessionError, StoreForm};
use crate::engine::RelateEngine;

/// A refused edit and the reader to put back. A bundle cannot be reopened
/// if another process claimed it in between. In that case show Retry.
#[derive(Debug)]
pub struct EditRefusal {
    pub reason: SessionError,
    pub reader: Result<Session, SessionError>,
}

impl Session {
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
        match Self::open_existing_writer(&RelateEngine, &location, config) {
            Ok(mut editor) => {
                editor.reader_kind = Some(reader_kind);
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
                    ),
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
