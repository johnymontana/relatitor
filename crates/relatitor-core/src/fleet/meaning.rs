//! Search by meaning in selected Fleet snapshots (AF3, AF16, AF19).
//! Call on a background worker. Local checks take no text or model client.
//! Release all readers before an approved submission, then recheck each
//! target in the snapshot used for its exact local scan.

use std::{collections::HashMap, path::Path, sync::Arc};

use super::{
    Row, context,
    read::{Event, Reads, wait},
    references::Origin,
};
use crate::{
    catalog::{Catalog, PROFILE_VECTOR_SAMPLE},
    cypher::quote_name,
    explore::meaning::{self, Source, Target, supported},
    inspect::similar::{SimilarHit, VectorIndexChoice, find_similar, vector_indexes_for},
    model::{Embedding, ModelClient, ModelError},
    ontology::{self, StoredDocument},
    result::Value,
    session::{CancelToken, Params, RunOptions, Session, SessionError},
    settings::{ModelProvider, SecretKey, Secrets, SettingsStore, StoreIdentity},
    vectors::{VectorBadge, VectorData, badges, summary},
};

/// Every problem is local to this store or index. Text and connected
/// evidence are independent of these outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Issue {
    Unchecked(String),
    NoIndex,
    NoDimension,
    NoVectors,
    InvalidVectors,
    Inconclusive,
    UnknownModel,
    Unsupported,
    Conflict,
    Key(ModelError),
    Changed,
    NotRequested,
    Cancelled,
    Failed(String),
}

impl Issue {
    pub fn reason(&self) -> &str {
        match self {
            Self::Unchecked(reason) | Self::Failed(reason) => reason,
            Self::NoIndex => "No vector index",
            Self::NoDimension => "No positive dimension declared for this index",
            Self::NoVectors => "No values in the indexed property",
            Self::InvalidVectors => "Only zero, invalid or wrong-sized vectors found",
            Self::Inconclusive => "No usable vector in the bounded sample",
            Self::UnknownModel => "Unknown embedding model",
            Self::Unsupported => "Unsupported embedding model",
            Self::Conflict => "Conflicting embedding models",
            Self::Key(ModelError::MissingKey) => "No OpenAI key",
            Self::Key(_) => "Could not read the OpenAI key",
            Self::Changed => "The database or index changed",
            Self::NotRequested => "Search by meaning was not requested",
            Self::Cancelled => "Search by meaning stopped",
        }
    }

    pub fn remedy(&self) -> &str {
        match self {
            Self::NoIndex | Self::NoDimension => {
                "Identify the embedding property. Ask the owner to create a matching node vector index with its dimension in a separate write. Recheck."
            }
            Self::NoVectors | Self::InvalidVectors | Self::Inconclusive => {
                "Check the property, dimension and model. Preparing vectors separately changes the database and may send stored text to a provider. Review that data before proceeding."
            }
            Self::UnknownModel => {
                "Confirm which model created these vectors before remembering it for this database."
            }
            Self::Unsupported | Self::Conflict => {
                "Check the original model and declarations with the owner. Choose a compatible index or arrange a separate reviewed correction. Renaming a model cannot convert vectors."
            }
            Self::Key(_) => {
                "Add the OpenAI key in Settings → AI provider or restore keychain access. Recheck."
            }
            Self::Unchecked(_) | Self::Changed => {
                "Check access and the stored ontology, then recheck this database."
            }
            Self::NotRequested => "Review what OpenAI receives before submitting.",
            Self::Cancelled | Self::Failed(_) => {
                "Check the model and index, then submit again. A previous request may already have been sent."
            }
        }
    }
}

