//! A `relate` command: its arguments and the child's environment (ADR-0053).

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::settings::SecretValue;

/// What output shows in place of a secret.
pub const REDACTED: &str = "<redacted>";

/// The variables Relate reads a Neo4j or Aura connection from (`relate pull --help`,
/// `relate push --help`). `NEO4J_USER` is Relate's alias of `NEO4J_USERNAME`.
pub const NEO4J_VARIABLES: [&str; 5] = [
    "NEO4J_URI",
    "NEO4J_USERNAME",
    "NEO4J_PASSWORD",
    "NEO4J_DATABASE",
    "NEO4J_USER",
];

#[derive(Clone, PartialEq, Eq)]
enum EnvValue {
    Plain(String),
    Secret(SecretValue),
}

/// The child's environment, beyond what it inherits from the app: variables set
/// and variables removed. A secret is held as a [`SecretValue`] and leaves it only
/// when the child process is built.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ChildEnv {
    set: BTreeMap<String, EnvValue>,
    remove: BTreeSet<String>,
    /// Secrets that are not a variable's whole value, such as the password
    /// inside `RELATE_AUTH=user:password`, redacted from output all the same.
    also_redact: Vec<SecretValue>,
}

impl ChildEnv {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets `name` to a value that may be shown, such as a URI.
    pub fn set_plain(&mut self, name: impl Into<String>, value: impl Into<String>) -> &mut Self {
        let name = name.into();
        self.remove.remove(&name);
        self.set.insert(name, EnvValue::Plain(value.into()));
        self
    }

    /// Sets `name` to a secret. It is never shown, logged or put in an argument.
    pub fn set_secret(&mut self, name: impl Into<String>, value: SecretValue) -> &mut Self {
        let name = name.into();
        self.remove.remove(&name);
        self.set.insert(name, EnvValue::Secret(value));
        self
    }

    /// Removes `name` from the child's environment, whatever the app inherited.
    pub fn remove(&mut self, name: impl Into<String>) -> &mut Self {
        let name = name.into();
        self.set.remove(&name);
        self.remove.insert(name);
        self
    }

    /// Also redacts `value` from the command's output, shown command and
    /// errors, when it is part of a variable's value rather than all of it.
    pub fn redact_also(&mut self, value: SecretValue) -> &mut Self {
        self.also_redact.push(value);
        self
    }

    /// Applies `other` over this one: each of its variables set or removed wins.
    pub fn merge(&mut self, other: &ChildEnv) -> &mut Self {
        for name in &other.remove {
            self.remove(name.clone());
        }
        for (name, value) in &other.set {
            self.remove.remove(name);
            self.set.insert(name.clone(), value.clone());
        }
        self.also_redact.extend(other.also_redact.iter().cloned());
        self
    }

    /// The names set, in order; secrets included, values not.
    pub fn set_names(&self) -> impl Iterator<Item = &str> {
        self.set.keys().map(String::as_str)
    }

    /// The names removed, in order.
    pub fn removed_names(&self) -> impl Iterator<Item = &str> {
        self.remove.iter().map(String::as_str)
    }

    fn redactor(&self) -> Redactor {
        Redactor(
            self.set
                .values()
                .filter_map(|value| match value {
                    EnvValue::Secret(secret) => Some(secret.clone()),
                    EnvValue::Plain(_) => None,
                })
                .chain(self.also_redact.iter().cloned())
                .collect(),
        )
    }
}

impl fmt::Debug for ChildEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Names only: the runner never prints the child's environment.
        f.debug_struct("ChildEnv")
            .field("set", &self.set.keys().collect::<Vec<_>>())
            .field("remove", &self.remove)
            .finish()
    }
}

/// A Neo4j or Aura connection for pull and push (ADR-0052). The password stays a
/// [`SecretValue`] until the child's environment is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neo4jCredential {
    pub uri: String,
    pub username: String,
    pub password: SecretValue,
    pub database: Option<String>,
    /// Whether the connection may use a plain-text scheme (`--allow-plaintext`).
    pub allow_plaintext: bool,
}

