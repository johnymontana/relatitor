//! HTTP Query API sync through the installed CLI (#86, ADR-0046/52/53).
//! Only a reviewed, private copy of the local store can be pushed.
use crate::{
    cli::{CliCommand, CliRunner, CliStatus, Neo4jCredential, neo4j_env},
    engine::RelateEngine,
    operate::clone::{ClonePlan, StoreCounts, count_store, run_clone},
    settings::{SecretKey, SecretValue, Secrets},
};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;
type Result<T> = std::result::Result<T, String>;
const TIMEOUT: Duration = Duration::from_secs(3600);

/// The persistable part of a connection. A password can never be serialized
/// as a field or saved in the URI. The id is independent of the user and host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub(crate) id: u128,
    pub(crate) name: String,
    pub(crate) uri: String,
    pub(crate) username: String,
    pub(crate) database: Option<String>,
    pub(crate) plain: bool,
    pub(crate) saved: bool,
}
fn decode(input: &str) -> Result<String> {
    percent_encoding::percent_decode_str(input)
        .decode_utf8()
        .map(|s| s.to_string())
        .map_err(|_| "Invalid text in the endpoint.".into())
}

impl Connection {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn uri(&self) -> &str {
        &self.uri
    }
    pub fn username(&self) -> &str {
        &self.username
    }
    pub fn database(&self) -> Option<&str> {
        self.database.as_deref()
    }
    pub fn saved(&self) -> bool {
        self.saved
    }
    pub fn plain(&self) -> bool {
        self.plain
    }
    pub fn key(&self) -> SecretKey {
        SecretKey::Neo4j(self.id)
    }

