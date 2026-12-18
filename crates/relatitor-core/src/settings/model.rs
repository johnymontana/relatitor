//! The settings graph: every statement the settings store runs, and the
//! conversions between settings types and statement parameters and rows.
//!
//! Every statement is a constant. Values always travel as parameters; no text
//! is built from a value. The model is described in the module documentation
//! of [`crate::settings`].

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::SettingsError;
use super::app::{AppSettings, Guardrails, ModelChoice, ModelProvider, ThemeChoice};
use super::database::{
    AcceptedMatch, AiDataSwitches, ColourSlot, Composition, CompositionSource, DatabaseGuardrails,
    DatabasePreferences, DocumentMapping, FleetPreferences, HistoryEntry, HistoryOutcome,
    LabelStyle, Lens, LensChoices, MAX_ONTOLOGY_VERSIONS, MatchEnd, OntologyVersion, PropertyRef,
    RelationshipStyle, RememberedRowLimit, SavedParameter, SavedQuery, StoreIdentity, TimeGrain,
};
use crate::result::Value;
use crate::session::{Namespace, Params, RunOptions, Session, SessionError};
use crate::shell::{PanelState, Rect, ShellLayout, WindowPlacement};

/// One statement and its parameters.
pub(super) type Statement = (String, Params);

/// How every settings statement runs: no row limit, no safe mode, and a
/// timeout long enough for any settings store, so that a fault cannot hang
/// the writer thread.
pub(super) fn run_options() -> RunOptions {
    RunOptions {
        timeout: Some(Duration::from_secs(30)),
        row_limit: None,
        safe_mode: Some(false),
        namespace: Namespace::Data,
    }
}

/// Runs a read and returns its rows.
pub(super) trait Rows {
    fn rows(&self, statement: &str, params: Params) -> Result<Vec<Vec<Value>>, SessionError>;
}

impl Rows for Session {
    fn rows(&self, statement: &str, params: Params) -> Result<Vec<Vec<Value>>, SessionError> {
        self.run(statement, params, run_options())
            .wait()
            .map(|result| result.rows)
    }
}

// --- The schema version -------------------------------------------------------

pub(super) const READ_VERSION: &str = "MATCH (s:SettingsSchema) RETURN s.version AS version";
pub(super) const SET_VERSION: &str = "MERGE (s:SettingsSchema) SET s.version = $version";

/// The store's schema version: 0 for a store with no schema node, such as a
/// new one.
pub(super) fn read_version(session: &dyn Rows) -> Result<u64, SessionError> {
    let rows = session.rows(READ_VERSION, Params::new())?;
    Ok(rows
        .iter()
        .filter_map(|row| int(row.first()?))
        .map(|version| u64::try_from(version).unwrap_or(0))
        .max()
        .unwrap_or(0))
}

pub(super) fn set_version(version: u64) -> Statement {
    statement(
        SET_VERSION,
        [(
            "version",
            Value::Integer(i64::try_from(version).unwrap_or(i64::MAX)),
        )],
    )
}

// --- App settings -------------------------------------------------------------

const READ_APP: &str = "MATCH (a:AppSettings) RETURN a.theme, a.timeout_secs, a.safe_mode, \
     a.row_limit, a.model_provider, a.model_name, a.history_stores_values, a.window_x, \
     a.window_y, a.window_width, a.window_height, a.window_maximized, a.sidebar_width, \
     a.sidebar_collapsed, a.inspector_width, a.inspector_collapsed, \
     a.saved_query_keeps_values, a.graph_bytes, a.traversal_depth, a.expression_bytes, \
     a.workspace_bytes LIMIT 1";
const READ_RECENTS: &str = "MATCH (r:Recent) RETURN r.path ORDER BY r.order";
const READ_CONNECTIONS: &str = "MATCH (c:Neo4jConnection) RETURN c.id,c.name,c.uri,c.username,c.database,c.plain,c.saved ORDER BY c.order";
const DELETE_CONNECTIONS: &str = "MATCH (c:Neo4jConnection) DETACH DELETE c";
const CREATE_CONNECTIONS: &str = "UNWIND $items AS item CREATE (:Neo4jConnection {id:item.id, name:item.name, uri:item.uri, username:item.username, database:item.database, plain:item.plain, saved:item.saved, order:item.order})";
const READ_WATCHED: &str = "MATCH (w:WatchedFolder) RETURN w.path ORDER BY w.order";

const DELETE_APP: &str = "MATCH (a:AppSettings) DETACH DELETE a";
const DELETE_RECENTS: &str = "MATCH (r:Recent) DETACH DELETE r";
const DELETE_WATCHED: &str = "MATCH (w:WatchedFolder) DETACH DELETE w";
const CREATE_APP: &str = "CREATE (:AppSettings {theme: $theme, timeout_secs: $timeout_secs, \
     safe_mode: $safe_mode, row_limit: $row_limit, model_provider: $model_provider, \
     model_name: $model_name, history_stores_values: $history_stores_values, \
     window_x: $window_x, window_y: $window_y, window_width: $window_width, \
     window_height: $window_height, window_maximized: $window_maximized, \
     sidebar_width: $sidebar_width, sidebar_collapsed: $sidebar_collapsed, \
     inspector_width: $inspector_width, inspector_collapsed: $inspector_collapsed, \
     saved_query_keeps_values: $saved_query_keeps_values, graph_bytes: $graph_bytes, \
     traversal_depth: $traversal_depth, expression_bytes: $expression_bytes, \
     workspace_bytes: $workspace_bytes})";
const CREATE_RECENTS: &str =
    "UNWIND $items AS item CREATE (:Recent {path: item.path, order: item.order})";
const CREATE_WATCHED: &str =
    "UNWIND $items AS item CREATE (:WatchedFolder {path: item.path, order: item.order})";

/// The app settings in the store, or defaults where nothing was saved.
pub(super) fn read_app(session: &dyn Rows) -> Result<AppSettings, SessionError> {
    let mut app = AppSettings::default();
    if let Some(row) = session.rows(READ_APP, Params::new())?.first() {
        let at = |i: usize| row.get(i).unwrap_or(&Value::Null);
        app.theme = text(at(0))
            .and_then(|name| theme_from_name(&name))
            .unwrap_or_default();
        let defaults = Guardrails::default();
        app.default_guardrails = Guardrails {
            // A zero timeout is read as the default: the timeout is always on
            // (ADR-0048).
            timeout_secs: int(at(1))
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .unwrap_or(defaults.timeout_secs),
            safe_mode: boolean(at(2)).unwrap_or(defaults.safe_mode),
            row_limit: int(at(3))
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(defaults.row_limit),
        };
        app.model = match (
            text(at(4)).and_then(|name| provider_from_name(&name)),
            text(at(5)),
        ) {
            (Some(provider), Some(model)) => Some(ModelChoice { provider, model }),
            _ => None,
        };
        app.history_stores_values = boolean(at(6)).unwrap_or(false);
        let mut shell = ShellLayout::default();
        if let (Some(x), Some(y), Some(width), Some(height)) =
            (float(at(7)), float(at(8)), float(at(9)), float(at(10)))
        {
            shell.window = Some(WindowPlacement {
                bounds: Rect::new(x as f32, y as f32, width as f32, height as f32),
                maximized: boolean(at(11)).unwrap_or(false),
            });
        }
        shell.sidebar = panel(at(12), at(13), shell.sidebar);
        shell.inspector = panel(at(14), at(15), shell.inspector);
        app.shell = shell;
        // Absent in a store written before issue #322: the switch opens on.
        app.saved_query_keeps_values = boolean(at(16)).unwrap_or(true);
        // Decimal text keeps the full u64 range of the engine's size parser.
        let field = |i| text(at(i)).unwrap_or_default();
        app.default_limits =
            crate::session::LimitChoices::parse(&field(17), &field(18), &field(19), &field(20))
                .unwrap_or_default();
    }
    app.recents = paths(session.rows(READ_RECENTS, Params::new())?);
    app.watched_folders = paths(session.rows(READ_WATCHED, Params::new())?);
    app.connections = session
        .rows(READ_CONNECTIONS, Params::new())?
        .into_iter()
        .filter_map(|row| {
            let [id, name, uri, username, database, plain, saved] = row.as_slice() else {
                return None;
            };
            let connection = crate::operate::sync::Connection {
                id: u128::from_str_radix(&text(id)?, 16).ok()?,
                name: text(name)?,
                uri: text(uri)?,
                username: text(username)?,
                database: text(database),
                plain: boolean(plain)?,
                saved: boolean(saved)?,
            };
            connection.validate().ok()?;
            Some(connection)
        })
        .collect();
    Ok(app)
}

