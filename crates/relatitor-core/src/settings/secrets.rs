//! Secrets, kept apart from settings (ADR-0034).
//!
//! API keys go to the system keychain through [`Secrets`], never to a settings file
//! or a log. [`SecretValue`] cannot be serialized and prints as `[redacted]`, so it
//! cannot end up in a settings document or a log line by accident.

use std::collections::HashMap;
use std::fmt;
use std::sync::Mutex;

use super::app::ModelProvider;

/// What a secret is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKey {
    /// The user's API key for a model provider.
    ApiKey(ModelProvider),
    /// The one credential the app generates for `relate serve` (issue #332,
    /// ADR-0053), shared by every database it serves.
    ServeCredential,
    /// An explicitly entered credential for a local HTTP port (#78).
    ServedHttp(u16),
    /// A Neo4j or Aura password, keyed only by the generated connection id.
    Neo4j(u128),
}

impl SecretKey {
    /// The account name the secret is stored under, such as `api-key/anthropic`.
    pub fn account(self) -> String {
        match self {
            Self::ApiKey(provider) => format!("api-key/{}", provider.as_str()),
            Self::ServeCredential => "serve/credential".to_owned(),
            Self::Neo4j(id) => format!("neo4j-password/{id:032x}"),
            Self::ServedHttp(port) => format!("remote/127.0.0.1/{port}"),
        }
    }
}

/// A secret value. It has no `Serialize` or `Display`, and its `Debug` output is
/// `[redacted]`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The secret itself. Call this only where the value is sent to its provider.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// `text` with every occurrence of the secret replaced by `placeholder`, without
    /// handing the secret to the caller. An empty secret changes nothing. The CLI
    /// runner checks output with it before passing it on (ADR-0053).
    pub fn replace_in(&self, text: &str, placeholder: &str) -> String {
        if self.0.is_empty() {
            text.to_owned()
        } else {
            text.replace(&self.0, placeholder)
        }
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Why a secret could not be read, written or deleted. Never carries the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretsError {
    /// The keychain could not be reached, for example because it is locked.
    Unavailable(String),
    /// The keychain reported another failure.
    Failed(String),
}

impl fmt::Display for SecretsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) => write!(f, "the system keychain is unavailable: {reason}"),
            Self::Failed(reason) => write!(f, "the system keychain failed: {reason}"),
        }
    }
}

impl std::error::Error for SecretsError {}

/// A place to keep secrets.
pub trait Secrets: Send + Sync {
    /// The secret for `key`, or `None` if none is stored.
    fn get(&self, key: SecretKey) -> Result<Option<SecretValue>, SecretsError>;
    /// Stores `value` for `key`, replacing any earlier value.
    fn set(&self, key: SecretKey, value: &SecretValue) -> Result<(), SecretsError>;
    /// Removes the secret for `key`. Removing one that is not there is not an error.
    fn delete(&self, key: SecretKey) -> Result<(), SecretsError>;
}

/// Secrets in the system keychain: Keychain Services on macOS, Credential Manager on
/// Windows, the Secret Service on Linux.
#[derive(Debug, Clone)]
pub struct KeychainSecrets {
    service: String,
}

impl KeychainSecrets {
    /// The keychain service name entries are stored under.
    pub const SERVICE: &'static str = "Relatitor";

    pub fn new() -> Self {
        Self {
            service: Self::SERVICE.to_owned(),
        }
    }

    fn entry(&self, key: SecretKey) -> Result<keyring::Entry, SecretsError> {
        keyring::Entry::new(&self.service, &key.account()).map_err(map_keyring_error)
    }
}

impl Default for KeychainSecrets {
    fn default() -> Self {
        Self::new()
    }
}

impl Secrets for KeychainSecrets {
    fn get(&self, key: SecretKey) -> Result<Option<SecretValue>, SecretsError> {
        match self.entry(key)?.get_password() {
            Ok(value) => Ok(Some(SecretValue(value))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(map_keyring_error(err)),
        }
    }

    fn set(&self, key: SecretKey, value: &SecretValue) -> Result<(), SecretsError> {
        self.entry(key)?
            .set_password(value.expose())
            .map_err(map_keyring_error)
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretsError> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(map_keyring_error(err)),
        }
    }
}