impl From<SessionError> for Issue {
    fn from(error: SessionError) -> Self {
        match error {
            SessionError::Cancelled => Self::Cancelled,
            SessionError::Unsupported { message } if message == meaning::NO_DIMENSION => {
                Self::NoDimension
            }
            SessionError::Unsupported { message } if message == meaning::CONFLICT => Self::Conflict,
            SessionError::Unsupported { message } if message == meaning::UNSUPPORTED => {
                Self::Unsupported
            }
            other => Self::Unchecked(other.to_string()),
        }
    }
}

#[derive(Clone, Debug)]
pub enum State {
    Ready,
    /// Rank is position + 1 within this index only. An empty vector is a
    /// completed search. A full page is limited to DEFAULT_NEIGHBOURS.
    Complete(Vec<SimilarHit>),
    Unavailable(Issue),
}

#[derive(Clone, Debug)]
pub struct Index {
    pub choice: VectorIndexChoice,
    pub target: Option<Target>,
    /// The usable sample was sparse. Similarity may be less informative.
    pub sparse: bool,
    pub state: State,
}

impl Index {
    pub fn model(&self) -> Option<&'static str> {
        supported(&self.target.as_ref()?.model.as_ref()?.0)
    }

    pub fn can_choose_model(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|target| matches!(target.model, None | Some((_, Source::Remembered))))
    }
}

#[derive(Clone, Debug)]
pub struct Report {
    pub origin: Origin,
    pub indexes: Vec<Index>,
}