impl Neo4jCredential {
    /// `--allow-plaintext` when the connection allows it, otherwise nothing (ADR-0052).
    pub fn plaintext_args(&self) -> Vec<OsString> {
        if self.allow_plaintext {
            vec![OsString::from("--allow-plaintext")]
        } else {
            Vec::new()
        }
    }
}

/// The child environment for a Neo4j connection, or for none (ADR-0053): each of
/// `NEO4J_URI`, `NEO4J_USERNAME`, `NEO4J_PASSWORD` and `NEO4J_DATABASE` is set or
/// removed, and `NEO4J_USER` is always removed, so a value inherited from the shell
/// that started the app never reaches the child.
pub fn neo4j_env(credential: Option<&Neo4jCredential>) -> ChildEnv {
    let mut env = ChildEnv::new();
    for name in NEO4J_VARIABLES {
        env.remove(name);
    }
    if let Some(credential) = credential {
        env.set_plain("NEO4J_URI", credential.uri.clone());
        env.set_plain("NEO4J_USERNAME", credential.username.clone());
        env.set_secret("NEO4J_PASSWORD", credential.password.clone());
        if let Some(database) = &credential.database {
            env.set_plain("NEO4J_DATABASE", database.clone());
        }
    }
    env
}

/// A `relate` command: arguments, each value its own argument and never joined
/// into a command line, and the child's environment. The runner supplies the
/// program, the CLI it found and checked.
///
/// A new command removes the `NEO4J_*` variables ([`neo4j_env`] with no credential),
/// so a command that needs a connection sets it with [`CliCommand::env`].
#[derive(Clone, PartialEq, Eq)]
pub struct CliCommand {
    args: Vec<OsString>,
    env: ChildEnv,
}

impl Default for CliCommand {
    fn default() -> Self {
        Self::new()
    }
}

impl CliCommand {
    pub fn new() -> Self {
        Self {
            args: Vec::new(),
            env: neo4j_env(None),
        }
    }

