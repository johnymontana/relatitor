//! What a session is, and the options a statement runs with.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::result::{Notification, Plan, QueryKind, Value};
use crate::settings::{DEFAULT_TIMEOUT_SECS, Guardrails};

/// The statement timeout when none is set: 30 s. A statement timeout is
/// always on; the user can change its length but not remove it (ADR-0048).
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(DEFAULT_TIMEOUT_SECS as u64);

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
    /// A read-only connection to a loopback Relate HTTP server.
    Remote,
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
    /// Applied to every handle of this session, including a safe mode refresh.
    pub limits: LimitChoices,
    /// Only this crate grants writes. A grant is never part of a public
    /// constructor, even for a caller asking for a writer.
    writer: Option<WriterGrant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum WriterGrant {
    /// An internal writer, e.g. a short-lived settings save.
    Direct,
    /// An editor also serves every read view. A write must go through
    /// the private transaction path, never through Query (ADR-0036).
    #[cfg(not(target_arch = "wasm32"))]
    Staged,
}

impl OpenConfig {
    /// The app's own sessions: the ontology preview on, safe mode on.
    pub fn new(kind: SessionKind) -> Self {
        Self {
            kind,
            safe_mode: true,
            ontology_preview: true,
            limits: LimitChoices::default(),
            writer: None,
        }
    }

    /// Set explicit limits. Unset limits keep the normal environment fallback.
    pub fn with_limits(self, limits: LimitChoices) -> Self {
        Self { limits, ..self }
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
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn granted_writer() -> Self {
        Self {
            writer: Some(WriterGrant::Direct),
            ..Self::new(SessionKind::Writer)
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn editor() -> Self {
        Self {
            writer: Some(WriterGrant::Staged),
            ..Self::new(SessionKind::Writer)
        }
    }

    pub(crate) fn read_only_queries(self) -> bool {
        self.kind.is_read_only() || self.writer != Some(WriterGrant::Direct)
    }

    /// Whether an engine may open a store this way: any read-only kind, or a
    /// writer that this crate granted.
    pub(crate) fn may_open(&self) -> bool {
        self.kind.is_read_only() || self.writer.is_some()
    }
}

/// The optional local opening limits chosen in Settings or for a session.
/// None inherits the environment, then the engine default. A zero graph or
/// expression cap is an explicit request for unlimited. The workspace pool
/// accepts only a positive size.
#[derive(
    Debug, Default, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct LimitChoices {
    pub graph_bytes: Option<u64>,
    pub traversal_depth: Option<u32>,
    pub expression_bytes: Option<u64>,
    pub workspace_bytes: Option<u64>,
}

/// A limit as resolved when opening the store. A supplied value can equal
/// the default, so keep the source as well as the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenLimit<T> {
    pub value: T,
    pub from_environment: bool,
}

/// Limits of the current engine handle, separate from `SHOW SETTINGS`.
/// A zero byte limit means no cap. None of these bounds process memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenLimits {
    /// The explicit values, distinct from inherited limits of the same size.
    pub choices: LimitChoices,
    /// Live graph and indexes together.
    pub graph_bytes: OpenLimit<u64>,
    /// Largest explicit hop bound admitted in a statement.
    pub traversal_depth: OpenLimit<u32>,
    /// One value built by an expression.
    pub expression_bytes: OpenLimit<u64>,
    /// Shared concurrent logical workspace.
    pub workspace_bytes: OpenLimit<u64>,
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
    /// Every namespace Relate 1.6.0 has, in the order `SHOW DATABASES` lists
    /// them. The ontologies namespace is there only with the ontology preview
    /// on (ADR-0035).
    pub const ALL: [Namespace; 3] = [Self::Data, Self::System, Self::Ontologies];

    /// The namespace Relate calls `name`, as `SHOW DATABASES` reports it.
    /// `None` for a name the app does not know.
    pub fn from_relate_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|namespace| namespace.relate_name() == name)
    }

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
    /// Stop the statement after this long. Every app path carries one
    /// (ADR-0048): options built from [`Guardrails`] turn a zero timeout into
    /// [`DEFAULT_TIMEOUT`], and [`RunOptions::background`] and
    /// [`RunOptions::as_background`] always set it. `None`, no limit, comes
    /// only from the core's unit tests (`RunOptions::unguarded`, which is
    /// test-only) and from struct literals in tests; the app crate's
    /// `tests/guarded_run_options.rs` fails if its non-test sources write one
    /// (issue #195).
    pub timeout: Option<Duration>,
    /// Keep at most this many rows; the result says how many there were.
    /// `None` keeps every row.
    pub row_limit: Option<usize>,
    /// Refuse statement shapes that are easy to get wrong, such as a `MATCH`
    /// with no `LIMIT` (Relate's `--safe`). `None` follows the session when the
    /// statement runs. An explicit setting can reopen the store (ADR-0048).
    pub safe_mode: Option<bool>,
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
    ///
    /// For the core's unit tests only: it is not built outside `cfg(test)`,
    /// so neither the app crate nor the core's own code can run a statement
    /// with no timeout through it (ADR-0048, issue #195). Integration tests
    /// that need no timeout write a struct literal of their own.
    #[cfg(test)]
    pub(crate) fn unguarded() -> Self {
        Self {
            timeout: None,
            row_limit: None,
            safe_mode: Some(false),
            namespace: Namespace::Data,
        }
    }

    /// Background reads follow the session's safe mode when they run. A
    /// change can finish between building the options and sending the read,
    /// so copying the current mode here could undo that change (issue #433).
    pub fn background() -> Self {
        Self {
            timeout: Some(DEFAULT_TIMEOUT),
            row_limit: None,
            safe_mode: None,
            namespace: Namespace::Data,
        }
    }

    /// Schema and Explore bound the rows of each profile read themselves.
    /// Keep the session's safe mode and use the default guardrails' timeout.
    pub fn for_profile(defaults: &Guardrails) -> Self {
        Self {
            timeout: Some(defaults.timeout()),
            ..Self::background()
        }
    }

    /// These options as a background read: a set timeout is kept and a
    /// missing one becomes [`DEFAULT_TIMEOUT`], so the timeout is always on
    /// (ADR-0048); safe mode is kept; the row limit and namespace are those
    /// of [`RunOptions::background`].
    pub fn as_background(self) -> Self {
        Self {
            timeout: self.timeout.or(Some(DEFAULT_TIMEOUT)),
            safe_mode: self.safe_mode,
            ..Self::background()
        }
    }
}