impl Report {
    /// Only after confirming the original model for this database's
    /// undeclared properties. Never write metadata into the agent store.
    pub fn remember(&self, settings: &SettingsStore, name: &str) -> Result<(), Issue> {
        if !self.indexes.iter().any(Index::can_choose_model) {
            return Err(Issue::Conflict);
        }
        let model = supported(name).ok_or(Issue::Unsupported)?;
        self.origin.check_path().map_err(|_| Issue::Changed)?;
        let id = StoreIdentity::new(self.origin.path(), None);
        let mut prefs = settings
            .load_database(&id)
            .map_err(|e| Issue::Unchecked(e.to_string()))?;
        prefs.embedding_model = Some(model.into());
        settings.save_database(&id, &prefs);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Database {
    pub row: Row,
    pub result: Result<Report, Issue>,
}

impl Database {
    fn ready(&self) -> impl Iterator<Item = &Index> {
        self.result
            .iter()
            .flat_map(|report| &report.indexes)
            .filter(|index| matches!(index.state, State::Ready))
    }
}

#[derive(Clone)]
pub struct Plan {
    databases: Vec<Database>,
    settings: Option<SettingsStore>,
}

#[cfg(test)]
impl Plan {
    pub(super) fn recorded_snapshot(row: Row, session: &Session, cancel: &CancelToken) -> Self {
        Self {
            databases: vec![Database {
                row,
                result: inspect(session, None, cancel).map_err(Issue::from),
            }],
            settings: None,
        }
    }
}

/// Check or recheck selected rows only. No credentials in the plan.
/// A local-only search can omit this step altogether.
pub fn check(
    rows: &[Row],
    settings: Option<&SettingsStore>,
    secrets: &dyn Secrets,
    cancel: &CancelToken,
) -> Plan {
    let mut databases = read(rows, settings, cancel);
    if !cancel.is_cancelled() && databases.iter().any(|db| db.ready().next().is_some()) {
        let error = match secrets.get(SecretKey::ApiKey(ModelProvider::OpenAi)) {
            Ok(Some(_)) => None,
            Ok(None) => Some(ModelError::MissingKey),
            Err(_) => Some(ModelError::Keychain),
        };
        if let Some(error) = error {
            unavailable(&mut databases, None, Issue::Key(error));
        }
    }
    if cancel.is_cancelled() {
        unavailable(&mut databases, None, Issue::Cancelled);
    }
    Plan {
        databases,
        settings: settings.cloned(),
    }
}

fn unavailable(databases: &mut [Database], model: Option<&str>, issue: Issue) {
    for index in databases
        .iter_mut()
        .filter_map(|db| db.result.as_mut().ok())
        .flat_map(|report| &mut report.indexes)
    {
        if matches!(index.state, State::Ready) && (model.is_none() || index.model() == model) {
            index.state = State::Unavailable(issue.clone());
        }
    }
}

/// Lasts for one submitted search only. Keep first-read indexes in the
/// same order as the rows being reopened.
pub(super) struct Scan {
    before: Vec<Database>,
    settings: Option<SettingsStore>,
    replies: HashMap<&'static str, Embedding>,
}

impl Plan {
    pub fn databases(&self) -> &[Database] {
        &self.databases
    }

    /// Show before submission. OpenAI receives the exact typed text once
    /// per distinct model, in first selected database and index order.
    pub fn models(&self) -> Vec<&'static str> {
        let mut models = Vec::new();
        for model in self
            .databases
            .iter()
            .flat_map(Database::ready)
            .filter_map(Index::model)
        {
            if !models.contains(&model) {
                models.push(model);
            }
        }
        models
    }

    /// Approval includes every displayed row, even when readiness failed.
    /// An identifiable writer may remain busy throughout review and Send.
    pub(super) fn verify(
        self,
        settings: Option<&Path>,
        cancel: &CancelToken,
    ) -> Result<Verified, SessionError> {
        let path = settings
            .map(Path::to_owned)
            .or_else(|| self.settings.as_ref().map(SettingsStore::store_path));
        for db in &self.databases {
            if cancel.is_cancelled() {
                return Err(SessionError::Cancelled);
            }
            let observed = db.row.observe(path.clone())?;
            if !observed.same_observation(&db.row) {
                return Err(context::changed());
            }
        }
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        Ok(Verified(self))
    }
}

pub(super) struct Verified(Plan);

impl Verified {
    pub(super) fn prepare(
        self,
        text: &str,
        client: &dyn ModelClient,
        cancel: &CancelToken,
    ) -> Scan {
        let models = self.0.models();
        let mut results = self.0.databases;
        let mut replies = HashMap::new();
        for model in models {
            if cancel.is_cancelled() {
                break;
            }
            match meaning::embed_text(client, model, text, cancel) {
                Ok(embedding) => {
                    replies.insert(model, embedding);
                }
                Err(_) if cancel.is_cancelled() => break,
                Err(error) => unavailable(&mut results, Some(model), Issue::Failed(error)),
            }
        }
        if cancel.is_cancelled() {
            unavailable(&mut results, None, Issue::Cancelled);
        }

        Scan {
            before: results,
            settings: self.0.settings,
            replies,
        }
    }
}

fn read(rows: &[Row], settings: Option<&SettingsStore>, cancel: &CancelToken) -> Vec<Database> {
    let mut databases: Vec<_> = rows
        .iter()
        .map(|row| Database {
            row: row.clone(),
            result: Err(Issue::Cancelled),
        })
        .collect();
    if rows.is_empty() || cancel.is_cancelled() {
        return databases;
    }
    let settings = settings.cloned();
    let path = settings.as_ref().map(SettingsStore::store_path);
    let expected = rows.to_vec();
    let verification_path = path.clone();
    let readers = Reads::start_jobs(
        rows,
        path.as_deref(),
        move |i| context::verify(&expected[i], verification_path.clone()),
        move |_, session, stop| inspect(session, settings.as_ref(), stop),
    );
    let readers = match readers {
        Ok(pool) => pool,
        Err(error) => {
            for db in &mut databases {
                db.result = Err(Issue::Unchecked(error.to_string()));
            }
            return databases;
        }
    };
    while let Ok(Some(event)) = readers.wait(cancel) {
        if let Event::Done(i, result) = event {
            databases[i].result = finish(result, cancel);
        }
    }
    databases
}

fn finish(result: Result<Report, SessionError>, cancel: &CancelToken) -> Result<Report, Issue> {
    match result {
        // Stop can arrive while Reads::wait is blocked on the worker.
        _ if cancel.is_cancelled() => Err(Issue::Cancelled),
        Ok(report) if report.indexes.is_empty() => Err(Issue::NoIndex),
        other => other.map_err(Issue::from),
    }
}

fn inspect(
    session: &Session,
    settings: Option<&SettingsStore>,
    cancel: &CancelToken,
) -> Result<Report, SessionError> {
    let path = settings.map(SettingsStore::store_path);
    let origin =
        Origin::capture(session, path.as_deref()).map_err(|_| SessionError::Unsupported {
            message: "The database cannot be verified.".into(),
        })?;
    let options = RunOptions::background();
    let catalog = wait(Catalog::load(session, options), cancel)?;
    let indexes = inspect_indexes(session, settings, &origin, &catalog, None, cancel)?;
    Ok(Report { origin, indexes })
}

pub(super) fn declared_indexes(catalog: &Catalog) -> Vec<VectorIndexChoice> {
    // Include declared indexes even when their label has no nodes.
    let labels: Vec<_> = catalog
        .indexes
        .iter()
        .flat_map(|i| &i.labels_or_types)
        .cloned()
        .collect();
    vector_indexes_for(catalog, &labels)
}

fn inspect_indexes(
    session: &Session,
    settings: Option<&SettingsStore>,
    origin: &Origin,
    catalog: &Catalog,
    document: Option<Result<Arc<StoredDocument>, SessionError>>,
    cancel: &CancelToken,
) -> Result<Vec<Index>, SessionError> {
    let choices = declared_indexes(catalog);
    if choices.is_empty() {
        return Ok(Vec::new());
    }
    let remembered = settings
        .map(|s| s.load_database(&StoreIdentity::new(origin.path(), None)))
        .transpose()
        .map_err(|e| SessionError::Unsupported {
            message: e.to_string(),
        })?
        .and_then(|p| p.embedding_model);
    let dimensions = wait(meaning::dimensions(session), cancel);
    let mut document = document;
    let mut indexes = Vec::new();
    for choice in choices {
        if cancel.is_cancelled() {
            return Err(SessionError::Cancelled);
        }
        let target = dimensions
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|dimensions| meaning::dimension(dimensions, &choice))
            .and_then(|dimension| {
                let document = document
                    .get_or_insert_with(|| wait(ontology::observe(session), cancel).map(Arc::new))
                    .clone()?;
                wait(
                    meaning::resolve_observed(
                        session,
                        choice.clone(),
                        dimension,
                        document,
                        remembered.clone(),
                    ),
                    cancel,
                )
            });
        let mut index = Index {
            choice,
            target: None,
            sparse: false,
            state: State::Ready,
        };
        let ready = target.map_err(Issue::from).and_then(|target| {
            let dimension = target.dimension;
            let declared = target.model.is_some();
            index.target = Some(target);
            index.sparse = sample(session, &index.choice, dimension, cancel)?;
            if !declared {
                return Err(Issue::UnknownModel);
            }
            index.model().ok_or(Issue::Unsupported)
        });
        if let Err(issue) = ready {
            index.state = State::Unavailable(issue);
        }
        indexes.push(index);
    }
    Ok(indexes)
}