    pub fn password(&self, keys: &dyn Secrets) -> Result<SecretValue> {
        keys.get(self.key())
            .map_err(|_| "The keychain is unavailable. Enter the password again.")?
            .ok_or_else(|| "No password was found. Enter it again.".into())
    }
    pub fn forget(&self, keys: &dyn Secrets) -> Result<()> {
        if self.saved {
            keys.delete(self.key())
                .map_err(|_| "Could not remove the keychain entry.")?;
        }
        Ok(())
    }
    pub fn credentials(&self, password: SecretValue) -> Result<Login> {
        self.validate()?;
        if password.expose().is_empty() || password.expose().contains('\0') {
            return Err("Enter a password.".into());
        }
        Ok(Login {
            connection: self.clone(),
            password,
        })
    }
    pub(crate) fn validate(&self) -> Result<()> {
        let uri =
            reqwest::Url::parse(&self.uri).map_err(|_| "Enter a valid Query API endpoint.")?;
        if uri.host_str().is_none()
            || !uri.username().is_empty()
            || uri.password().is_some()
            || uri.query().is_some()
            || uri.fragment().is_some()
            || !matches!(uri.path(), "" | "/")
            || !matches!(uri.scheme(), "http" | "https" | "neo4j+s")
        {
            return Err("Use the HTTP Query API origin or an Aura neo4j+s URI without a path, query or fragment.".into());
        }
        if uri.scheme() == "http"
            && !self.plain
            && !matches!(uri.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
        {
            return Err(
                "Use HTTPS or explicitly allow sending the password over unencrypted HTTP.".into(),
            );
        }
        if self.name.is_empty()
            || self.username.is_empty()
            || self.username.contains([':', '\n', '\r', '\0'])
            || self.database.as_ref().is_some_and(|db| {
                !db.chars()
                    .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_' | '.'))
                    || db == "."
                    || db == ".."
            })
        {
            return Err("Enter a display name, username and valid database name.".into());
        }
        Ok(())
    }
}
#[derive(Debug, Clone)]
pub struct Login {
    connection: Connection,
    password: SecretValue,
}
impl Login {
    pub fn connection(&self) -> &Connection {
        &self.connection
    }
    pub fn new(
        name: &str,
        uri: &str,
        user: &str,
        database: &str,
        plain: bool,
        password: SecretValue,
    ) -> Result<Self> {
        let mut url = reqwest::Url::parse(uri.trim()).map_err(|_| "Enter the Query API URI.")?;
        let embedded_user = decode(url.username())?;
        let embedded_password = url.password().map(decode).transpose()?;
        url.set_password(None).map_err(|_| "Invalid endpoint.")?;
        url.set_username("").map_err(|_| "Invalid endpoint.")?;
        let username = if embedded_user.is_empty() {
            user.trim().to_string()
        } else {
            embedded_user
        };
        let password = embedded_password.map(SecretValue::new).unwrap_or(password);
        let database = database.trim();
        let connection = Connection {
            id: {
                let mut id = [0; 16];
                getrandom::fill(&mut id).map_err(|_| "Could not generate a connection id.")?;
                u128::from_le_bytes(id)
            },
            name: name.trim().into(),
            uri: url.as_str().trim_end_matches('/').to_owned(),
            username,
            database: (!database.is_empty()).then(|| database.to_owned()),
            plain: plain && url.scheme() == "http",
            saved: false,
        };
        connection.credentials(password)
    }
    pub fn save(&mut self, secrets: &dyn Secrets) -> Result<()> {
        secrets
            .set(self.connection.key(), &self.password)
            .map_err(|_| "The password could not be saved in the keychain.")?;
        self.connection.saved = true;
        Ok(())
    }
    fn command(&self) -> CliCommand {
        CliCommand::new().env(&neo4j_env(Some(&Neo4jCredential {
            uri: self.connection.uri.clone(),
            username: self.connection.username.clone(),
            password: self.password.clone(),
            database: self.connection.database.clone(),
            allow_plaintext: self.connection.plain,
        })))
    }
    fn flags(&self, command: CliCommand) -> CliCommand {
        if self.connection.plain {
            command.arg("--allow-plaintext")
        } else {
            command
        }
    }
}
fn executable(runner: &dyn CliRunner) -> Result<PathBuf> {
    match runner.status() {
        CliStatus::Ready { program, .. } => Ok(program),
        status => Err(status.message()),
    }
}

/// Labels are bound as a list, never interpolated into the query text.
#[derive(Debug)]
pub struct Pull {
    pub target: PathBuf,
    pub labels: Vec<String>,
    pub limit: Option<u32>,
}
impl Pull {
    fn command(&self, login: &Login, target: &Path) -> Result<CliCommand> {
        if self.limit == Some(0) {
            return Err("Choose a positive row limit.".into());
        }
        let mut query = "MATCH (n)".to_string();
        let mut args = login
            .command()
            .args(["--json", "pull", "--database"])
            .arg(target);
        if !self.labels.is_empty() {
            query.push_str(" WHERE any(label IN labels(n) WHERE label IN $labels)");
            args = args.arg("--param").arg(format!(
                "labels={}",
                serde_json::to_string(&self.labels).map_err(|_| "Invalid labels.")?
            ));
        }
        query.push_str(" OPTIONAL MATCH (n)-[r]->(m) RETURN n,r,m");
        if let Some(limit) = self.limit {
            query.push_str(" LIMIT $cap");
            args = args.arg("--param").arg(format!("cap={limit}"));
        }
        Ok(login.flags(args.arg("--query").arg(query)))
    }
    pub fn prepare(&self, login: Login, runner: &dyn CliRunner) -> Result<PullPlan> {
        let program = executable(runner)?;
        if !self.target.is_absolute()
            || self.target.extension().is_none_or(|ext| ext != "rl")
            || self.target.try_exists().unwrap_or(true)
        {
            return Err("Choose a new .rl file in an existing folder.".into());
        }
        let folder = tempfile::Builder::new()
            .prefix(".relatitor-pull-")
            .tempdir_in(self.target.parent().ok_or("Choose a destination.")?)
            .map_err(|_| "Cannot prepare the destination folder.")?;
        let scratch = folder.path().join("pull.rl");
        let command = self.command(&login, &scratch)?;
        Ok(PullPlan {
            program,
            command,
            scratch,
            target: self.target.clone(),
            _folder: folder,
            connection: login.connection,
        })
    }
}
#[derive(Debug)]
pub struct PullPlan {
    program: PathBuf,
    command: CliCommand,
    scratch: PathBuf,
    target: PathBuf,
    _folder: TempDir,
    connection: Connection,
}
impl PullPlan {
    pub fn target(&self) -> &Path {
        &self.target
    }
    pub fn connection(&self) -> &Connection {
        &self.connection
    }
    pub fn command(&self) -> String {
        self.command.shown_as(&self.program)
    }
    pub fn confirm(self, runner: &dyn CliRunner) -> Result<StoreCounts> {
        if executable(runner)? != self.program || self.target.try_exists().unwrap_or(true) {
            return Err("The executable or destination changed. Review the pull again.".into());
        }
        // Relate 1.6.0 accepts global --json but pull still prints screen text.
        // Use only the exit code, then read and verify the store through the engine.
        if !runner
            .run(&self.command, TIMEOUT)
            .map_err(|_| "Could not complete the pull.")?
            .success()
        {
            return Err(
                "Pull failed. Check the connection, database and access permissions.".into(),
            );
        }
        let counts = count_store(&RelateEngine, &self.scratch)
            .map_err(|_| "The pulled database could not be read.")?;
        fs::hard_link(&self.scratch,&self.target).map_err(|_|"Could not publish the new .rl file without overwriting an existing path. Choose a folder that supports hard links.")?;
        Ok(counts)
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushReport {
    pub dry_run: bool,
    pub entities: Vec<EntityReport>,
    pub statements_sent: u64,
    pub rows_sent: u64,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityReport {
    pub entity: String,
    pub kind: String,
    pub total: u64,
    pub merge_key: Vec<String>,
    pub statement: String,
    pub batches: u64,
    pub skipped: Skipped,
}
#[derive(Debug, Deserialize)]
pub struct Skipped {
    pub unkeyed: u64,
}

fn push_report(runner: &dyn CliRunner, command: &CliCommand, preview: bool) -> Result<PushReport> {
    let err = if preview {
        "Push preview failed. Check the database and connection."
    } else {
        "Push did not complete. Some batches may have reached the remote. Inspect it before retrying."
    };
    let output = runner.run(command, TIMEOUT).map_err(|_| err)?;
    if !output.success() {
        return Err(err.into());
    }
    let report = output.json::<PushReport>().map_err(|_| err)?;
    if report.dry_run != preview
        || preview && (report.statements_sent != 0 || report.rows_sent != 0)
    {
        return Err("Unexpected remote activity or incorrect push report. Check the endpoint before continuing.".into());
    }
    Ok(report)
}

#[derive(Debug)]
pub struct PushPlan {
    program: PathBuf,
    command: CliCommand,
    preview: PushReport,
    connection: Connection,
    folder: TempDir,
    stamp: Vec<(PathBuf, [u8; 32])>,
}
impl PushPlan {
    pub fn connection(&self) -> &Connection {
        &self.connection
    }
    pub fn review(source: &Path, login: Login, runner: &dyn CliRunner) -> Result<Self> {
        let program = executable(runner)?;
        let folder = tempfile::Builder::new()
            .prefix("relatitor-push-")
            .tempdir()
            .map_err(|_| "Cannot create a private snapshot.")?;
        let target = folder.path().join("source.rl");
        let cloned = run_clone(
            &RelateEngine,
            &ClonePlan {
                source: source.into(),
                target: target.clone(),
                format: None,
            },
        )
        .map_err(|_| "Could not prepare the source snapshot. Close the writer and try again.")?;
        if !cloned.matches() {
            return Err("Snapshot counts changed. Preview again.".into());
        }
        let command = login.flags(
            login
                .command()
                .args(["push", "--json", "--to"])
                .arg(&login.connection.uri)
                .arg("--database")
                .arg(target),
        );
        let preview = push_report(runner, &command.clone().arg("--dry-run"), true)?;
        let stamp = super::import::stamps(&folder)?;
        Ok(Self {
            program,
            command,
            preview,
            connection: login.connection,
            folder,
            stamp,
        })
    }
    pub fn command(&self) -> String {
        self.command.shown_as(&self.program)
    }
    pub fn preview(&self) -> &PushReport {
        &self.preview
    }
    pub fn confirm(self, runner: &dyn CliRunner) -> Result<PushReport> {
        if executable(runner)? != self.program || super::import::stamps(&self.folder)? != self.stamp
        {
            return Err(
                "The reviewed snapshot or Relate executable changed. Preview again.".into(),
            );
        }
        push_report(runner, &self.command, false)
    }
}

impl Login {
    /// Read an Aura download as data once. No shell evaluation or retained path.
    pub fn from_download(path: &Path) -> Result<Self> {
        use std::io::Read;
        let mut contents = String::new();
        let file = fs::File::open(path).map_err(|_| "Cannot open the credentials download.")?;
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 65536)
        {
            return Err("Choose a small Aura credentials file.".into());
        }
        file.take(65537)
            .read_to_string(&mut contents)
            .map_err(|_| "The credentials must be UTF-8 text.")?;
        if contents.len() > 65536 {
            return Err("Choose a small Aura credentials file.".into());
        }
        let vars: std::collections::BTreeMap<_, _> = contents
            .lines()
            .map(str::trim)
            .filter(|s| !s.starts_with('#'))
            .filter_map(|s| s.split_once('='))
            .map(|(name, raw)| {
                let raw = raw.trim();
                let value = raw
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .or_else(|| raw.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                    .unwrap_or(raw);
                (name.trim(), value)
            })
            .collect();
        let get = |key| vars.get(key).copied().unwrap_or_default();
        let name = get("AURA_INSTANCENAME");
        let mut uri = get("NEO4J_URI");
        if uri.is_empty() {
            return Err("No NEO4J_URI found in this download.".into());
        }
        uri = uri.trim();
        let user = get("NEO4J_USERNAME");
        Self::new(
            if name.is_empty() { "Aura" } else { name },
            uri,
            if user.is_empty() {
                get("NEO4J_USER")
            } else {
                user
            },
            get("NEO4J_DATABASE"),
            false,
            SecretValue::new(get("NEO4J_PASSWORD")),
        )
    }
}