fn panel(width: &Value, collapsed: &Value, default: PanelState) -> PanelState {
    PanelState {
        width: float(width).map_or(default.width, |w| w as f32),
        collapsed: boolean(collapsed).unwrap_or(default.collapsed),
    }
}

fn paths(rows: Vec<Vec<Value>>) -> Vec<PathBuf> {
    rows.iter()
        .filter_map(|row| text(row.first()?))
        .map(PathBuf::from)
        .collect()
}

/// The statements that replace the app settings in the store.
pub(super) fn app_statements(app: &AppSettings) -> Vec<Statement> {
    let window = app.shell.window;
    let window_value = |part: fn(&WindowPlacement) -> f32| {
        window.map_or(Value::Null, |w| Value::Float(f64::from(part(&w))))
    };
    let (provider, model) = match &app.model {
        Some(choice) => (
            Value::String(choice.provider.as_str().into()),
            Value::String(choice.model.clone()),
        ),
        None => (Value::Null, Value::Null),
    };
    // A zero timeout is written as the default (ADR-0048).
    let guardrails = app.default_guardrails.sanitized();
    let limits = app.default_limits;
    vec![
        statement(DELETE_APP, []),
        statement(DELETE_RECENTS, []),
        statement(DELETE_WATCHED, []),
        statement(DELETE_CONNECTIONS, []),
        statement(
            CREATE_CONNECTIONS,
            [(
                "items",
                Value::List(
                    app.connections
                        .iter()
                        .enumerate()
                        .map(|(i, c)| {
                            map([
                                ("id", Value::String(format!("{:032x}", c.id))),
                                ("name", Value::String(c.name.clone())),
                                ("uri", Value::String(c.uri.clone())),
                                ("username", Value::String(c.username.clone())),
                                (
                                    "database",
                                    c.database.clone().map(Value::String).unwrap_or(Value::Null),
                                ),
                                ("plain", Value::Boolean(c.plain)),
                                ("saved", Value::Boolean(c.saved)),
                                ("order", Value::Integer(i as i64)),
                            ])
                        })
                        .collect(),
                ),
            )],
        ),
        statement(
            CREATE_APP,
            [
                ("theme", Value::String(theme_name(app.theme).into())),
                (
                    "timeout_secs",
                    Value::Integer(i64::from(guardrails.timeout_secs)),
                ),
                ("safe_mode", Value::Boolean(guardrails.safe_mode)),
                ("row_limit", Value::Integer(i64::from(guardrails.row_limit))),
                (
                    "graph_bytes",
                    optional(limits.graph_bytes.map(|n| n.to_string())),
                ),
                (
                    "traversal_depth",
                    optional(limits.traversal_depth.map(|n| n.to_string())),
                ),
                (
                    "expression_bytes",
                    optional(limits.expression_bytes.map(|n| n.to_string())),
                ),
                (
                    "workspace_bytes",
                    optional(limits.workspace_bytes.map(|n| n.to_string())),
                ),
                ("model_provider", provider),
                ("model_name", model),
                (
                    "history_stores_values",
                    Value::Boolean(app.history_stores_values),
                ),
                ("window_x", window_value(|w| w.bounds.x)),
                ("window_y", window_value(|w| w.bounds.y)),
                ("window_width", window_value(|w| w.bounds.width)),
                ("window_height", window_value(|w| w.bounds.height)),
                (
                    "window_maximized",
                    window.map_or(Value::Null, |w| Value::Boolean(w.maximized)),
                ),
                (
                    "sidebar_width",
                    Value::Float(f64::from(app.shell.sidebar.width)),
                ),
                (
                    "sidebar_collapsed",
                    Value::Boolean(app.shell.sidebar.collapsed),
                ),
                (
                    "inspector_width",
                    Value::Float(f64::from(app.shell.inspector.width)),
                ),
                (
                    "inspector_collapsed",
                    Value::Boolean(app.shell.inspector.collapsed),
                ),
                (
                    "saved_query_keeps_values",
                    Value::Boolean(app.saved_query_keeps_values),
                ),
            ],
        ),
        statement(CREATE_RECENTS, [("items", ordered_paths(&app.recents))]),
        statement(
            CREATE_WATCHED,
            [("items", ordered_paths(&app.watched_folders))],
        ),
    ]
}

fn ordered_paths(paths: &[PathBuf]) -> Value {
    Value::List(
        paths
            .iter()
            .enumerate()
            .map(|(order, path)| {
                map([
                    ("path", path_value(path)),
                    ("order", Value::Integer(order as i64)),
                ])
            })
            .collect(),
    )
}

// --- One database's preferences -----------------------------------------------

const READ_DATABASE: &str = "MATCH (d:Database {key: $key}) RETURN d.path, d.store_id, \
     d.embedding_model, d.document_label, d.chunk_label, d.chunk_to_document, d.next_chunk, \
     d.chunk_to_entity, d.dismissed_findings, d.remote_images, d.place_dots LIMIT 1";
const READ_LABEL_COLOURS: &str =
    "MATCH (:Database {key: $key})-[:HAS_LABEL_COLOUR]->(c:LabelColour) RETURN c.label, c.slot";
const READ_LABEL_STYLES: &str = "MATCH (:Database {key: $key})-[:HAS_LABEL_STYLE]->(s:LabelStyle) \
     RETURN s.label, s.caption, s.size_by, s.colour_by, s.size, s.neutral";
const READ_RELATIONSHIP_STYLES: &str = "MATCH (:Database {key: $key})-[:HAS_RELATIONSHIP_STYLE]->\
     (s:RelationshipStyle) RETURN s.type, s.caption, s.width_by, s.width";
const READ_SAVED_QUERIES: &str = "MATCH (:Database {key: $key})-[:HAS_SAVED_QUERY]->(q:SavedQuery) \
     RETURN q.order, q.name, q.statement, q.keeps_values, q.description ORDER BY q.order";
const READ_SAVED_PARAMETERS: &str = "MATCH (:Database {key: $key})-[:HAS_SAVED_QUERY]->\
     (q:SavedQuery)-[:HAS_PARAMETER]->(p:SavedParameter) \
     RETURN q.order, p.name, p.value_json ORDER BY q.order, p.order";
const READ_LENSES: &str = "MATCH (:Database {key: $key})-[:HAS_LENSES]->(l:Lenses) \
     RETURN l.last_lens, l.map_point_label, l.map_point_property, l.time_date_label, \
     l.time_date_property, l.time_grain, l.vectors_label, l.vectors_property, \
     l.vectors_colour_by LIMIT 1";
const READ_AI_DATA: &str = "MATCH (:Database {key: $key})-[:HAS_AI_DATA]->(a:AiData) \
     RETURN a.sample_values, a.result_rows LIMIT 1";

const MERGE_DATABASE: &str = "MERGE (d:Database {key: $key}) SET d.path = $path, \
     d.store_id = $store_id";
const SET_DATABASE_FIELDS: &str = "MATCH (d:Database {key: $key}) SET \
     d.embedding_model = $embedding_model, d.document_label = $document_label, \
     d.chunk_label = $chunk_label, d.chunk_to_document = $chunk_to_document, \
     d.next_chunk = $next_chunk, d.chunk_to_entity = $chunk_to_entity, \
     d.dismissed_findings = $dismissed_findings, d.remote_images = $remote_images, d.place_dots = $place_dots";
const DELETE_SAVED_PARAMETERS: &str = "MATCH (:Database {key: $key})-[:HAS_SAVED_QUERY]->\
     (:SavedQuery)-[:HAS_PARAMETER]->(p:SavedParameter) DETACH DELETE p";