/// Require a usable value, without assuming a sample represents the entire
/// index. The extra row distinguishes exhausted and inconclusive samples.
fn sample(
    session: &Session,
    choice: &VectorIndexChoice,
    dimension: usize,
    cancel: &CancelToken,
) -> Result<bool, Issue> {
    let statement = format!(
        "MATCH (n:{}) WHERE n[$property] IS NOT NULL RETURN n[$property] LIMIT $limit",
        quote_name(&choice.label)
    );
    let params = Params::from([
        ("property".into(), Value::String(choice.property.clone())),
        (
            "limit".into(),
            Value::Integer(PROFILE_VECTOR_SAMPLE as i64 + 1),
        ),
    ]);
    let result = wait(
        session.run(statement, params, RunOptions::background()),
        cancel,
    )?;
    for row in result.rows.iter().take(PROFILE_VECTOR_SAMPLE as usize) {
        if let Some(value) = row.first().and_then(VectorData::from_value)
            && value.dimension() == dimension
            && value.values.iter().all(|v| v.is_finite())
        {
            let health = badges(&summary(&value.values), None);
            if !health.contains(&VectorBadge::AllZero) {
                return Ok(health.contains(&VectorBadge::Sparse));
            }
        }
    }
    Err(if result.rows.is_empty() {
        Issue::NoVectors
    } else if result.rows.len() > PROFILE_VECTOR_SAMPLE as usize {
        Issue::Inconclusive
    } else {
        Issue::InvalidVectors
    })
}