/// Turns a keychain error into one that cannot carry secret bytes.
fn map_keyring_error(err: keyring::Error) -> SecretsError {
    match err {
        keyring::Error::NoStorageAccess(_) | keyring::Error::NoDefaultStore => {
            SecretsError::Unavailable(err.to_string())
        }
        keyring::Error::BadEncoding(_) => {
            SecretsError::Failed("the stored secret is not valid UTF-8".to_owned())
        }
        keyring::Error::BadDataFormat(..) => {
            SecretsError::Failed("the stored secret is malformed".to_owned())
        }
        other => SecretsError::Failed(other.to_string()),
    }
}

/// Secrets held in memory, for tests and for builds without a keychain.
#[derive(Debug, Default)]
pub struct MemorySecrets {
    values: Mutex<HashMap<SecretKey, SecretValue>>,
}

impl MemorySecrets {
    pub fn new() -> Self {
        Self::default()
    }

    fn values(&self) -> std::sync::MutexGuard<'_, HashMap<SecretKey, SecretValue>> {
        // A panic while holding the lock cannot leave the map half-updated.
        self.values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Secrets for MemorySecrets {
    fn get(&self, key: SecretKey) -> Result<Option<SecretValue>, SecretsError> {
        Ok(self.values().get(&key).cloned())
    }

    fn set(&self, key: SecretKey, value: &SecretValue) -> Result<(), SecretsError> {
        self.values().insert(key, value.clone());
        Ok(())
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretsError> {
        self.values().remove(&key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANTHROPIC: SecretKey = SecretKey::ApiKey(ModelProvider::Anthropic);
    const OPENAI: SecretKey = SecretKey::ApiKey(ModelProvider::OpenAi);

    #[test]
    fn memory_secrets_set_get_delete() {
        let secrets = MemorySecrets::new();
        assert_eq!(secrets.get(ANTHROPIC).unwrap(), None);
        secrets.set(ANTHROPIC, &SecretValue::new("one")).unwrap();
        secrets.set(OPENAI, &SecretValue::new("two")).unwrap();
        assert_eq!(secrets.get(ANTHROPIC).unwrap().unwrap().expose(), "one");
        secrets.set(ANTHROPIC, &SecretValue::new("three")).unwrap();
        assert_eq!(secrets.get(ANTHROPIC).unwrap().unwrap().expose(), "three");
        secrets.delete(ANTHROPIC).unwrap();
        secrets.delete(ANTHROPIC).unwrap();
        assert_eq!(secrets.get(ANTHROPIC).unwrap(), None);
        assert_eq!(secrets.get(OPENAI).unwrap().unwrap().expose(), "two");
    }

    #[test]
    fn secret_values_do_not_print() {
        let value = SecretValue::new("do-not-show");
        assert_eq!(format!("{value:?}"), "[redacted]");
        let secrets = MemorySecrets::new();
        secrets.set(OPENAI, &value).unwrap();
        assert!(!format!("{secrets:?}").contains("do-not-show"));
    }

    #[test]
    fn account_names_are_stable() {
        assert_eq!(ANTHROPIC.account(), "api-key/anthropic");
        assert_eq!(OPENAI.account(), "api-key/openai");
        assert_eq!(SecretKey::ServeCredential.account(), "serve/credential");
    }

    #[test]
    fn keychain_errors_never_carry_secret_bytes() {
        let err = map_keyring_error(keyring::Error::BadEncoding(b"do-not-show".to_vec()));
        assert!(!format!("{err} {err:?}").contains("do-not-show"));
    }

    #[test]
    fn secrets_are_object_safe() {
        let boxed: Box<dyn Secrets> = Box::new(MemorySecrets::new());
        assert_eq!(boxed.get(OPENAI).unwrap(), None);
    }
}
