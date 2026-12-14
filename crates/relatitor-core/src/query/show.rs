//! Relate's `SHOW` commands (issue #35): the statements as constants, and
//! the namespaces and engine settings read from what they return.
//!
//! What Relate 1.6.0 returns, pinned by `tests/show.rs` (ADR-0045):
//!
//! - `SHOW DATABASES`, in any namespace: `name`, `type`, `aliases`, `access`,
//!   `address`, `role`, `writer`, `requestedStatus`, `currentStatus`,
//!   `statusMessage`, `default`, `home`, `constituents`. The rows are `neo4j`
//!   (the default) and `system`, and `system_ontologies` only with the
//!   ontology preview on (ADR-0035).
//! - `SHOW SETTINGS`: `name`, `value`, `isDynamic`, `defaultValue`,
//!   `description`. Every value is text. A preview feature switched on at open
//!   has a row of its own, such as `relate.preview.ontology` with the value
//!   `true`; with no preview on there is no such row. The other fifteen rows
//!   include `db.checkpoint`, its three `db.checkpoint.interval.*` rows and
//!   `db.format` ([`HEADLINE_SETTINGS`]); none is a size, depth or memory
//!   limit.
//! - `SHOW FUNCTIONS`: `name`, `category`, `description`.
//! - `SHOW PROCEDURES`: `name`, `description`, `mode`, `worksOnSystem`.
//! - `SHOW INDEXES` and `SHOW CONSTRAINTS`: the columns the catalog reads
//!   (`crate::catalog`).
//!
//! Rows are read by column name, never by position. None of these statements
//! takes a value, so none has a parameter.

use crate::result::{ResultSet, Value};
use crate::session::{Namespace, Params, Pending, RunOptions, Session, SessionError};

/// One of Relate's `SHOW` commands. Each is an action in the app (ADR-0007).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShowCommand {
    Databases,
    Settings,
    Indexes,
    Constraints,
    Functions,
    Procedures,
}

impl ShowCommand {
    pub const ALL: [ShowCommand; 6] = [
        Self::Databases,
        Self::Settings,
        Self::Indexes,
        Self::Constraints,
        Self::Functions,
        Self::Procedures,
    ];

    /// The statement, as Relate and `docs/design/cli-map.md` write it.
    pub fn statement(self) -> &'static str {
        match self {
            Self::Databases => "SHOW DATABASES",
            Self::Settings => "SHOW SETTINGS",
            Self::Indexes => "SHOW INDEXES",
            Self::Constraints => "SHOW CONSTRAINTS",
            Self::Functions => "SHOW FUNCTIONS",
            Self::Procedures => "SHOW PROCEDURES",
        }
    }

    /// What it shows, in words.
    pub fn title(self) -> &'static str {
        match self {
            Self::Databases => "Show the namespaces",
            Self::Settings => "Show the engine settings",
            Self::Indexes => "Show the indexes",
            Self::Constraints => "Show the constraints",
            Self::Functions => "Show the functions",
            Self::Procedures => "Show the procedures",
        }
    }
}

/// One row of `SHOW DATABASES`: a namespace the store reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamespaceEntry {
    /// The name Relate reports, such as `neo4j`.
    pub name: String,
    /// The namespace the app knows by that name; `None` for one it does not.
    pub namespace: Option<Namespace>,
    /// Whether a statement with no `USE` clause runs here by default.
    pub default: bool,
    /// `currentStatus`, such as `online`.
    pub status: String,
}

/// One row of `SHOW SETTINGS`. Read-only: the app never changes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSetting {
    pub name: String,
    pub value: String,
    pub default_value: String,
    pub description: String,
    /// `isDynamic`: whether the engine could change it while running.
    pub dynamic: bool,
    /// A preview feature that is switched on: its name starts with
    /// [`PREVIEW_PREFIX`] and its value is `true`.
    pub preview: bool,
}

impl EngineSetting {
    /// Whether the value differs from the default.
    pub fn is_changed(&self) -> bool {
        self.value != self.default_value
    }
}

/// The start of a preview feature's setting name.
pub const PREVIEW_PREFIX: &str = "relate.preview.";

/// The setting that says the ontology preview is on (ADR-0035).
pub const ONTOLOGY_PREVIEW: &str = "relate.preview.ontology";