impl Scan {
    pub(super) fn in_snapshot(
        &self,
        i: usize,
        session: &Session,
        origin: &Origin,
        catalog: &Catalog,
        document: Result<Arc<StoredDocument>, SessionError>,
        cancel: &CancelToken,
    ) -> Result<Vec<Index>, Issue> {
        let db = &self.before[i];
        let before = db.result.as_ref().map_err(Clone::clone)?;
        if db.ready().next().is_none() {
            return Ok(before.indexes.clone());
        }
        let fresh = inspect_indexes(
            session,
            self.settings.as_ref(),
            origin,
            catalog,
            Some(document),
            cancel,
        )?;
        Ok(self.run(before, session, &fresh, cancel))
    }

    fn run(
        &self,
        before: &Report,
        session: &Session,
        fresh: &[Index],
        cancel: &CancelToken,
    ) -> Vec<Index> {
        let mut indexes = before.indexes.clone();
        for index in &mut indexes {
            if !matches!(index.state, State::Ready) {
                continue;
            }
            let same = fresh.iter().any(|new| {
                new.choice == index.choice
                    && new.target == index.target
                    && matches!(new.state, State::Ready)
            });
            if !same || before.origin.check_path().is_err() {
                index.state = State::Unavailable(Issue::Changed);
                continue;
            }
            index.state = match self.hits(session, index, cancel) {
                _ if cancel.is_cancelled() => State::Unavailable(Issue::Cancelled),
                Ok(hits) => State::Complete(hits),
                Err(issue) => State::Unavailable(issue),
            };
        }
        indexes
    }

    fn hits(
        &self,
        session: &Session,
        index: &Index,
        cancel: &CancelToken,
    ) -> Result<Vec<SimilarHit>, Issue> {
        let target = index.target.as_ref().ok_or(Issue::Changed)?;
        let model = index.model().ok_or(Issue::Changed)?;
        let embedding = self.replies.get(model).ok_or(Issue::Changed)?;
        let request = target.request(embedding).map_err(Issue::Failed)?;
        wait(
            find_similar(session, &request, RunOptions::background()),
            cancel,
        )
        .map_err(|error| Issue::Failed(error.to_string()))
    }
}

#[test]
fn stop_before_delivery_discards_only_the_late_report() {
    use crate::{engine::RelateEngine, session::Location};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("items.rl");
    let db = relate::Database::open(path.to_str().unwrap()).unwrap();
    db.connect()
        .unwrap()
        .query("CREATE VECTOR INDEX items FOR (n:Item) ON (n.embedding) OPTIONS {indexConfig:{`vector.dimensions`:4}}")
        .unwrap();
    drop(db);
    let session = Session::open_snapshot(&RelateEngine, &Location::path(&path)).unwrap();
    let cancel = CancelToken::new();
    let report = inspect(&session, None, &cancel).unwrap();
    let first = finish(Ok(report.clone()), &cancel);
    cancel.cancel();
    assert_eq!(finish(Ok(report), &cancel).unwrap_err(), Issue::Cancelled);
    assert!(first.is_ok());
}