// HAS_GUARDRAILS and HAS_HISTORY are left out on purpose: saving the
// preferences never touches the guardrails or the history, which are each
// saved on their own (issue #276, issue #245).
const DELETE_PREFERENCES: &str = "MATCH (:Database {key: $key})-[:HAS_LABEL_COLOUR|\
     HAS_LABEL_STYLE|HAS_RELATIONSHIP_STYLE|HAS_SAVED_QUERY|HAS_LENSES|HAS_AI_DATA]->(n) \
     DETACH DELETE n";
const CREATE_LABEL_COLOURS: &str = "MATCH (d:Database {key: $key}) UNWIND $items AS item \
     CREATE (d)-[:HAS_LABEL_COLOUR]->(:LabelColour {label: item.label, slot: item.slot})";
const CREATE_LABEL_STYLES: &str = "MATCH (d:Database {key: $key}) UNWIND $items AS item \
     CREATE (d)-[:HAS_LABEL_STYLE]->(:LabelStyle {label: item.label, caption: item.caption, \
     size_by: item.size_by, colour_by: item.colour_by, size: item.size, \
     neutral: item.neutral})";
const CREATE_RELATIONSHIP_STYLES: &str = "MATCH (d:Database {key: $key}) UNWIND $items AS item \
     CREATE (d)-[:HAS_RELATIONSHIP_STYLE]->(:RelationshipStyle {type: item.type, \
     caption: item.caption, width_by: item.width_by, width: item.width})";
const CREATE_SAVED_QUERIES: &str = "MATCH (d:Database {key: $key}) UNWIND $items AS item \
     CREATE (d)-[:HAS_SAVED_QUERY]->(q:SavedQuery {name: item.name, \
     description: item.description, statement: item.statement, order: item.order, \
     keeps_values: item.keeps_values}) \
     WITH q, item UNWIND item.parameters AS parameter \
     CREATE (q)-[:HAS_PARAMETER]->(:SavedParameter {name: parameter.name, \
     value_json: parameter.value_json, order: parameter.order})";
const CREATE_LENSES: &str = "MATCH (d:Database {key: $key}) CREATE (d)-[:HAS_LENSES]->(:Lenses {\
     last_lens: $last_lens, map_point_label: $map_point_label, \
     map_point_property: $map_point_property, time_date_label: $time_date_label, \
     time_date_property: $time_date_property, time_grain: $time_grain, \
     vectors_label: $vectors_label, vectors_property: $vectors_property, \
     vectors_colour_by: $vectors_colour_by})";
const CREATE_AI_DATA: &str = "MATCH (d:Database {key: $key}) CREATE (d)-[:HAS_AI_DATA]->\
     (:AiData {sample_values: $sample_values, result_rows: $result_rows})";

/// Whether a saved `Database` node belongs to `id`. Two identities can share a
/// key only through a hash collision; the other store's data is not used. An
/// identity with an id is matched by the id alone, as its key is (issue #224):
/// a moved store keeps its data, and the saved path is brought up to date by
/// the next save. One without an id is matched by the path, and the node must
/// have no id.
fn same_store(id: &StoreIdentity, path: &Value, store_id: &Value) -> bool {
    match &id.store_id {
        Some(_) => text(store_id) == id.store_id,
        None => {
            text(path).as_deref() == Some(&*id.path.to_string_lossy()) && text(store_id).is_none()
        }
    }
}

// Fleet tags use one read for the whole list. No database's preferences,
// statement history or saved parameter values need to be loaded.
const READ_TAGS: &str =
    "MATCH (d:Database) WHERE d.tags IS NOT NULL RETURN d.path, d.store_id, d.tags";
const SET_TAGS: &str = "MATCH (d:Database {key: $key}) SET d.tags = $tags";

pub(super) fn read_tags(
    session: &dyn Rows,
) -> Result<std::collections::HashMap<StoreIdentity, Vec<String>>, SessionError> {
    let rows = session.rows(READ_TAGS, Params::new())?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let [path, store_id, Value::List(tags)] = row.as_slice() else {
                return None;
            };
            let id = StoreIdentity::new(text(path)?, text(store_id));
            Some((id, tags.iter().filter_map(text).collect()))
        })
        .collect())
}

pub(super) fn tag_statements(id: &StoreIdentity, tags: &[String]) -> Vec<Statement> {
    let mut statements = merge_database(id);
    let value = if tags.is_empty() {
        Value::Null
    } else {
        Value::List(tags.iter().cloned().map(Value::String).collect())
    };
    statements.push(statement(
        SET_TAGS,
        [("key", Value::String(id.key())), ("tags", value)],
    ));
    statements
}

// One read for the whole list, or just the edited keys under the writer lease.
const READ_FLEET: &str = "MATCH (d:Database) WHERE d.fleet_json IS NOT NULL \
    AND ($keys IS NULL OR d.key IN $keys) RETURN d.key, d.path, d.store_id, d.fleet_json";
const SET_FLEET: &str = "MATCH (d:Database {key: $key}) SET d.fleet_json = $fleet";

pub(super) fn read_fleet(
    session: &dyn Rows,
    keys: Option<Vec<Value>>,
) -> Result<std::collections::HashMap<StoreIdentity, FleetPreferences>, SessionError> {
    let params = Params::from([("keys".into(), keys.map_or(Value::Null, Value::List))]);
    let mut saved = std::collections::HashMap::new();
    for row in session.rows(READ_FLEET, params)? {
        let [
            Value::String(key),
            Value::String(path),
            store_id,
            Value::String(json),
        ] = row.as_slice()
        else {
            continue;
        };
        let id = StoreIdentity::new(path, text(store_id));
        if *key == id.key() {
            let prefs = serde_json::from_str(json).map_err(|_| SessionError::Engine {
                message: "Could not read the saved Fleet preferences.".into(),
            })?;
            saved.insert(id, prefs);
        }
    }
    Ok(saved)
}

pub(super) fn fleet_statements(
    id: &StoreIdentity,
    prefs: &FleetPreferences,
) -> Result<Vec<Statement>, SessionError> {
    let json = serde_json::to_string(prefs).map_err(|_| SessionError::Engine {
        message: "Could not save the Fleet preferences.".into(),
    })?;
    let mut statements = merge_database(id);
    statements.push(statement(
        SET_FLEET,
        [
            ("key", Value::String(id.key())),
            ("fleet", Value::String(json)),
        ],
    ));
    Ok(statements)
}

