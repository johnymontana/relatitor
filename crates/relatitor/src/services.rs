//! What the main window reaches outside the app, through GPUI globals that
//! `main.rs` sets for the main window only (issue #332):
//!
//! - [`AppSecrets`]: the place secrets are kept, the system keychain
//!   ([`KeychainSecrets`], ADR-0034). A debug build run with
//!   `RELATITOR_SECRETS=memory` keeps them in memory instead
//!   ([`MemorySecrets`]), so agent runs and checks by hand never touch the
//!   real keychain; a release build ignores the variable. Making either
//!   touches nothing: the keychain is reached only when the Serve panel
//!   starts serving or copies its credential.
//! - [`CliCheck`]: how the `relate` CLI is found and checked against the
//!   engine's version ([`relatitor_core::serve::find_and_check`]). It runs
//!   `relate --version --json`, always off the UI thread.
//!
//! Tests set neither unless they need one, so no test reaches the keychain or
//! runs the real `relate`: with no [`AppSecrets`] the Serve panel refuses to
//! start and says no secret store is available, and with no [`CliCheck`] it
//! says the CLI was not looked for.

use std::sync::Arc;

use gpui::{App, Global};
use relatitor_core::cli::CliStatus;
use relatitor_core::settings::{KeychainSecrets, MemorySecrets, Secrets};

/// The variable that, in a debug build, keeps secrets in memory for the run.
pub const SECRETS_VARIABLE: &str = "RELATITOR_SECRETS";

/// The secret store of this run.
#[derive(Clone)]
pub struct AppSecrets {
    pub secrets: Arc<dyn Secrets>,
    /// Whether it is the in-memory store, not the keychain. Start words that
    /// make a secret run only then.
    pub memory: bool,
}

impl Global for AppSecrets {}

impl AppSecrets {
    /// Secrets held in memory, for tests and `RELATITOR_SECRETS=memory`.
    pub fn memory() -> Self {
        Self {
            secrets: Arc::new(MemorySecrets::new()),
            memory: true,
        }
    }

    /// The system keychain.
    pub fn keychain() -> Self {
        Self {
            secrets: Arc::new(KeychainSecrets::new()),
            memory: false,
        }
    }
}

/// How the `relate` CLI is found and checked. Blocking: call it off the UI
/// thread.
#[derive(Clone)]
pub struct CliCheck(pub Arc<dyn Fn() -> CliStatus + Send + Sync>);

impl Global for CliCheck {}

/// Whether this run keeps secrets in memory: only a debug build, and only
/// with `RELATITOR_SECRETS=memory`.
pub fn secrets_in_memory(debug: bool, value: Option<&str>) -> bool {
    debug && value == Some("memory")
}

/// Sets the globals for the main window.
pub fn init(cx: &mut App) {
    let value = std::env::var(SECRETS_VARIABLE).ok();
    let secrets = if secrets_in_memory(cfg!(debug_assertions), value.as_deref()) {
        crate::log_file::notice(&format!(
            "secrets are kept in memory for this run ({SECRETS_VARIABLE}=memory)"
        ));
        AppSecrets::memory()
    } else {
        AppSecrets::keychain()
    };
    cx.set_global(secrets);
    cx.set_global(CliCheck(Arc::new(relatitor_core::serve::find_and_check)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_debug_build_keeps_secrets_in_memory() {
        assert!(secrets_in_memory(true, Some("memory")));
        assert!(
            !secrets_in_memory(false, Some("memory")),
            "release ignores it"
        );
        assert!(!secrets_in_memory(true, Some("keychain")));
        assert!(!secrets_in_memory(true, None));
    }
}
