//! What a session is, and the options a statement runs with.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::result::{Notification, Plan, QueryKind, Value};
use crate::settings::Guardrails;

/// Parameter values for a statement, by name. Values always go in as
/// parameters and are never written into the statement text.
pub type Params = BTreeMap<String, Value>;

/// How a session holds its store (ADR-0006).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SessionKind {
    /// Loads the store once and refuses every write. The default way to open.
    #[default]
    Snapshot,
    /// Read-only, and follows a writer's commits as they land
    /// (`--read-only=live`). Directory stores only.
    Live,
    /// Holds the writer lease. Only edit mode opens one (ADR-0006, ADR-0036).
    Writer,
}

impl SessionKind {
    /// Whether the session refuses writes.
    pub fn is_read_only(self) -> bool {
        !matches!(self, Self::Writer)
    }
}

/// How an engine opens a store.
///
/// Built with [`OpenConfig::new`] and the `with_` setters. A configuration
/// built outside this crate can name [`SessionKind::Writer`], but the engine
/// refuses it: only edit mode takes the writer lease (ADR-0006), and only
/// this crate can grant it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OpenConfig {
    pub kind: SessionKind,
    /// Safe mode for the first statements; [`RunOptions::safe_mode`] can
    /// change it later.
    pub safe_mode: bool,
    /// Switch on the ontology preview, so `db.ontology.*` and the ontologies
    /// namespace are available. The app opts in for its own sessions
    /// (ADR-0035).
    pub ontology_preview: bool,
    /// Set only inside this crate, by the edit mode path
    /// (`Session::open_writer`). Being private, it also stops other crates
    /// building an `OpenConfig` from a struct literal.
    writer_granted: bool,
}

impl OpenConfig {
    /// The app's own sessions: the ontology preview on, safe mode on.
    pub fn new(kind: SessionKind) -> Self {
        Self {
            kind,
            safe_mode: true,
            ontology_preview: true,
            writer_granted: false,
        }
    }

    /// The same configuration with safe mode on or off.
    pub fn with_safe_mode(self, safe_mode: bool) -> Self {
        Self { safe_mode, ..self }
    }

    /// The same configuration with the ontology preview on or off.
    pub fn with_ontology_preview(self, ontology_preview: bool) -> Self {
        Self {
            ontology_preview,
            ..self
        }
    }

    /// A writer configuration holding the grant. Edit mode's path only
    /// (ADR-0006, ADR-0036).
    pub(crate) fn granted_writer() -> Self {
        Self {
            writer_granted: true,
            ..Self::new(SessionKind::Writer)
        }
    }

    /// Whether an engine may open a store this way: any read-only kind, or a
    /// writer that this crate granted.
    pub(crate) fn may_open(&self) -> bool {
        self.kind.is_read_only() || self.writer_granted
    }
}

/// The graph a statement runs in when it has no `USE` clause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Namespace {
    /// The store's data. Relate calls it `neo4j`.
    #[default]
    Data,
    /// `SHOW` commands and administration procedures. Holds no data.
    System,
    /// The stored ontology, read-only to Cypher. Needs the ontology preview
    /// (ADR-0035).
    Ontologies,
}

impl Namespace {
    /// The name Relate uses (`--namespace`).
    pub fn relate_name(self) -> &'static str {
        match self {
            Self::Data => "neo4j",
            Self::System => "system",
            Self::Ontologies => "system_ontologies",
        }
    }
}

/// The guardrails one statement runs with (ADR-0031).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RunOptions {
    /// Stop the statement after this long. `None` is no limit.
    pub timeout: Option<Duration>,
    /// Keep at most this many rows; the result says how many there were.
    /// `None` keeps every row.
    pub row_limit: Option<usize>,
    /// Refuse statement shapes that are easy to get wrong, such as a `MATCH`
    /// with no `LIMIT` (Relate's `--safe`).
    pub safe_mode: bool,
    pub namespace: Namespace,
}

impl Default for RunOptions {
    /// The app's default guardrails.
    fn default() -> Self {
        Self::from(&Guardrails::default())
    }
}

impl RunOptions {
    /// No timeout, no row limit, no safe mode, the data namespace.
    pub fn unguarded() -> Self {
        Self {
            timeout: None,
            row_limit: None,
            safe_mode: false,
            namespace: Namespace::Data,
        }
    }
}

impl From<&Guardrails> for RunOptions {
    fn from(guardrails: &Guardrails) -> Self {
        Self {
            timeout: (guardrails.timeout_secs > 0)
                .then(|| Duration::from_secs(u64::from(guardrails.timeout_secs))),
            row_limit: (guardrails.row_limit > 0).then_some(guardrails.row_limit as usize),
            safe_mode: guardrails.safe_mode,
            namespace: Namespace::Data,
        }
    }
}

/// A statement planned and not run: its plan, the engine's notifications
/// with their remedies, and whether it reads or writes.
#[derive(Debug, Clone, PartialEq)]
pub struct Explained {
    pub plan: Plan,
    pub notifications: Vec<Notification>,
    pub query_kind: QueryKind,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_options_follow_the_default_guardrails() {
        let options = RunOptions::default();
        assert_eq!(options.timeout, Some(Duration::from_secs(30)));
        assert_eq!(options.row_limit, Some(1000));
        assert!(options.safe_mode);
        assert_eq!(options.namespace, Namespace::Data);
    }

    #[test]
    fn zero_guardrails_mean_no_limit() {
        let options = RunOptions::from(&Guardrails {
            timeout_secs: 0,
            safe_mode: false,
            row_limit: 0,
        });
        assert_eq!(options, RunOptions::unguarded());
    }

    #[test]
    fn only_the_writer_kind_writes() {
        assert!(SessionKind::default().is_read_only());
        assert!(SessionKind::Live.is_read_only());
        assert!(!SessionKind::Writer.is_read_only());
    }

    #[test]
    fn only_a_granted_writer_may_open() {
        assert!(OpenConfig::new(SessionKind::Snapshot).may_open());
        assert!(OpenConfig::new(SessionKind::Live).may_open());
        assert!(!OpenConfig::new(SessionKind::Writer).may_open());
        let mut changed = OpenConfig::new(SessionKind::Snapshot);
        changed.kind = SessionKind::Writer;
        assert!(!changed.may_open());
        assert!(OpenConfig::granted_writer().may_open());
        assert!(
            OpenConfig::granted_writer()
                .with_safe_mode(false)
                .may_open()
        );
    }
}