/// The preferences saved for `id`, or defaults if none were.
pub(super) fn read_database(
    session: &dyn Rows,
    id: &StoreIdentity,
) -> Result<DatabasePreferences, SessionError> {
    let key = || key_params(id);
    let rows = session.rows(READ_DATABASE, key())?;
    let Some(row) = rows.first() else {
        return Ok(DatabasePreferences::default());
    };
    let at = |i: usize| row.get(i).unwrap_or(&Value::Null);
    if !same_store(id, at(0), at(1)) {
        log::warn!(
            "settings: saved preferences for key {} belong to another store; using defaults",
            id.key()
        );
        return Ok(DatabasePreferences::default());
    }
    let mut prefs = DatabasePreferences {
        remote_images: boolean(at(9)).unwrap_or(false),
        dismissed_findings: match at(8) {
            Value::List(items) => items.iter().filter_map(text).collect(),
            _ => Default::default(),
        },
        embedding_model: text(at(2)),
        place_dots: match at(10) {
            Value::List(ids) => ids.iter().filter_map(text).collect(),
            _ => Default::default(),
        },
        ..DatabasePreferences::default()
    };
    if let (
        Some(document_label),
        Some(chunk_label),
        Some(chunk_to_document),
        Some(next_chunk),
        Some(chunk_to_entity),
    ) = (
        text(at(3)),
        text(at(4)),
        text(at(5)),
        text(at(6)),
        text(at(7)),
    ) {
        prefs.document_mapping = Some(DocumentMapping {
            document_label,
            chunk_label,
            chunk_to_document,
            next_chunk,
            chunk_to_entity,
        });
    }

    prefs.label_colours = session
        .rows(READ_LABEL_COLOURS, key())?
        .iter()
        .filter_map(|row| {
            let label = text(row.first()?)?;
            let slot = int(row.get(1)?).and_then(|n| u8::try_from(n).ok())?;
            Some((label, ColourSlot::new(slot)?))
        })
        .collect();

    for row in session.rows(READ_LABEL_STYLES, key())? {
        let Some(label) = row.first().and_then(text) else {
            continue;
        };
        let field = |i: usize| row.get(i).and_then(text);
        prefs.graph_style.labels.insert(
            label,
            LabelStyle {
                caption: field(1),
                size_by: field(2),
                colour_by: field(3),
                size: row.get(4).and_then(float),
                neutral: row.get(5).and_then(boolean).unwrap_or(false),
            },
        );
    }
    for row in session.rows(READ_RELATIONSHIP_STYLES, key())? {
        let Some(rel_type) = row.first().and_then(text) else {
            continue;
        };
        let field = |i: usize| row.get(i).and_then(text);
        prefs.graph_style.relationships.insert(
            rel_type,
            RelationshipStyle {
                caption: field(1),
                width_by: field(2),
                width: row.get(3).and_then(float),
            },
        );
    }

    prefs.saved_queries = saved_queries_from_rows(
        session.rows(READ_SAVED_QUERIES, key())?,
        session.rows(READ_SAVED_PARAMETERS, key())?,
    );

    if let Some(row) = session.rows(READ_LENSES, key())?.first() {
        let field = |i: usize| row.get(i).and_then(text);
        let property = |label: usize, property: usize| match (field(label), field(property)) {
            (Some(label), Some(property)) => Some(PropertyRef { label, property }),
            _ => None,
        };
        prefs.lenses = LensChoices {
            last_lens: field(0).and_then(|name| lens_from_name(&name)),
            map_point: property(1, 2),
            time_date: property(3, 4),
            time_grain: field(5).and_then(|name| grain_from_name(&name)),
            vectors_property: property(6, 7),
            vectors_colour_by: field(8),
        };
    }
    if let Some(row) = session.rows(READ_AI_DATA, key())?.first() {
        prefs.ai_data = AiDataSwitches {
            sample_values: row.first().and_then(boolean).unwrap_or(false),
            result_rows: row.get(1).and_then(boolean).unwrap_or(false),
        };
    }
    Ok(prefs)
}

/// The statements that replace one database's preferences. Its history is
/// kept.
pub(super) fn database_statements(
    id: &StoreIdentity,
    prefs: &DatabasePreferences,
) -> Vec<Statement> {
    let key = || ("key", Value::String(id.key()));
    let with_items =
        |text: &str, items: Vec<Value>| statement(text, [key(), ("items", Value::List(items))]);
    let mapping = prefs.document_mapping.as_ref();
    let mapping_field =
        |part: fn(&DocumentMapping) -> &String| optional(mapping.map(|m| part(m).clone()));
    let lenses = &prefs.lenses;
    let property = |p: &Option<PropertyRef>, part: fn(&PropertyRef) -> &String| {
        optional(p.as_ref().map(|p| part(p).clone()))
    };

    let mut statements = merge_database(id);
    statements.push(statement(
        SET_DATABASE_FIELDS,
        [
            key(),
            (
                "dismissed_findings",
                Value::List(
                    prefs
                        .dismissed_findings
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                ),
            ),
            ("remote_images", Value::Boolean(prefs.remote_images)),
            ("embedding_model", optional(prefs.embedding_model.clone())),
            ("document_label", mapping_field(|m| &m.document_label)),
            ("chunk_label", mapping_field(|m| &m.chunk_label)),
            ("chunk_to_document", mapping_field(|m| &m.chunk_to_document)),
            ("next_chunk", mapping_field(|m| &m.next_chunk)),
            ("chunk_to_entity", mapping_field(|m| &m.chunk_to_entity)),
            (
                "place_dots",
                Value::List(
                    prefs
                        .place_dots
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                ),
            ),
        ],
    ));
    statements.push(statement(DELETE_SAVED_PARAMETERS, [key()]));
    statements.push(statement(DELETE_PREFERENCES, [key()]));
    statements.push(with_items(
        CREATE_LABEL_COLOURS,
        prefs
            .label_colours
            .iter()
            .map(|(label, slot)| {
                map([
                    ("label", Value::String(label.into())),
                    ("slot", Value::Integer(i64::from(slot.index()))),
                ])
            })
            .collect(),
    ));
    statements.push(with_items(
        CREATE_LABEL_STYLES,
        prefs
            .graph_style
            .labels
            .iter()
            .map(|(label, style)| {
                map([
                    ("label", Value::String(label.clone())),
                    ("caption", optional(style.caption.clone())),
                    ("size_by", optional(style.size_by.clone())),
                    ("colour_by", optional(style.colour_by.clone())),
                    ("size", optional_float(style.size)),
                    ("neutral", Value::Boolean(style.neutral)),
                ])
            })
            .collect(),
    ));
    statements.push(with_items(
        CREATE_RELATIONSHIP_STYLES,
        prefs
            .graph_style
            .relationships
            .iter()
            .map(|(rel_type, style)| {
                map([
                    ("type", Value::String(rel_type.clone())),
                    ("caption", optional(style.caption.clone())),
                    ("width_by", optional(style.width_by.clone())),
                    ("width", optional_float(style.width)),
                ])
            })
            .collect(),
    ));
    statements.push(with_items(
        CREATE_SAVED_QUERIES,
        saved_query_items(prefs.saved_queries.iter().enumerate()),
    ));
    statements.push(statement(
        CREATE_LENSES,
        [
            key(),
            (
                "last_lens",
                optional(lenses.last_lens.map(|l| lens_name(l).to_owned())),
            ),
            ("map_point_label", property(&lenses.map_point, |p| &p.label)),
            (
                "map_point_property",
                property(&lenses.map_point, |p| &p.property),
            ),
            ("time_date_label", property(&lenses.time_date, |p| &p.label)),
            (
                "time_date_property",
                property(&lenses.time_date, |p| &p.property),
            ),
            (
                "time_grain",
                optional(lenses.time_grain.map(|g| grain_name(g).to_owned())),
            ),
            (
                "vectors_label",
                property(&lenses.vectors_property, |p| &p.label),
            ),
            (
                "vectors_property",
                property(&lenses.vectors_property, |p| &p.property),
            ),
            (
                "vectors_colour_by",
                optional(lenses.vectors_colour_by.clone()),
            ),
        ],
    ));
    statements.push(statement(
        CREATE_AI_DATA,
        [
            key(),
            ("sample_values", Value::Boolean(prefs.ai_data.sample_values)),
            ("result_rows", Value::Boolean(prefs.ai_data.result_rows)),
        ],
    ));
    statements
}

fn merge_database(id: &StoreIdentity) -> Vec<Statement> {
    vec![statement(
        MERGE_DATABASE,
        [
            ("key", Value::String(id.key())),
            ("path", path_value(&id.path)),
            ("store_id", optional(id.store_id.clone())),
        ],
    )]
}

/// The saved queries in `queries` rows (`order, name, statement,
/// keeps_values, description`) with the parameters in `parameters` rows
/// (`order, name, value_json`), in order. Shared by a database's saved
/// queries and the library (issue #54), which keep them alike.
fn saved_queries_from_rows(
    queries: Vec<Vec<Value>>,
    parameters: Vec<Vec<Value>>,
) -> Vec<SavedQuery> {
    let mut orders = Vec::new();
    let mut saved = Vec::new();
    for row in queries {
        let (Some(order), Some(name), Some(statement)) = (
            row.first().and_then(int),
            row.get(1).and_then(text),
            row.get(2).and_then(text),
        ) else {
            continue;
        };
        orders.push(order);
        saved.push(SavedQuery {
            name,
            // Absent before schema version 5 (issue #54): empty.
            description: row.get(4).and_then(text).unwrap_or_default(),
            statement,
            parameters: Vec::new(),
            // A query saved before the switch has no record of it: it kept
            // its values.
            keeps_values: row.get(3).and_then(boolean).unwrap_or(true),
            parameter_names: Vec::new(),
        });
    }
    for row in parameters {
        let (Some(order), Some(name)) = (row.first().and_then(int), row.get(1).and_then(text))
        else {
            continue;
        };
        let Some(index) = orders.iter().position(|o| *o == order) else {
            continue;
        };
        let query = &mut saved[index];
        // A name kept without its value has no `value_json`.
        let Some(json) = row.get(2).and_then(text) else {
            if !query.keeps_values {
                query.parameter_names.push(name);
            }
            continue;
        };
        if !query.keeps_values {
            // Not written by this app; a value is never loaded for a query
            // that keeps none.
            query.parameter_names.push(name);
            continue;
        }
        match serde_json::from_str::<Value>(&json) {
            Ok(value) => query.parameters.push(SavedParameter { name, value }),
            Err(err) => log::warn!("settings: a saved parameter could not be read: {err}"),
        }
    }
    saved
}