    /// Adds one argument. A value with spaces or shell characters stays one
    /// argument: no shell is involved.
    pub fn arg(mut self, arg: impl Into<OsString>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds several arguments, each its own.
    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Applies `env` over the command's environment.
    pub fn env(mut self, env: &ChildEnv) -> Self {
        self.env.merge(env);
        self
    }

    /// The arguments, in order.
    pub fn arguments(&self) -> &[OsString] {
        &self.args
    }

    /// The child's environment.
    pub fn child_env(&self) -> &ChildEnv {
        &self.env
    }

    /// The equivalent command for screens and the clipboard (ADR-0007): the
    /// variables set, then `relate` and the arguments, quoted for a POSIX shell.
    /// A secret shows as `NAME=<password>` or `NAME=<secret>`, never its value.
    /// Variables removed are not shown. Quoting is for display only; the command
    /// runs with no shell.
    pub fn shown(&self) -> String {
        self.shown_with("relate")
    }

    /// [`shown`](Self::shown) with the full path of `program`, the CLI found,
    /// in place of the word `relate`, so the screen says which CLI runs.
    pub fn shown_as(&self, program: &Path) -> String {
        self.shown_with(&shell_quote(&program.to_string_lossy()))
    }

    /// The shown command with `program`, already quoted, as its program.
    fn shown_with(&self, program: &str) -> String {
        let mut parts = Vec::new();
        for (name, value) in &self.env.set {
            let value = match value {
                EnvValue::Plain(plain) => shell_quote(plain),
                EnvValue::Secret(_) if name.ends_with("PASSWORD") => "<password>".to_owned(),
                EnvValue::Secret(_) => "<secret>".to_owned(),
            };
            parts.push(format!("{name}={value}"));
        }
        parts.push(program.to_owned());
        parts.extend(
            self.args
                .iter()
                .map(|arg| shell_quote(&arg.to_string_lossy())),
        );
        // A secret has no place in an argument; should one get there, it is still
        // not shown.
        self.redact(&parts.join(" "))
    }

    /// `text` with every secret of this command replaced by [`REDACTED`].
    pub fn redact(&self, text: &str) -> String {
        self.redactor().redact(text)
    }

    pub(crate) fn redactor(&self) -> Redactor {
        self.env.redactor()
    }

    /// The process to spawn: `program` with the arguments, every variable set or
    /// removed, standard input closed and standard output and error piped.
    pub(crate) fn to_std(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        command.args(&self.args);
        for name in &self.env.remove {
            command.env_remove(name);
        }
        for (name, value) in &self.env.set {
            let value: &OsStr = match value {
                EnvValue::Plain(plain) => plain.as_ref(),
                // ADR-0053: this is the one place a secret is exposed. It goes to the
                // child's environment only, never to an argument, a file or a log.
                EnvValue::Secret(secret) => secret.expose().as_ref(),
            };
            command.env(name, value);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The Windows creation flags (its own process group, and no console window
        // of its own) are set where it is spawned, by the guard in `guard.rs`.
        command
    }
}

impl fmt::Debug for CliCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CliCommand").field(&self.shown()).finish()
    }
}

/// The secrets of one command, to check its output with. Owned, so a reader
/// thread can keep it.
#[derive(Clone, Default)]
pub(crate) struct Redactor(Vec<SecretValue>);

impl Redactor {
    pub(crate) fn redact(&self, text: &str) -> String {
        self.0.iter().fold(text.to_owned(), |text, secret| {
            secret.replace_in(&text, REDACTED)
        })
    }
}

/// `value` as one word of a POSIX shell command line, for display.
fn shell_quote(value: &str) -> String {
    let plain = !value.is_empty()
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:=@,+%".contains(c));
    if plain {
        value.to_owned()
    } else {
        format!("'{}'", value.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credential(database: Option<&str>, allow_plaintext: bool) -> Neo4jCredential {
        Neo4jCredential {
            uri: "neo4j+s://example.databases.neo4j.io".to_owned(),
            username: "neo4j".to_owned(),
            password: SecretValue::new("hunter2-pw"),
            database: database.map(str::to_owned),
            allow_plaintext,
        }
    }

    /// What `to_std` sets: `Some(value)` for a variable set, `None` for one removed.
    fn envs(command: &CliCommand) -> BTreeMap<String, Option<String>> {
        command
            .to_std(Path::new("relate"))
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect()
    }

    #[test]
    fn a_new_command_removes_every_neo4j_variable() {
        let envs = envs(&CliCommand::new().arg("--version"));
        for name in NEO4J_VARIABLES {
            assert_eq!(envs.get(name), Some(&None), "{name} must be removed");
        }
    }

    #[test]
    fn a_credential_sets_four_variables_and_removes_the_alias() {
        let command = CliCommand::new()
            .arg("pull")
            .env(&neo4j_env(Some(&credential(Some("movies"), false))));
        let envs = envs(&command);
        let some = |v: &str| Some(Some(v.to_owned()));
        assert_eq!(
            envs.get("NEO4J_URI").cloned(),
            some("neo4j+s://example.databases.neo4j.io")
        );
        assert_eq!(envs.get("NEO4J_USERNAME").cloned(), some("neo4j"));
        assert_eq!(envs.get("NEO4J_PASSWORD").cloned(), some("hunter2-pw"));
        assert_eq!(envs.get("NEO4J_DATABASE").cloned(), some("movies"));
        assert_eq!(envs.get("NEO4J_USER").cloned(), Some(None));
    }

    #[test]
    fn a_credential_without_a_database_removes_it() {
        let command = CliCommand::new().env(&neo4j_env(Some(&credential(None, false))));
        assert_eq!(envs(&command).get("NEO4J_DATABASE"), Some(&None));
    }

    #[test]
    fn plaintext_is_an_argument_only_when_allowed() {
        assert!(credential(None, false).plaintext_args().is_empty());
        assert_eq!(
            credential(None, true).plaintext_args(),
            vec![OsString::from("--allow-plaintext")]
        );
    }

    #[test]
    fn the_shown_command_names_the_password_variable_not_its_value() {
        let command = CliCommand::new()
            .args(["pull", "--json"])
            .arg("my db")
            .arg("it's")
            .arg("")
            .env(&neo4j_env(Some(&credential(Some("movies"), false))));
        assert_eq!(
            command.shown(),
            "NEO4J_DATABASE=movies NEO4J_PASSWORD=<password> \
             NEO4J_URI=neo4j+s://example.databases.neo4j.io NEO4J_USERNAME=neo4j \
             relate pull --json 'my db' 'it'\\''s' ''"
        );
        assert!(!format!("{command:?}").contains("hunter2-pw"));
        assert!(!format!("{:?}", command.child_env()).contains("hunter2-pw"));
    }

    #[test]
    fn other_secrets_show_as_secret() {
        let mut env = ChildEnv::new();
        env.set_secret("RELATE_TOKEN", SecretValue::new("tok-123"));
        let command = CliCommand::new().arg("serve").env(&env);
        assert_eq!(command.shown(), "RELATE_TOKEN=<secret> relate serve");
    }

    #[test]
    fn a_secret_in_an_argument_is_still_not_shown() {
        let command = CliCommand::new()
            .arg("--oops=hunter2-pw")
            .env(&neo4j_env(Some(&credential(None, false))));
        assert!(!command.shown().contains("hunter2-pw"));
        assert!(command.shown().contains("--oops=<redacted>"));
    }

    #[test]
    fn redact_replaces_every_secret() {
        let mut env = ChildEnv::new();
        env.set_secret("A", SecretValue::new("alpha"))
            .set_secret("B", SecretValue::new("beta"))
            .set_secret("EMPTY", SecretValue::new(""))
            .set_plain("C", "gamma");
        let command = CliCommand::new().env(&env);
        assert_eq!(
            command.redact("alpha beta gamma alpha"),
            "<redacted> <redacted> gamma <redacted>"
        );
    }

    #[test]
    fn set_and_remove_replace_each_other() {
        let mut env = ChildEnv::new();
        env.set_plain("X", "1").remove("X");
        assert_eq!(env.set_names().count(), 0);
        assert_eq!(env.removed_names().collect::<Vec<_>>(), ["X"]);
        env.set_plain("X", "2");
        assert_eq!(env.set_names().collect::<Vec<_>>(), ["X"]);
        assert_eq!(env.removed_names().count(), 0);
    }

    #[test]
    fn quoting_leaves_plain_words_alone() {
        assert_eq!(shell_quote("--format=json"), "--format=json");
        assert_eq!(shell_quote("/tmp/a.rl"), "/tmp/a.rl");
        assert_eq!(shell_quote("a;b"), "'a;b'");
        assert_eq!(shell_quote("$HOME"), "'$HOME'");
    }

    #[test]
    fn shown_as_writes_the_program_path() {
        let mut env = ChildEnv::new();
        env.set_secret("RELATE_TOKEN", SecretValue::new("tok-123"));
        let command = CliCommand::new()
            .arg("serve")
            .arg("--oops=tok-123")
            .env(&env);
        assert_eq!(
            command.shown_as(Path::new("/opt/homebrew/bin/relate")),
            "RELATE_TOKEN=<secret> /opt/homebrew/bin/relate serve --oops=<redacted>"
        );
        assert_eq!(
            command.shown_as(Path::new("/opt/My Tools/relate")),
            "RELATE_TOKEN=<secret> '/opt/My Tools/relate' serve --oops=<redacted>"
        );
        assert!(!command.shown_as(Path::new("relate")).contains("tok-123"));
        assert_eq!(command.shown_as(Path::new("relate")), command.shown());
    }
}
