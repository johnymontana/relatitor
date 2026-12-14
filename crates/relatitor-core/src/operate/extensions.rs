//! Command-kind extensions (#87, ADR-0046). Discovery never launches an
//! extension. Only the reviewed command goes through the installed host.
use crate::{
    cli::{ChildEnv, CliCommand, CliRunner, CliStatus},
    engine::RelateEngine,
    operate::clone::{StoreCounts, count_store},
};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;
type Result<T> = std::result::Result<T, String>;
const MAX_MANIFEST: u64 = 512 * 1024;
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Flag {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
    #[serde(default)]
    pub description: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Positional {
    pub name: String,
}
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub positional: Option<Positional>,
    #[serde(default)]
    pub flags: Vec<Flag>,
    #[serde(default)]
    hidden: bool,
    executable: PathBuf,
}
#[derive(Debug, Clone)]
pub struct Package {
    manifest: Manifest,
    dir: PathBuf,
    seal: [u8; 32],
}
fn name_ok(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
fn program(runner: &dyn CliRunner) -> Result<PathBuf> {
    match runner.status() {
        CliStatus::Ready { program, .. } => Ok(program),
        s => Err(s.message()),
    }
}
fn environment() -> ChildEnv {
    let mut env = ChildEnv::new();
    for key in ["RELATE_AUTH", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"] {
        env.remove(key);
    }
    env
}
fn root() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            let dirs = directories::BaseDirs::new()?;
            Some(if cfg!(windows) {
                dirs.config_dir().to_path_buf()
            } else {
                dirs.home_dir().join(".config")
            })
        })
        .ok_or("Cannot find the extension configuration directory.")?;
    Ok(base.join("relate/extensions"))
}
pub fn installed(runner: &dyn CliRunner) -> Result<Vec<Package>> {
    program(runner)?;
    // Relate 1.6 prints a table even with global --json. The manifest is
    // its machine-readable declaration. Do not parse the host's messages.
    let list = CliCommand::new()
        .env(&environment())
        .args(["--json", "extension", "list"]);
    if !runner
        .run(&list, Duration::from_secs(15))
        .map_err(|_| "Cannot list installed extensions.")?
        .success()
    {
        return Err("The installed CLI could not list extensions.".into());
    }
    discover(&root()?)
}
fn discover(root: &Path) -> Result<Vec<Package>> {
    let dirs = match fs::read_dir(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("Cannot read the installed extension folder.".into()),
        Ok(d) => d,
    };
    let mut packages = Vec::new();
    for item in dirs.flatten() {
        if !item.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        if let Ok(package) = Package::read(&item.path()) {
            packages.push(package)
        }
    }
    packages.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));
    Ok(packages)
}