/// `queries` as the `$items` of [`CREATE_SAVED_QUERIES`] and
/// [`CREATE_LIBRARY_QUERIES`]: each with its order and its parameters. A
/// query that keeps no values gives its parameter names alone: a null
/// `value_json` writes no property (issue #273).
fn saved_query_items<'a>(queries: impl Iterator<Item = (usize, &'a SavedQuery)>) -> Vec<Value> {
    queries
        .map(|(order, query)| {
            let parameter = |order: usize, name: &str, value_json: Value| {
                map([
                    ("name", Value::String(name.to_owned())),
                    ("value_json", value_json),
                    ("order", Value::Integer(order as i64)),
                ])
            };
            let parameters = if query.keeps_values {
                query
                    .parameters
                    .iter()
                    .enumerate()
                    .map(|(order, p)| {
                        parameter(order, &p.name, Value::String(value_json(&p.value)))
                    })
                    .collect()
            } else {
                query
                    .parameter_names
                    .iter()
                    .enumerate()
                    .map(|(order, name)| parameter(order, name, Value::Null))
                    .collect()
            };
            map([
                ("name", Value::String(query.name.clone())),
                ("description", Value::String(query.description.clone())),
                ("statement", Value::String(query.statement.clone())),
                ("order", Value::Integer(order as i64)),
                ("keeps_values", Value::Boolean(query.keeps_values)),
                ("parameters", Value::List(parameters)),
            ])
        })
        .collect()
}

// --- One database's guardrails (issue #276) ------------------------------------

const READ_GUARDRAILS: &str = "MATCH (d:Database {key: $key})-[:HAS_GUARDRAILS]->\
     (g:QueryGuardrails) RETURN d.path, d.store_id, g.timeout_ms, g.safe_mode, g.row_limit, \
     g.all_rows LIMIT 1";
const DELETE_GUARDRAILS: &str =
    "MATCH (:Database {key: $key})-[:HAS_GUARDRAILS]->(g:QueryGuardrails) DETACH DELETE g";
const CREATE_GUARDRAILS: &str = "MATCH (d:Database {key: $key}) CREATE (d)-[:HAS_GUARDRAILS]->\
     (:QueryGuardrails {timeout_ms: $timeout_ms, safe_mode: $safe_mode, row_limit: $row_limit, \
     all_rows: $all_rows})";

/// The guardrails saved for `id`, or `None` when none were, or none of what
/// was saved can be read: the database then follows the defaults. Each pill
/// is read on its own (issue #321): one that is absent or cannot be read is
/// `None` and follows the default, and the others are kept.
pub(super) fn read_guardrails(
    session: &dyn Rows,
    id: &StoreIdentity,
) -> Result<Option<DatabaseGuardrails>, SessionError> {
    let rows = session.rows(READ_GUARDRAILS, key_params(id))?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let at = |i: usize| row.get(i).unwrap_or(&Value::Null);
    if !same_store(id, at(0), at(1)) {
        return Ok(None);
    }
    // The timeout is always on (ADR-0048): a zero one is not read, and the
    // default is followed instead.
    let timeout = int(at(2))
        .and_then(|ms| u64::try_from(ms).ok())
        .filter(|ms| *ms > 0)
        .map(Duration::from_millis);
    let safe_mode = boolean(at(3));
    let row_limit = if boolean(at(5)) == Some(true) {
        Some(RememberedRowLimit::All)
    } else {
        int(at(4))
            .and_then(|n| u64::try_from(n).ok())
            .filter(|n| *n > 0)
            .map(RememberedRowLimit::First)
    };
    let guardrails = DatabaseGuardrails {
        timeout,
        safe_mode,
        row_limit,
    };
    Ok((!guardrails.is_empty()).then_some(guardrails))
}

/// The statements that replace the guardrails saved for `id`. Its preferences
/// and history are kept. A pill that is `None` is written as null, so it is
/// not stored and follows the default (issue #321); with none left the node
/// is only removed.
pub(super) fn guardrails_statements(
    id: &StoreIdentity,
    guardrails: &DatabaseGuardrails,
) -> Vec<Statement> {
    let key = || ("key", Value::String(id.key()));
    let mut statements = merge_database(id);
    statements.push(statement(DELETE_GUARDRAILS, [key()]));
    if guardrails.is_empty() {
        return statements;
    }
    // Never zero: a zero timeout is not saved as off (ADR-0048).
    let timeout_ms = guardrails.timeout.map_or(Value::Null, |timeout| {
        Value::Integer(
            i64::try_from(timeout.as_millis())
                .unwrap_or(i64::MAX)
                .max(1),
        )
    });
    let safe_mode = guardrails.safe_mode.map_or(Value::Null, Value::Boolean);
    let (row_limit, all_rows) = match guardrails.row_limit {
        Some(RememberedRowLimit::First(n)) => (
            Value::Integer(i64::try_from(n).unwrap_or(i64::MAX).max(1)),
            Value::Boolean(false),
        ),
        Some(RememberedRowLimit::All) => (Value::Null, Value::Boolean(true)),
        None => (Value::Null, Value::Null),
    };
    statements.push(statement(
        CREATE_GUARDRAILS,
        [
            key(),
            ("timeout_ms", timeout_ms),
            ("safe_mode", safe_mode),
            ("row_limit", row_limit),
            ("all_rows", all_rows),
        ],
    ));
    statements
}

// --- History ------------------------------------------------------------------

const READ_HISTORY: &str = "MATCH (d:Database {key: $key})-[:HAS_HISTORY]->(h:HistoryEntry) \
     RETURN d.path, d.store_id, h.statement, h.at_ms, h.duration_ms, h.rows, h.outcome, \
     h.error, h.parameter_names, h.parameter_values_json ORDER BY h.seq DESC";
pub(super) const READ_LAST_HISTORY_SEQ: &str = "MATCH (d:Database {key: $key}) \
     OPTIONAL MATCH (d)-[:HAS_HISTORY]->(h:HistoryEntry) RETURN max(h.seq)";
const CREATE_HISTORY: &str = "MATCH (d:Database {key: $key}) UNWIND $items AS item \
     CREATE (d)-[:HAS_HISTORY]->(:HistoryEntry {seq: item.seq, statement: item.statement, \
     at_ms: item.at_ms, duration_ms: item.duration_ms, rows: item.rows, \
     outcome: item.outcome, error: item.error, parameter_names: item.parameter_names, \
     parameter_values_json: item.parameter_values_json})";
const TRIM_HISTORY: &str = "MATCH (:Database {key: $key})-[:HAS_HISTORY]->(h:HistoryEntry) \
     WITH h ORDER BY h.seq DESC SKIP $keep DETACH DELETE h";
pub(super) const CLEAR_HISTORY: &str =
    "MATCH (:Database {key: $key})-[:HAS_HISTORY]->(h:HistoryEntry) DETACH DELETE h";

/// The statement that removes every history entry saved for `id`. Its other
/// preferences are kept.
pub(super) fn clear_history(id: &StoreIdentity) -> Statement {
    statement(CLEAR_HISTORY, [("key", Value::String(id.key()))])
}

/// The highest history sequence number saved for `id`, or 0.
pub(super) fn read_last_history_seq(
    session: &dyn Rows,
    id: &StoreIdentity,
) -> Result<i64, SessionError> {
    let rows = session.rows(READ_LAST_HISTORY_SEQ, key_params(id))?;
    Ok(rows.first().and_then(|row| int(row.first()?)).unwrap_or(0))
}

