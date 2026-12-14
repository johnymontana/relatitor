//! The same defaults on desktop and in the browser.

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The default statement timeout, in seconds (ADR-0048). A timeout is always
/// on: a zero in the settings is read as this.
pub const DEFAULT_TIMEOUT_SECS: u32 = 30;

/// Query safety limits (ADR-0031). All are on by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Guardrails {
    /// Statement timeout in seconds, 30 s by default. Never 0: a timeout is
    /// always on, and 0 is read as [`DEFAULT_TIMEOUT_SECS`] (ADR-0048).
    pub timeout_secs: u32,
    /// Refuse an unbounded `MATCH` (Relate's `--safe`).
    pub safe_mode: bool,
    /// The most rows a statement returns (Relate's `--max-rows`). 0 means no limit.
    pub row_limit: u32,
}

impl Guardrails {
    /// The statement timeout. A zero `timeout_secs` gives the default, so the
    /// timeout is never off (ADR-0048).
    pub fn timeout(&self) -> Duration {
        Duration::from_secs(u64::from(self.sanitized().timeout_secs))
    }

    /// The same guardrails with a zero timeout turned into
    /// [`DEFAULT_TIMEOUT_SECS`]. Nothing else changes: a zero row limit still
    /// means no display limit.
    pub fn sanitized(self) -> Self {
        Self {
            timeout_secs: if self.timeout_secs == 0 {
                DEFAULT_TIMEOUT_SECS
            } else {
                self.timeout_secs
            },
            ..self
        }
    }
}

impl Default for Guardrails {
    fn default() -> Self {
        Self {
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            safe_mode: true,
            row_limit: 1000,
        }
    }
}