/// The text of a value read from a `SHOW` row: text as it is, a boolean or a
/// number written out, nothing for null or a missing column.
fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Boolean(b)) => b.to_string(),
        Some(Value::Integer(i)) => i.to_string(),
        Some(Value::Float(f)) => f.to_string(),
        _ => String::new(),
    }
}

fn flag(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Boolean(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// One row of a result, read by column name.
struct Row<'a> {
    rows: &'a ResultSet,
    values: &'a [Value],
}

impl<'a> Row<'a> {
    fn get(&self, column: &str) -> Option<&'a Value> {
        self.rows
            .column_index(column)
            .and_then(|at| self.values.get(at))
    }
}

/// Reads each row of `rows` by column name.
fn read_rows<T>(rows: &ResultSet, read: impl Fn(&Row<'_>) -> Option<T>) -> Vec<T> {
    rows.rows
        .iter()
        .filter_map(|values| read(&Row { rows, values }))
        .collect()
}

/// The namespaces in a `SHOW DATABASES` result, in the order the store lists
/// them. A row with no name is skipped.
pub fn namespaces_from(rows: &ResultSet) -> Vec<NamespaceEntry> {
    read_rows(rows, |row| {
        let name = text(row.get("name"));
        if name.is_empty() {
            return None;
        }
        Some(NamespaceEntry {
            namespace: Namespace::from_relate_name(&name),
            default: flag(row.get("default")),
            status: text(row.get("currentStatus")),
            name,
        })
    })
}

/// The settings in a `SHOW SETTINGS` result, in the order the engine lists
/// them. A row with no name is skipped.
pub fn settings_from(rows: &ResultSet) -> Vec<EngineSetting> {
    read_rows(rows, |row| {
        let name = text(row.get("name"));
        if name.is_empty() {
            return None;
        }
        let value = text(row.get("value"));
        Some(EngineSetting {
            preview: name.starts_with(PREVIEW_PREFIX) && value.eq_ignore_ascii_case("true"),
            default_value: text(row.get("defaultValue")),
            description: text(row.get("description")),
            dynamic: flag(row.get("isDynamic")),
            value,
            name,
        })
    })
}

/// The settings whose name, value or description holds `needle`, ignoring
/// case, in their order. An empty or blank needle keeps them all.
pub fn filter_settings<'a>(all: &'a [EngineSetting], needle: &str) -> Vec<&'a EngineSetting> {
    let needle = needle.trim().to_lowercase();
    all.iter()
        .filter(|setting| {
            needle.is_empty()
                || setting.name.to_lowercase().contains(&needle)
                || setting.value.to_lowercase().contains(&needle)
                || setting.description.to_lowercase().contains(&needle)
        })
        .collect()
}

/// Whether a preview feature named `setting` is on in `settings`.
pub fn preview_on(settings: &[EngineSetting], setting: &str) -> bool {
    settings.iter().any(|s| s.preview && s.name == setting)
}

/// The settings the Operate tab's "Limits and durability" panel shows first
/// (issue #232), each with its words, in this order. Only settings Relate
/// 1.6.0 reports in `SHOW SETTINGS` are here (pinned by `tests/show.rs`):
/// how the store checkpoints, which is what makes a write durable, and its
/// format. Relate 1.6.0 reports no graph size limit, traversal depth or
/// memory limit in `SHOW SETTINGS`. The panel reads those separately from
/// [`Session::open_limits`].
pub const HEADLINE_SETTINGS: &[(&str, &str)] = &[
    ("db.checkpoint", "Checkpoints"),
    ("db.checkpoint.interval.time", "Checkpoint after time"),
    ("db.checkpoint.interval.tx", "Checkpoint after transactions"),
    (
        "db.checkpoint.interval.volume",
        "Checkpoint after log volume",
    ),
    ("db.format", "Store format"),
];

/// The headline settings found in `all`, as [`HEADLINE_SETTINGS`] orders
/// them, each with its words. One the engine did not report is left out.
pub fn headline_settings(all: &[EngineSetting]) -> Vec<(&'static str, &EngineSetting)> {
    HEADLINE_SETTINGS
        .iter()
        .filter_map(|(name, words)| {
            all.iter()
                .find(|setting| setting.name == *name)
                .map(|setting| (*words, setting))
        })
        .collect()
}