/// The statements that append `entries` for `id`, numbered from `first_seq`,
/// and then keep only the newest `keep`.
pub(super) fn history_statements(
    id: &StoreIdentity,
    entries: &[HistoryEntry],
    first_seq: i64,
    keep: usize,
) -> Vec<Statement> {
    let items = entries
        .iter()
        .zip(first_seq..)
        .map(|(entry, seq)| {
            let (outcome, error) = outcome_name(&entry.outcome);
            map([
                ("seq", Value::Integer(seq)),
                ("statement", Value::String(entry.statement.clone())),
                ("at_ms", Value::Integer(millis_since_epoch(entry.at))),
                (
                    "duration_ms",
                    Value::Integer(i64::try_from(entry.duration.as_millis()).unwrap_or(i64::MAX)),
                ),
                (
                    "rows",
                    entry.rows.map_or(Value::Null, |rows| {
                        Value::Integer(i64::try_from(rows).unwrap_or(i64::MAX))
                    }),
                ),
                ("outcome", Value::String(outcome.into())),
                ("error", optional(error)),
                (
                    "parameter_names",
                    Value::List(
                        entry
                            .parameter_names
                            .iter()
                            .map(|name| Value::String(name.clone()))
                            .collect(),
                    ),
                ),
                (
                    "parameter_values_json",
                    entry
                        .parameter_values
                        .as_ref()
                        .map_or(Value::Null, |values| {
                            Value::String(serde_json::to_string(values).unwrap_or_default())
                        }),
                ),
            ])
        })
        .collect();
    let mut statements = merge_database(id);
    statements.push(statement(
        CREATE_HISTORY,
        [
            ("key", Value::String(id.key())),
            ("items", Value::List(items)),
        ],
    ));
    statements.push(statement(
        TRIM_HISTORY,
        [
            ("key", Value::String(id.key())),
            ("keep", Value::Integer(keep as i64)),
        ],
    ));
    statements
}

/// The history saved for `id`, newest first.
pub(super) fn read_history(
    session: &dyn Rows,
    id: &StoreIdentity,
) -> Result<Vec<HistoryEntry>, SessionError> {
    let mut entries = Vec::new();
    for row in session.rows(READ_HISTORY, key_params(id))? {
        let at = |i: usize| row.get(i).unwrap_or(&Value::Null);
        if !same_store(id, at(0), at(1)) {
            return Ok(Vec::new());
        }
        let Some(statement) = text(at(2)) else {
            continue;
        };
        let outcome = match text(at(6)).as_deref() {
            Some("failed") => HistoryOutcome::Failed {
                message: text(at(7)).unwrap_or_default(),
            },
            Some("cancelled") => HistoryOutcome::Cancelled,
            Some("timed_out") => HistoryOutcome::TimedOut,
            _ => HistoryOutcome::Succeeded,
        };
        let parameter_names = match at(8) {
            Value::List(names) => names.iter().filter_map(text).collect(),
            _ => Vec::new(),
        };
        let parameter_values = text(at(9)).and_then(|json| {
            serde_json::from_str::<Vec<SavedParameter>>(&json)
                .map_err(|err| log::warn!("settings: history values could not be read: {err}"))
                .ok()
        });
        entries.push(HistoryEntry {
            statement,
            at: time_from_millis(int(at(3)).unwrap_or(0)),
            duration: Duration::from_millis(int(at(4)).map_or(0, |ms| ms.max(0) as u64)),
            rows: int(at(5)).and_then(|rows| u64::try_from(rows).ok()),
            outcome,
            parameter_names,
            parameter_values,
        });
    }
    Ok(entries)
}

// --- Local ontology versions (issue #64) ------------------------------------

const READ_VERSIONS: &str = "MATCH (d:Database {key: $key})-[:HAS_ONTOLOGY_VERSION]->\
     (v:OntologyVersion) RETURN d.path, d.store_id, v.seq, v.at_ms, v.document \
     ORDER BY v.seq DESC LIMIT $keep";
const LAST_VERSION_SEQ: &str = "MATCH (:Database {key: $key})-[:HAS_ONTOLOGY_VERSION]->\
     (v:OntologyVersion) RETURN max(v.seq)";
const CREATE_VERSION: &str = "MATCH (d:Database {key: $key}) CREATE \
     (d)-[:HAS_ONTOLOGY_VERSION]->(:OntologyVersion {seq: $seq, at_ms: $at, document: $document})";
const TRIM_VERSIONS: &str = "MATCH (:Database {key: $key})-[:HAS_ONTOLOGY_VERSION]->\
     (v:OntologyVersion) WITH v ORDER BY v.seq DESC SKIP $keep DETACH DELETE v";

pub(super) fn read_versions(
    session: &dyn Rows,
    id: &StoreIdentity,
) -> Result<Vec<(String, OntologyVersion)>, SettingsError> {
    let mut params = key_params(id);
    params.insert("keep".into(), Value::Integer(MAX_ONTOLOGY_VERSIONS as i64));
    let rows = session
        .rows(READ_VERSIONS, params)
        .map_err(SettingsError::Engine)?;
    let mut versions = Vec::new();
    for row in rows {
        let [
            path @ Value::String(_),
            store_id @ (Value::String(_) | Value::Null),
            ..,
        ] = row.as_slice()
        else {
            return Err(SettingsError::Decode("ontology history store identity"));
        };
        if !same_store(id, path, store_id) {
            continue;
        }
        let [
            _,
            _,
            Value::Integer(seq),
            Value::Integer(at),
            Value::String(document),
        ] = row.as_slice()
        else {
            return Err(SettingsError::Decode("ontology history revision fields"));
        };
        if chrono::DateTime::from_timestamp_millis(*at).is_none() {
            return Err(SettingsError::Decode("ontology history archive timestamp"));
        }
        // Sequence numbers are local to a settings key. A history can
        // include rows from both a store id and its path-only predecessor.
        versions.push((
            format!("{}-{seq}", id.key()),
            OntologyVersion {
                at: time_from_millis(*at),
                document: document.clone(),
            },
        ));
    }
    Ok(versions)
}

/// Allocate sequence numbers under the writer lease. Wall clocks can move
/// backwards and two edits can share the same timestamp.
pub(super) fn version_statements(
    session: &dyn Rows,
    id: &StoreIdentity,
    versions: &[OntologyVersion],
) -> Result<Vec<Statement>, SessionError> {
    let rows = session.rows(LAST_VERSION_SEQ, key_params(id))?;
    let mut seq = rows.first().and_then(|row| int(row.first()?)).unwrap_or(0);
    let mut statements = merge_database(id);
    let key = || ("key", Value::String(id.key()));
    for version in versions {
        seq = seq.checked_add(1).ok_or_else(|| SessionError::Engine {
            message: "ontology version sequence is full".into(),
        })?;
        statements.push(statement(
            CREATE_VERSION,
            [
                key(),
                ("seq", Value::Integer(seq)),
                ("at", Value::Integer(millis_since_epoch(version.at))),
                ("document", Value::String(version.document.clone())),
            ],
        ));
    }
    statements.push(statement(
        TRIM_VERSIONS,
        [
            key(),
            ("keep", Value::Integer(MAX_ONTOLOGY_VERSIONS as i64)),
        ],
    ));
    Ok(statements)
}

// --- The query library (issue #54) ---------------------------------------------

/// The most library queries read back, and their parameters: the library
/// keeps at most [`crate::query::library::MAX_LIBRARY_QUERIES`], each with
/// at most [`crate::query::library::MAX_PARAMETERS`]. A store holding more,
/// not written by this app, is read only so far.
const LIBRARY_READ_LIMIT: usize = crate::query::library::MAX_LIBRARY_QUERIES;
const LIBRARY_PARAMETER_READ_LIMIT: usize =
    crate::query::library::MAX_LIBRARY_QUERIES * crate::query::library::MAX_PARAMETERS;

const READ_LIBRARY: &str = "MATCH (q:LibraryQuery) RETURN q.order, q.name, q.statement, \
     q.keeps_values, q.description ORDER BY q.order LIMIT $limit";
const READ_LIBRARY_PARAMETERS: &str = "MATCH (q:LibraryQuery)-[:HAS_PARAMETER]->\
     (p:SavedParameter) RETURN q.order, p.name, p.value_json ORDER BY q.order, p.order \
     LIMIT $limit";