impl Package {
    fn read(dir: &Path) -> Result<Self> {
        use sha2::{Digest, Sha256};
        let path = dir.join("extension.json");
        let invalid = "Invalid or unsupported extension package.";
        if !path
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_MANIFEST)
        {
            return Err(invalid.into());
        }
        let bytes = fs::read(path).map_err(|_| invalid)?;
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
        if manifest.hidden
            || manifest.kind != "command"
            || !name_ok(&manifest.name)
            || dir.file_name() != Some(manifest.name.as_ref())
            || manifest
                .flags
                .iter()
                .any(|f| !name_ok(&f.name) || f.name == "database")
            || manifest.executable.is_absolute()
            || manifest
                .executable
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(invalid.into());
        }
        let program = dir.join(&manifest.executable);
        if !program.is_file()
            || !program
                .canonicalize()
                .map_err(|_| invalid)?
                .starts_with(dir.canonicalize().map_err(|_| invalid)?)
        {
            return Err(invalid.into());
        }
        use std::io::Read;
        let mut digest = Sha256::new();
        digest.update(Sha256::digest(&bytes));
        let mut source = fs::File::open(program).map_err(|_| invalid)?;
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = source.read(&mut chunk).map_err(|_| invalid)?;
            if n == 0 {
                break;
            }
            digest.update(&chunk[..n]);
        }
        Ok(Self {
            manifest,
            dir: dir.to_owned(),
            seal: digest.finalize().into(),
        })
    }
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    pub fn arguments(&self, positional: &str, values: &[String]) -> Result<Vec<String>> {
        let mut args = Vec::new();
        if self.manifest.positional.is_some() && !positional.is_empty() {
            args.push(positional.to_owned())
        }
        if values.len() != self.manifest.flags.len() {
            return Err("The form no longer matches this package.".into());
        }
        for (flag, value) in self.manifest.flags.iter().zip(values) {
            if value.is_empty() {
                continue;
            }
            let arg = format!("--{}", flag.name);
            match flag.kind.as_str() {
                "boolean" if value == "true" => args.push(arg),
                "boolean" if value == "false" => {}
                "boolean" => return Err(format!("{} takes true or false.", flag.name)),
                "integer" if value.parse::<i64>().is_err() => {
                    return Err(format!("{} needs an integer.", flag.name));
                }
                "repeatable" => {
                    let list: Vec<String> = serde_json::from_str(value)
                        .map_err(|_| format!("Enter {} as a JSON list of strings.", flag.name))?;
                    for item in list {
                        args.push(arg.clone());
                        args.push(item)
                    }
                }
                _ => {
                    args.push(arg);
                    args.push(value.clone())
                }
            }
        }
        Ok(args)
    }
    pub fn review(
        &self,
        runner: &dyn CliRunner,
        target: &Path,
        args: Vec<String>,
    ) -> Result<Review> {
        let program = program(runner)?;
        if !target.is_absolute()
            || target.extension().is_none_or(|ext| ext != "rl")
            || target.symlink_metadata().is_ok()
        {
            return Err("Choose a new .rl file in an existing folder.".into());
        }
        if args.iter().any(|a| {
            a.contains('\0') || a == "--" || a.starts_with("-d") || a.starts_with("--database")
        }) {
            return Err("Choose the output path in the destination field only.".into());
        }
        let folder = tempfile::Builder::new()
            .prefix(".relatitor-run-")
            .tempdir_in(target.parent().ok_or("Choose a folder.")?)
            .map_err(|_| "Cannot create a temporary output beside the requested file.")?;
        let output = folder.path().join("result.rl");
        let command = CliCommand::new()
            .env(&environment())
            .args(["--json", "run", &self.manifest.name])
            .args(args)
            .arg("--database")
            .arg(&output);
        Ok(Review {
            program,
            package: self.clone(),
            command,
            _folder: folder,
            output,
            target: target.into(),
        })
    }
}
pub fn raw(text: &str) -> Result<Vec<String>> {
    serde_json::from_str(text)
        .map_err(|_| "Enter a JSON array of strings. Each string is one argument.".into())
}
#[derive(Debug)]
pub struct Review {
    program: PathBuf,
    package: Package,
    command: CliCommand,
    _folder: TempDir,
    output: PathBuf,
    target: PathBuf,
}
impl Review {
    pub fn command(&self) -> String {
        self.command.shown_as(&self.program)
    }
    pub fn target(&self) -> &Path {
        &self.target
    }
    pub fn output(&self) -> &Path {
        &self.output
    }
    pub fn confirm(
        self,
        runner: &dyn CliRunner,
        mut progress: impl FnMut(u64, Option<String>),
    ) -> Result<StoreCounts> {
        if program(runner)? != self.program
            || self.target.symlink_metadata().is_ok()
            || self.output.symlink_metadata().is_ok()
            || Package::read(&self.package.dir)?.seal != self.package.seal
        {
            return Err("The CLI, package or destination changed. Review again.".into());
        }
        let exit = runner
            .run_events(&self.command, Duration::from_secs(3600), &mut |event| {
                let bytes = fs::metadata(&self.output).map_or(0, |m| m.len());
                let json = event.map(|value| value.to_string().chars().take(512).collect());
                progress(bytes, json);
            })
            .map_err(|_| "The extension could not finish.")?;
        if exit != Some(0) {
            return Err(format!(
                "Extension failed (exit {exit:?}). Check the arguments and input."
            ));
        }
        if !self.output.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err("The extension did not produce a database file.".into());
        }
        let counts = count_store(&RelateEngine, &self.output)
            .map_err(|_| "The output is not a readable Relate store.")?;
        fs::hard_link(&self.output, &self.target).map_err(
            |_| "Could not create the destination. Choose a new path on a volume with hard links.",
        )?;
        Ok(counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::{CliError, CliOutput, SystemCli};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Recorder(AtomicUsize);
    impl CliRunner for Recorder {
        fn status(&self) -> CliStatus {
            CliStatus::Ready {
                program: "relate".into(),
                version: "1.6.0".into(),
            }
        }
        fn run(&self, _: &CliCommand, _: Duration) -> std::result::Result<CliOutput, CliError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(CliOutput {
                code: Some(1),
                stdout: String::new(),
                stderr: "private output".into(),
            })
        }
    }
    fn setup() -> (TempDir, Package) {
        let folder = tempfile::tempdir().unwrap();
        for name in ["notes", "hidden", "bad"] {
            let dir = folder.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("reader"), "stub").unwrap();
            let json = serde_json::json!({"name":name,"kind":"command","version":"4.2","description":"Read a folder","executable":if name=="bad"{"../other"}else{"reader"},"hidden":name=="hidden","positional":{"name":"DIR"},"flags":[{"name":"count","kind":"integer"},{"name":"text","kind":"string"},{"name":"all","kind":"boolean"},{"name":"skip","kind":"repeatable"}]});
            fs::write(dir.join("extension.json"), json.to_string()).unwrap();
        }
        let mut packages = discover(folder.path()).unwrap();
        assert_eq!(packages.len(), 1);
        (folder, packages.pop().unwrap())
    }
    #[test]
    fn manifest_controls_form_and_cli_arguments() {
        let (tmp, pkg) = setup();
        let runner = Recorder::default();
        assert_eq!(pkg.manifest().name, "notes");
        let mut values = vec![
            "42".into(),
            "a b".into(),
            "true".into(),
            r#"["x","y"]"#.into(),
        ];
        let args = pkg.arguments("some folder", &values).unwrap();
        assert_eq!(
            args,
            [
                "some folder",
                "--count",
                "42",
                "--text",
                "a b",
                "--all",
                "--skip",
                "x",
                "--skip",
                "y"
            ]
        );
        values[0] = "bad".into();
        assert!(pkg.arguments("some folder", &values).is_err());
        let output = tmp.path().join("new.rl");
        let review = pkg.review(&runner, &output, args).unwrap();
        assert_eq!(runner.0.load(Ordering::Relaxed), 0);
        assert!(review.command().contains("notes"));
        assert!(!review.command().contains("OPENAI_API_KEY"));
        assert!(
            review
                .command
                .child_env()
                .removed_names()
                .any(|key| key == "RELATE_AUTH")
        );
        let err = review.confirm(&runner, |_, _| {}).unwrap_err();
        assert!(!err.contains("private output"));
        assert_eq!(runner.0.load(Ordering::Relaxed), 1);
        assert!(!output.exists());
    }
    #[test]
    fn raw_arguments_never_override_the_destination_or_use_a_shell() {
        let (tmp, pkg) = setup();
        let runner = Recorder::default();
        let output = tmp.path().join("new.rl");
        let args = raw(r#"["a file","$literal","a;b"]"#).unwrap();
        assert_eq!(args, ["a file", "$literal", "a;b"]);
        for invalid in ["--database", "--database=elsewhere", "-d", "-dfile"] {
            assert!(pkg.review(&runner, &output, vec![invalid.into()]).is_err())
        }
        let prepared = pkg.review(&runner, &output, args).unwrap();
        fs::write(&output, "existing").unwrap();
        assert!(prepared.confirm(&runner, |_, _| {}).is_err());
        assert_eq!(runner.0.load(Ordering::Relaxed), 0);
        assert_eq!(fs::read_to_string(output).unwrap(), "existing");
    }
    #[test]
    fn changed_executable_is_not_run() {
        let (tmp, pkg) = setup();
        let runner = Recorder::default();
        let prepared = pkg
            .review(&runner, &tmp.path().join("new.rl"), vec![])
            .unwrap();
        fs::write(pkg.dir.join("reader"), "replaced").unwrap();
        assert!(prepared.confirm(&runner, |_, _| {}).is_err());
        assert_eq!(runner.0.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn changed_manifest_is_not_run() {
        let (tmp, pkg) = setup();
        let runner = Recorder::default();
        let prepared = pkg
            .review(&runner, &tmp.path().join("output.rl"), vec![])
            .unwrap();
        fs::write(pkg.dir.join("extension.json"), "{}").unwrap();
        assert!(prepared.confirm(&runner, |_, _| {}).is_err());
        assert_eq!(runner.0.load(Ordering::Relaxed), 0);
    }
    #[test]
    #[ignore = "uses the installed fs-to-graph extension against a temporary local folder"]
    fn run_installed_fs_to_graph() {
        let runner = SystemCli::find();
        let pkg = installed(&runner)
            .unwrap()
            .into_iter()
            .find(|p| p.manifest.name == "fs-to-graph")
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let sample = temp.path().join("example folder");
        fs::create_dir(&sample).unwrap();
        fs::write(sample.join("note.txt"), "Local synthetic note.").unwrap();
        let target = temp.path().join("output.rl");
        let review = pkg
            .review(&runner, &target, vec![sample.to_str().unwrap().into()])
            .unwrap();
        let counts = review.confirm(&runner, |_, _| {}).unwrap();
        assert_eq!(counts, count_store(&RelateEngine, &target).unwrap());
        assert_eq!((counts.nodes, counts.relationships), (2, 1));
    }
}
