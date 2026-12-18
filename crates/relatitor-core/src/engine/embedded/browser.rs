//! Worker-only engine. The bytes come from a File or from the origin's OPFS.
//! After loading them, the session keeps only the engine's private memory VFS.

use std::time::Duration;

use super::*;
use crate::engine::bundle;

pub struct BrowserEngine<'a> {
    bytes: &'a [u8],
}

impl<'a> BrowserEngine<'a> {
    pub const MAX_BYTES: usize = bundle::MAX_BYTES;

    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }
}

impl Engine for BrowserEngine<'_> {
    fn version(&self) -> &str {
        ENGINE_VERSION
    }

    fn describe(&self, location: &Location) -> Result<Store, SessionError> {
        if location != &Location::Memory {
            return Err(SessionError::Unsupported {
                message: "Drop a JSON .rl file or open one from browser storage.".into(),
            });
        }
        bundle::check(self.bytes)?;
        Ok(Store {
            location: Location::Memory,
            form: StoreForm::Bundle,
            snapshot_format: Some(SnapshotFormat::Json),
            format_version: None,
            bundle_version: Some(bundle::VERSION),
            engine_version: self.version().into(),
        })
    }

    fn open(
        &self,
        store: &Store,
        config: OpenConfig,
    ) -> Result<Box<dyn EngineSession>, SessionError> {
        if !config.may_open()
            || config.kind != SessionKind::Snapshot
            || config.limits != crate::session::LimitChoices::default()
            || !config.safe_mode
            || store != &self.describe(&store.location)?
        {
            return Err(SessionError::Unsupported {
                message: "Browser sessions only open read-only snapshots with safe mode on.".into(),
            });
        }
        let vfs = bundle::unpack(self.bytes)?;
        let (mut options, mut limits) = options::for_open(OpenMode::ReadOnly, config)
            .map_err(|err| session_error(&err, None))?;
        options.snapshot_codec = Some(relate_storage::SnapshotCodecKind::Json);
        // Separate engine accounting from the file cap and display row limit.
        limits.graph_bytes.value = 128 << 20;
        limits.expression_bytes.value = 16 << 20;
        options.logical_graph_size_limit = Some(limits.graph_bytes.value);
        // Keep concurrent admission off. This worker executes one statement
        // at a time and the optional 1.6.0 peak cache needs std::time::Instant.
        options.expression_memory_limit = Some(limits.expression_bytes.value);
        let db = Database::open_vfs(std::sync::Arc::new(vfs), options)
            .map_err(|err| session_error(&err, None))?;
        let mut conn = db.connect().map_err(|err| session_error(&err, None))?;
        conn.set_access_mode(AccessMode::Read);
        let loaded_at = SystemTime::UNIX_EPOCH + Duration::from_millis(js_sys::Date::now() as u64);
        Ok(Box::new(RelateSession {
            store: store.clone(),
            config,
            handle: Some(Handle { conn, limits, db }),
            loaded_at,
            reading: false,
        }))
    }
}

impl RelateSession {
    pub(super) fn open_again(&mut self, _: bool) -> Result<(), SessionError> {
        Err(SessionError::Unsupported {
            message: "Reopen the file to refresh the read-only browser snapshot.".into(),
        })
    }
}