const DELETE_LIBRARY_PARAMETERS: &str = "MATCH (q:LibraryQuery)-[:HAS_PARAMETER]->(p:SavedParameter) \
     WHERE q.name IN $names DETACH DELETE p";
const DELETE_LIBRARY: &str = "MATCH (q:LibraryQuery) WHERE q.name IN $names DETACH DELETE q";
const MOVE_LIBRARY_QUERIES: &str = "UNWIND $items AS item MATCH (q:LibraryQuery {name: item.name}) \
     SET q.order = item.order";
const CREATE_LIBRARY_QUERIES: &str = "UNWIND $items AS item \
     CREATE (q:LibraryQuery {name: item.name, description: item.description, \
     statement: item.statement, order: item.order, keeps_values: item.keeps_values}) \
     WITH q, item UNWIND item.parameters AS parameter \
     CREATE (q)-[:HAS_PARAMETER]->(:SavedParameter {name: parameter.name, \
     value_json: parameter.value_json, order: parameter.order})";

/// The library of saved queries, kept for every database (issue #54), in
/// order. Its parameters are kept as a database's saved queries keep theirs.
pub(super) fn read_library(session: &dyn Rows) -> Result<Vec<SavedQuery>, SessionError> {
    let limit = |n: usize| Params::from([("limit".to_owned(), Value::Integer(n as i64))]);
    Ok(saved_queries_from_rows(
        session.rows(READ_LIBRARY, limit(LIBRARY_READ_LIMIT))?,
        session.rows(READ_LIBRARY_PARAMETERS, limit(LIBRARY_PARAMETER_READ_LIMIT))?,
    ))
}

/// Replace just the changed queries and their parameters (issue #386).
/// A deletion can shift later queries without changing their contents.
pub(super) fn library_statements(stored: &[SavedQuery], merged: &[&SavedQuery]) -> Vec<Statement> {
    let mut removed = Vec::new();
    let mut moved = Vec::new();
    for (old, query) in stored.iter().enumerate() {
        match merged.iter().position(|&q| q == query) {
            None => removed.push(Value::String(query.name.clone())),
            Some(order) if order != old => moved.push(map([
                ("name", Value::String(query.name.clone())),
                ("order", Value::Integer(order as i64)),
            ])),
            Some(_) => {}
        }
    }
    let added = saved_query_items(
        merged
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, q)| !stored.contains(q)),
    );
    let mut statements = Vec::new();
    if !removed.is_empty() {
        let names = Value::List(removed);
        statements.push(statement(
            DELETE_LIBRARY_PARAMETERS,
            [("names", names.clone())],
        ));
        statements.push(statement(DELETE_LIBRARY, [("names", names)]));
    }
    if !moved.is_empty() {
        statements.push(statement(
            MOVE_LIBRARY_QUERIES,
            [("items", Value::List(moved))],
        ));
    }
    if !added.is_empty() {
        statements.push(statement(
            CREATE_LIBRARY_QUERIES,
            [("items", Value::List(added))],
        ));
    }
    statements
}

// --- Accepted matches for graph composition (version 14) ------------------------

const READ_COMPOSITION: &str = "MATCH (c:Composition {key: $key}) \
     WHERE c.ontology_name = $name RETURN c.updated_at";
const READ_COMPOSITION_SOURCES: &str = "MATCH (c:Composition {key: $key})-[:HAS_SOURCE]->\
     (s:CompositionSource) WHERE c.ontology_name = $name \
     RETURN s.path, s.checkpoint_lsn, s.composed_at ORDER BY s.path";
const READ_ACCEPTED_MATCHES: &str = "MATCH (c:Composition {key: $key})-[:HAS_ACCEPTED_MATCH]->\
     (m:AcceptedMatch) WHERE c.ontology_name = $name \
     RETURN m.label, m.left_path, m.left_text, m.left_keys_json, m.right_path, m.right_text, \
     m.right_keys_json, m.score, m.model, m.accepted_at ORDER BY m.accepted_at, id(m)";
const DELETE_COMPOSITION_PARTS: &str = "MATCH (:Composition {key: $key})-\
     [:HAS_SOURCE|HAS_ACCEPTED_MATCH]->(n) DETACH DELETE n";
const DELETE_COMPOSITION: &str = "MATCH (c:Composition {key: $key}) DETACH DELETE c";
const CREATE_COMPOSITION: &str =
    "CREATE (:Composition {key: $key, ontology_name: $name, updated_at: $updated_at})";
const CREATE_COMPOSITION_SOURCES: &str = "MATCH (c:Composition {key: $key}) \
     UNWIND $items AS item CREATE (c)-[:HAS_SOURCE]->(:CompositionSource {path: item.path, \
     store_key: item.store_key, checkpoint_lsn: item.checkpoint_lsn, \
     composed_at: item.composed_at})";
const CREATE_ACCEPTED_MATCHES: &str = "MATCH (c:Composition {key: $key}) \
     UNWIND $items AS item CREATE (c)-[:HAS_ACCEPTED_MATCH]->(:AcceptedMatch {\
     label: item.label, left_path: item.left_path, left_text: item.left_text, \
     left_keys_json: item.left_keys_json, right_path: item.right_path, \
     right_text: item.right_text, right_keys_json: item.right_keys_json, \
     score: item.score, model: item.model, accepted_at: item.accepted_at})";

fn composition_params(name: &str) -> Params {
    Params::from([
        ("key".to_owned(), Value::String(Composition::key(name))),
        ("name".to_owned(), Value::String(name.to_owned())),
    ])
}

/// The group's composition, or `None` when none is saved. Rows of the
/// wrong shape are skipped.
pub(super) fn read_composition(
    session: &dyn Rows,
    name: &str,
) -> Result<Option<Composition>, SessionError> {
    let rows = session.rows(READ_COMPOSITION, composition_params(name))?;
    let Some(updated_at) = rows.first().and_then(|row| int(row.first()?)) else {
        return Ok(None);
    };
    let sources = session
        .rows(READ_COMPOSITION_SOURCES, composition_params(name))?
        .into_iter()
        .filter_map(|row| {
            let [path, lsn, at] = row.as_slice() else {
                return None;
            };
            Some(CompositionSource {
                path: PathBuf::from(text(path)?),
                checkpoint_lsn: int(lsn).and_then(|n| u64::try_from(n).ok()),
                composed_at: time_from_millis(int(at)?),
            })
        })
        .collect();
    let matches = session
        .rows(READ_ACCEPTED_MATCHES, composition_params(name))?
        .into_iter()
        .filter_map(|row| {
            let [label, lp, lt, lk, rp, rt, rk, score, model, at] = row.as_slice() else {
                return None;
            };
            let end = |path: &Value, text_value: &Value, keys: &Value| {
                Some(MatchEnd {
                    path: PathBuf::from(text(path)?),
                    text: text(text_value)?,
                    keys_json: text(keys),
                })
            };
            Some(AcceptedMatch {
                label: text(label)?,
                left: end(lp, lt, lk)?,
                right: end(rp, rt, rk)?,
                score: float(score)?,
                model: text(model)?,
                accepted_at: time_from_millis(int(at)?),
            })
        })
        .collect();
    Ok(Some(Composition {
        ontology_name: name.to_owned(),
        updated_at: time_from_millis(updated_at),
        sources,
        matches,
    }))
}