/// The preview features switched on in `all`, by their short name (the
/// setting's name after [`PREVIEW_PREFIX`], such as `ontology`), in the
/// engine's order.
pub fn preview_features_on(all: &[EngineSetting]) -> Vec<String> {
    all.iter()
        .filter(|setting| setting.preview)
        .map(|setting| {
            setting
                .name
                .strip_prefix(PREVIEW_PREFIX)
                .unwrap_or(&setting.name)
                .to_owned()
        })
        .collect()
}

/// One namespace the namespace pill offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamespaceChoice {
    pub namespace: Namespace,
    /// Words beside the name, such as "ontology preview on".
    pub note: Option<&'static str>,
}

/// What the namespace pill offers: the namespaces the store reported, in its
/// order, that the app knows; or, before they are known (`entries` is
/// `None`) or when none is known, every namespace in [`Namespace::ALL`]. The
/// ontologies namespace says that the ontology preview is on when the
/// settings say so.
pub fn namespace_choices(
    entries: Option<&[NamespaceEntry]>,
    settings: &[EngineSetting],
) -> Vec<NamespaceChoice> {
    let reported: Vec<Namespace> = entries
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.namespace)
        .collect();
    let namespaces = if reported.is_empty() {
        Namespace::ALL.to_vec()
    } else {
        reported
    };
    let ontology = preview_on(settings, ONTOLOGY_PREVIEW);
    namespaces
        .into_iter()
        .map(|namespace| NamespaceChoice {
            namespace,
            note: (namespace == Namespace::Ontologies && ontology).then_some("ontology preview on"),
        })
        .collect()
}

/// The namespaces the store reports and the engine's settings, in one job on
/// the session's thread: `SHOW DATABASES`, then `SHOW SETTINGS`. Returns at
/// once. The app uses [`RunOptions::background`] to follow the session's
/// safe mode without opening the store again. It runs as a
/// background read ([`RunOptions::as_background`]): the caller's timeout
/// (always one, ADR-0048) and safe mode, no row limit, the data namespace.
pub fn load(
    session: &Session,
    options: RunOptions,
) -> Pending<(Vec<NamespaceEntry>, Vec<EngineSetting>)> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let databases = engine.run(
            ShowCommand::Databases.statement(),
            &Params::new(),
            &options,
            cancel,
        )?;
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let settings = engine.run(
            ShowCommand::Settings.statement(),
            &Params::new(),
            &options,
            cancel,
        )?;
        Ok((namespaces_from(&databases), settings_from(&settings)))
    })
}