impl From<&Guardrails> for RunOptions {
    fn from(guardrails: &Guardrails) -> Self {
        Self {
            timeout: Some(guardrails.timeout()),
            row_limit: (guardrails.row_limit > 0).then_some(guardrails.row_limit as usize),
            safe_mode: Some(guardrails.safe_mode),
            namespace: Namespace::Data,
        }
    }
}

/// A statement planned and not run: its plan, the engine's notifications
/// with their remedies, and whether it reads or writes.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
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
        assert_eq!(options.safe_mode, Some(true));
        assert_eq!(options.namespace, Namespace::Data);
    }

    #[test]
    fn a_zero_timeout_becomes_the_default() {
        let options = RunOptions::from(&Guardrails {
            timeout_secs: 0,
            safe_mode: false,
            row_limit: 0,
        });
        assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
        assert_eq!(options.row_limit, None);
        assert_eq!(options.safe_mode, Some(false));
        assert_eq!(options.namespace, Namespace::Data);
    }

    #[test]
    fn a_set_timeout_is_kept() {
        let options = RunOptions::from(&Guardrails {
            timeout_secs: 5,
            ..Guardrails::default()
        });
        assert_eq!(options.timeout, Some(Duration::from_secs(5)));
    }

    #[test]
    fn the_default_timeout_is_thirty_seconds() {
        assert_eq!(DEFAULT_TIMEOUT, Duration::from_secs(30));
        assert_eq!(DEFAULT_TIMEOUT_SECS, 30);
    }

    #[test]
    fn profiles_run_with_the_default_timeout_and_the_sessions_safe_mode() {
        let options = RunOptions::for_profile(&Guardrails {
            timeout_secs: 0,
            safe_mode: false,
            row_limit: 10,
        });
        assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
        assert_eq!(options.row_limit, None);
        assert_eq!(options.safe_mode, None, "the session's own setting");
        assert_eq!(options.namespace, Namespace::Data);

        // A timeout set in Settings is kept.
        let options = RunOptions::for_profile(&Guardrails {
            timeout_secs: 60,
            ..Guardrails::default()
        });
        assert_eq!(options.timeout, Some(std::time::Duration::from_secs(60)));
        assert_eq!(options.row_limit, None);
    }

    #[test]
    fn background_has_the_default_timeout_no_row_limit_and_the_data_namespace() {
        let options = RunOptions::background();
        assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
        assert_eq!(options.row_limit, None);
        assert_eq!(options.safe_mode, None);
        assert_eq!(options.namespace, Namespace::Data);
        assert_eq!(options.as_background(), options);
    }

    #[test]
    fn as_background_keeps_a_set_timeout_and_safe_mode() {
        let options = RunOptions {
            timeout: Some(Duration::from_secs(5)),
            row_limit: None,
            safe_mode: Some(true),
            namespace: Namespace::Data,
        }
        .as_background();
        assert_eq!(options.timeout, Some(Duration::from_secs(5)));
        assert_eq!(options.safe_mode, Some(true));
        let options = RunOptions {
            safe_mode: Some(false),
            ..RunOptions::default()
        }
        .as_background();
        assert_eq!(options.safe_mode, Some(false));
        assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
    }

    #[test]
    fn as_background_gives_unguarded_options_the_default_timeout() {
        let options = RunOptions::unguarded().as_background();
        assert_eq!(options.safe_mode, Some(false));
        assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
    }

    #[test]
    fn as_background_drops_the_row_limit_and_any_namespace() {
        for namespace in Namespace::ALL {
            let options = RunOptions {
                timeout: Some(Duration::from_secs(9)),
                row_limit: Some(10),
                safe_mode: Some(true),
                namespace,
            }
            .as_background();
            assert_eq!(options.row_limit, None);
            assert_eq!(options.namespace, Namespace::Data);
            assert_eq!(options.timeout, Some(Duration::from_secs(9)));
        }
        // The default guardrails' 1,000-row display limit is dropped too.
        assert_eq!(
            RunOptions::default().as_background(),
            RunOptions {
                safe_mode: Some(true),
                ..RunOptions::background()
            }
        );
    }

    #[test]
    fn a_namespace_is_found_by_its_relate_name() {
        for namespace in Namespace::ALL {
            assert_eq!(
                Namespace::from_relate_name(namespace.relate_name()),
                Some(namespace)
            );
        }
        assert_eq!(Namespace::from_relate_name("neo4j"), Some(Namespace::Data));
        assert_eq!(Namespace::from_relate_name("NEO4J"), None);
        assert_eq!(Namespace::from_relate_name("other"), None);
        assert_eq!(Namespace::ALL[0], Namespace::default());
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