/// Replace the group's composition, its sources and accepted matches.
pub(super) fn composition_statements(composition: &Composition) -> Vec<Statement> {
    let key = || {
        (
            "key",
            Value::String(Composition::key(&composition.ontology_name)),
        )
    };
    let at = |time: SystemTime| Value::Integer(millis_since_epoch(time));
    let sources = composition
        .sources
        .iter()
        .map(|s| {
            map([
                ("path", path_value(&s.path)),
                (
                    "store_key",
                    Value::String(StoreIdentity::new(s.path.clone(), None).key()),
                ),
                (
                    "checkpoint_lsn",
                    s.checkpoint_lsn.map_or(Value::Null, |n| {
                        Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
                    }),
                ),
                ("composed_at", at(s.composed_at)),
            ])
        })
        .collect();
    let matches = composition
        .matches
        .iter()
        .map(|m| {
            map([
                ("label", Value::String(m.label.clone())),
                ("left_path", path_value(&m.left.path)),
                ("left_text", Value::String(m.left.text.clone())),
                ("left_keys_json", optional(m.left.keys_json.clone())),
                ("right_path", path_value(&m.right.path)),
                ("right_text", Value::String(m.right.text.clone())),
                ("right_keys_json", optional(m.right.keys_json.clone())),
                ("score", optional_float(Some(m.score))),
                ("model", Value::String(m.model.clone())),
                ("accepted_at", at(m.accepted_at)),
            ])
        })
        .collect();
    vec![
        statement(DELETE_COMPOSITION_PARTS, [key()]),
        statement(DELETE_COMPOSITION, [key()]),
        statement(
            CREATE_COMPOSITION,
            [
                key(),
                ("name", Value::String(composition.ontology_name.clone())),
                ("updated_at", at(composition.updated_at)),
            ],
        ),
        statement(
            CREATE_COMPOSITION_SOURCES,
            [key(), ("items", Value::List(sources))],
        ),
        statement(
            CREATE_ACCEPTED_MATCHES,
            [key(), ("items", Value::List(matches))],
        ),
    ]
}

// --- Names and values ---------------------------------------------------------

fn statement<const N: usize>(text: &str, params: [(&str, Value); N]) -> Statement {
    (
        text.to_owned(),
        params
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn key_params(id: &StoreIdentity) -> Params {
    Params::from([("key".to_owned(), Value::String(id.key()))])
}

fn map<const N: usize>(entries: [(&str, Value); N]) -> Value {
    Value::Map(
        entries
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

fn optional(text: Option<String>) -> Value {
    text.map_or(Value::Null, Value::String)
}

/// A number, or null when there is none or it is not finite.
fn optional_float(number: Option<f64>) -> Value {
    number
        .filter(|n| n.is_finite())
        .map_or(Value::Null, Value::Float)
}

/// Paths are stored as text. A path that is not valid Unicode is stored with
/// its invalid parts replaced, so it may not be found again; the engine needs
/// UTF-8 paths to open a store anyway.
fn path_value(path: &std::path::Path) -> Value {
    Value::String(path.to_string_lossy().into_owned())
}

/// A typed value as JSON that keeps its type, such as `{"DATE": ...}`.
pub(super) fn value_json(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        _ => None,
    }
}

fn int(value: &Value) -> Option<i64> {
    match value {
        Value::Integer(n) => Some(*n),
        _ => None,
    }
}

fn float(value: &Value) -> Option<f64> {
    match value {
        Value::Float(x) if x.is_finite() => Some(*x),
        Value::Integer(n) => Some(*n as f64),
        _ => None,
    }
}

fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Boolean(b) => Some(*b),
        _ => None,
    }
}

fn millis_since_epoch(at: SystemTime) -> i64 {
    match at.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

fn time_from_millis(ms: i64) -> SystemTime {
    if ms >= 0 {
        UNIX_EPOCH + Duration::from_millis(ms as u64)
    } else {
        UNIX_EPOCH - Duration::from_millis(ms.unsigned_abs())
    }
}

fn theme_name(theme: ThemeChoice) -> &'static str {
    match theme {
        ThemeChoice::Auto => "auto",
        ThemeChoice::Dark => "dark",
        ThemeChoice::Light => "light",
    }
}

fn theme_from_name(name: &str) -> Option<ThemeChoice> {
    [ThemeChoice::Auto, ThemeChoice::Dark, ThemeChoice::Light]
        .into_iter()
        .find(|theme| theme_name(*theme) == name)
}

fn provider_from_name(name: &str) -> Option<ModelProvider> {
    [ModelProvider::Anthropic, ModelProvider::OpenAi]
        .into_iter()
        .find(|provider| provider.as_str() == name)
}

const LENSES: [Lens; 6] = [
    Lens::Graph,
    Lens::Table,
    Lens::Map,
    Lens::Time,
    Lens::Vectors,
    Lens::Reader,
];

fn lens_name(lens: Lens) -> &'static str {
    match lens {
        Lens::Graph => "graph",
        Lens::Table => "table",
        Lens::Map => "map",
        Lens::Time => "time",
        Lens::Vectors => "vectors",
        Lens::Reader => "reader",
    }
}

fn lens_from_name(name: &str) -> Option<Lens> {
    LENSES.into_iter().find(|lens| lens_name(*lens) == name)
}

const GRAINS: [TimeGrain; 4] = [
    TimeGrain::Day,
    TimeGrain::Week,
    TimeGrain::Month,
    TimeGrain::Year,
];

fn grain_name(grain: TimeGrain) -> &'static str {
    match grain {
        TimeGrain::Day => "day",
        TimeGrain::Week => "week",
        TimeGrain::Month => "month",
        TimeGrain::Year => "year",
    }
}

fn grain_from_name(name: &str) -> Option<TimeGrain> {
    GRAINS.into_iter().find(|grain| grain_name(*grain) == name)
}

fn outcome_name(outcome: &HistoryOutcome) -> (&'static str, Option<String>) {
    match outcome {
        HistoryOutcome::Succeeded => ("succeeded", None),
        HistoryOutcome::Failed { message } => ("failed", Some(message.clone())),
        HistoryOutcome::Cancelled => ("cancelled", None),
        HistoryOutcome::TimedOut => ("timed_out", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for theme in [ThemeChoice::Auto, ThemeChoice::Dark, ThemeChoice::Light] {
            assert_eq!(theme_from_name(theme_name(theme)), Some(theme));
        }
        for lens in LENSES {
            assert_eq!(lens_from_name(lens_name(lens)), Some(lens));
        }
        for grain in GRAINS {
            assert_eq!(grain_from_name(grain_name(grain)), Some(grain));
        }
        for provider in [ModelProvider::Anthropic, ModelProvider::OpenAi] {
            assert_eq!(provider_from_name(provider.as_str()), Some(provider));
        }
        assert_eq!(theme_from_name("sepia"), None);
    }

    #[test]
    fn times_round_trip_to_the_millisecond() {
        for ms in [0, 1, 1_765_432_100_123, -86_400_000] {
            assert_eq!(millis_since_epoch(time_from_millis(ms)), ms);
        }
    }

    #[test]
    fn every_statement_is_a_constant_with_values_as_parameters() {
        let id = StoreIdentity::new("/data/O'Brien's \"db\".rl", Some("id'1".into()));
        let mut prefs = DatabasePreferences::default();
        prefs.graph_style.label_mut("O'Brien's \"label\"").size = Some(30.);
        prefs.graph_style.relationship_mut("O'Brien's type").width = Some(2.);
        prefs.saved_queries.push(SavedQuery {
            name: "O'Brien's \"query\"".into(),
            description: "O'Brien's notes".into(),
            statement: "RETURN 'quoted' AS q".into(),
            parameters: Vec::new(),
            keeps_values: true,
            parameter_names: Vec::new(),
        });
        prefs.saved_queries.push(SavedQuery {
            name: "names only".into(),
            description: String::new(),
            statement: "RETURN $quoted AS q".into(),
            parameters: Vec::new(),
            keeps_values: false,
            parameter_names: vec!["O'Brien".into()],
        });
        let app = AppSettings {
            recents: vec![PathBuf::from("/data/it's.rl")],
            ..AppSettings::default()
        };
        let mut edited = prefs.saved_queries[0].clone();
        edited.description = "O'Brien's edited notes".into();
        let statements = app_statements(&app)
            .into_iter()
            .chain(database_statements(&id, &prefs))
            .chain(history_statements(&id, &[], 1, 10))
            .chain(guardrails_statements(
                &id,
                &DatabaseGuardrails {
                    timeout: Some(Duration::from_secs(45)),
                    safe_mode: Some(false),
                    row_limit: Some(RememberedRowLimit::First(77)),
                },
            ))
            .chain([clear_history(&id)])
            .chain(library_statements(
                &prefs.saved_queries,
                &[&prefs.saved_queries[1], &edited],
            ));
        for (text, _) in statements {
            assert!(!text.contains("O'Brien"), "{text}");
            assert!(!text.contains("it's"), "{text}");
            assert!(!text.contains("quoted"), "{text}");
        }
    }
}