/// The engine's settings alone (`SHOW SETTINGS`), in one job on the
/// session's thread, for the Operate tab (issue #232). Returns at once. The
/// same guarantees as [`load`]: a background read with the caller's timeout
/// (always one, ADR-0048) and the session's own safe mode, so the store is
/// not opened again.
pub fn load_settings(session: &Session, options: RunOptions) -> Pending<Vec<EngineSetting>> {
    let options = options.as_background();
    session.submit(move |engine, cancel| {
        let settings = engine.run(
            ShowCommand::Settings.statement(),
            &Params::new(),
            &options,
            cancel,
        )?;
        Ok(settings_from(&settings))
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::result::{Column, ColumnType, QueryKind, Timings};
    use crate::session::DEFAULT_TIMEOUT;

    fn result(columns: &[&str], rows: Vec<Vec<Value>>) -> ResultSet {
        ResultSet {
            columns: columns
                .iter()
                .map(|name| Column {
                    name: (*name).to_owned(),
                    column_type: ColumnType::from_name("ANY"),
                })
                .collect(),
            kept_rows: rows.len() as u64,
            total_rows: rows.len() as u64,
            rows,
            truncated: false,
            query_kind: QueryKind::Read,
            timings: Timings::default(),
            plan: None,
            notifications: Vec::new(),
        }
    }

    fn s(text: &str) -> Value {
        Value::String(text.to_owned())
    }

    /// `SHOW DATABASES` as Relate 1.6.0 returns it with the ontology preview
    /// on, with the columns in another order than the engine's, to show they
    /// are read by name.
    fn databases() -> ResultSet {
        let row = |name: &str, default: bool| {
            vec![Value::Boolean(default), s("online"), s(name), s("standard")]
        };
        result(
            &["default", "currentStatus", "name", "type"],
            vec![
                row("neo4j", true),
                row("system", false),
                row("system_ontologies", false),
            ],
        )
    }

    fn settings_rows() -> ResultSet {
        let row = |name: &str, value: &str, default: &str, dynamic: bool| {
            vec![
                s(name),
                s(value),
                Value::Boolean(dynamic),
                s(default),
                s("what it does"),
            ]
        };
        result(
            &["name", "value", "isDynamic", "defaultValue", "description"],
            vec![
                row("db.format", "block", "block", true),
                row("relate.preview.ontology", "true", "false", false),
                row("relate.preview.other", "false", "false", false),
                row("server.db.query_cache_size", "1000", "1000", false),
            ],
        )
    }

    #[test]
    fn every_show_command_has_constant_text() {
        let statements: Vec<&str> = ShowCommand::ALL.iter().map(|c| c.statement()).collect();
        assert_eq!(
            statements,
            [
                "SHOW DATABASES",
                "SHOW SETTINGS",
                "SHOW INDEXES",
                "SHOW CONSTRAINTS",
                "SHOW FUNCTIONS",
                "SHOW PROCEDURES",
            ]
        );
        for command in ShowCommand::ALL {
            assert!(!command.title().is_empty());
            assert!(command.statement().starts_with("SHOW "));
        }
    }

    #[test]
    fn namespaces_are_read_by_column_name_in_the_store_order() {
        let entries = namespaces_from(&databases());
        let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["neo4j", "system", "system_ontologies"]);
        assert_eq!(
            entries.iter().map(|e| e.namespace).collect::<Vec<_>>(),
            [
                Some(Namespace::Data),
                Some(Namespace::System),
                Some(Namespace::Ontologies)
            ]
        );
        assert!(entries[0].default);
        assert!(!entries[1].default);
        assert_eq!(entries[0].status, "online");
    }

    #[test]
    fn an_unknown_namespace_is_kept_without_a_namespace_and_a_nameless_row_is_skipped() {
        let rows = result(
            &["name", "default"],
            vec![
                vec![s("archive"), Value::Boolean(false)],
                vec![Value::Null, Value::Boolean(false)],
            ],
        );
        let entries = namespaces_from(&rows);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "archive");
        assert_eq!(entries[0].namespace, None);
        assert_eq!(entries[0].status, "");
    }

    #[test]
    fn settings_are_read_with_their_values_and_defaults() {
        let settings = settings_from(&settings_rows());
        assert_eq!(settings.len(), 4);
        let format = &settings[0];
        assert_eq!(format.name, "db.format");
        assert_eq!(format.value, "block");
        assert_eq!(format.default_value, "block");
        assert_eq!(format.description, "what it does");
        assert!(format.dynamic);
        assert!(!format.preview);
        assert!(!format.is_changed());
        let ontology = &settings[1];
        assert!(ontology.preview);
        assert!(ontology.is_changed());
    }

    #[test]
    fn only_a_preview_setting_that_is_true_is_a_preview_on() {
        let settings = settings_from(&settings_rows());
        let previews: Vec<&str> = settings
            .iter()
            .filter(|s| s.preview)
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(previews, ["relate.preview.ontology"]);
        assert!(preview_on(&settings, ONTOLOGY_PREVIEW));
        assert!(!preview_on(&settings, "relate.preview.other"));
        assert!(!preview_on(&[], ONTOLOGY_PREVIEW));
        // A setting that says true but is not a preview is not one.
        let rows = result(
            &["name", "value"],
            vec![vec![s("server.bolt.enabled"), s("true")]],
        );
        assert!(!settings_from(&rows)[0].preview);
    }

    #[test]
    fn the_filter_matches_name_value_and_description_ignoring_case() {
        let settings = settings_from(&settings_rows());
        let names = |needle: &str| -> Vec<String> {
            filter_settings(&settings, needle)
                .into_iter()
                .map(|s| s.name.clone())
                .collect()
        };
        assert_eq!(names("").len(), 4);
        assert_eq!(names("   ").len(), 4);
        assert_eq!(
            names("PREVIEW"),
            ["relate.preview.ontology", "relate.preview.other"]
        );
        assert_eq!(names("block"), ["db.format"]);
        assert_eq!(names("WHAT IT").len(), 4);
        assert_eq!(names(" cache "), ["server.db.query_cache_size"]);
        assert!(names("nothing like this").is_empty());
    }

    fn setting(name: &str, value: &str) -> EngineSetting {
        let rows = result(&["name", "value"], vec![vec![s(name), s(value)]]);
        settings_from(&rows).remove(0)
    }

    #[test]
    fn the_headline_settings_keep_their_order_and_skip_what_is_missing() {
        let all = vec![
            setting("db.format", "block"),
            setting("server.bolt.enabled", "true"),
            setting("db.checkpoint.interval.tx", "100000"),
            setting("db.checkpoint", "PERIODIC"),
        ];
        let headline: Vec<(&str, &str, &str)> = headline_settings(&all)
            .into_iter()
            .map(|(words, s)| (words, s.name.as_str(), s.value.as_str()))
            .collect();
        assert_eq!(
            headline,
            [
                ("Checkpoints", "db.checkpoint", "PERIODIC"),
                (
                    "Checkpoint after transactions",
                    "db.checkpoint.interval.tx",
                    "100000"
                ),
                ("Store format", "db.format", "block"),
            ]
        );
        assert!(headline_settings(&[]).is_empty());
        // Every headline setting has words, and none is listed twice.
        let mut names: Vec<&str> = HEADLINE_SETTINGS.iter().map(|(n, _)| *n).collect();
        assert!(HEADLINE_SETTINGS.iter().all(|(_, words)| !words.is_empty()));
        names.dedup();
        assert_eq!(names.len(), HEADLINE_SETTINGS.len());
    }

    #[test]
    fn the_preview_features_on_are_named_without_their_prefix() {
        let settings = settings_from(&settings_rows());
        assert_eq!(preview_features_on(&settings), ["ontology"]);
        assert!(preview_features_on(&[]).is_empty());
        let all = vec![
            setting("relate.preview.vectors", "TRUE"),
            setting("relate.preview.ontology", "false"),
            setting("relate.preview.ontology", "true"),
        ];
        assert_eq!(preview_features_on(&all), ["vectors", "ontology"]);
    }

    #[test]
    fn the_choices_follow_the_store_and_fall_back_to_every_namespace() {
        let settings = settings_from(&settings_rows());
        let all: Vec<Namespace> = namespace_choices(None, &settings)
            .into_iter()
            .map(|c| c.namespace)
            .collect();
        assert_eq!(all, Namespace::ALL);

        // Without the preview the store reports no ontologies namespace, and
        // the pill offers none.
        let entries = namespaces_from(&databases());
        let without: Vec<NamespaceEntry> = entries
            .iter()
            .filter(|e| e.namespace != Some(Namespace::Ontologies))
            .cloned()
            .collect();
        let choices = namespace_choices(Some(&without), &[]);
        assert_eq!(
            choices,
            [
                NamespaceChoice {
                    namespace: Namespace::Data,
                    note: None
                },
                NamespaceChoice {
                    namespace: Namespace::System,
                    note: None
                },
            ]
        );

        // With it, the ontologies namespace says the preview is on.
        let choices = namespace_choices(Some(&entries), &settings);
        assert_eq!(choices.len(), 3);
        assert_eq!(choices[2].namespace, Namespace::Ontologies);
        assert_eq!(choices[2].note, Some("ontology preview on"));
        assert_eq!(choices[0].note, None);

        // A store that reports only names the app does not know falls back.
        let unknown = vec![NamespaceEntry {
            name: "archive".into(),
            namespace: None,
            default: false,
            status: String::new(),
        }];
        assert_eq!(namespace_choices(Some(&unknown), &[]).len(), 3);
    }

    #[test]
    fn the_load_keeps_a_timeout_and_safe_mode_and_drops_the_row_limit() {
        let options = RunOptions {
            timeout: Some(Duration::from_secs(5)),
            row_limit: Some(10),
            safe_mode: Some(true),
            namespace: Namespace::System,
        }
        .as_background();
        assert_eq!(options.timeout, Some(Duration::from_secs(5)));
        assert_eq!(options.row_limit, None);
        assert_eq!(options.safe_mode, Some(true));
        assert_eq!(options.namespace, Namespace::Data);
        let options = RunOptions::unguarded().as_background();
        assert_eq!(options.timeout, Some(DEFAULT_TIMEOUT));
        assert_eq!(options.safe_mode, Some(false));
    }
}
