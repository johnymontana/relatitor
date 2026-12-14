//! Local files to a new database (#85). Only a successful dry run produces
//! the capability to import, and that capability owns the exact input files.
use crate::cli::{CliCommand, CliRunner, CliStatus};
use parquet::file::reader::{FileReader, SerializedFileReader};
use serde::Deserialize;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::TempDir;

type Result<T> = std::result::Result<T, String>;
const MAX_WAIT: Duration = Duration::from_secs(3600);

fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    path: PathBuf,
    parquet: bool,
    names: Vec<String>,
}
impl Source {
    pub fn inspect(path: &Path) -> Result<Self> {
        if !path.is_absolute() || !path.is_file() {
            return Err("Choose a local CSV or Parquet file.".into());
        }
        let parquet = match path
            .extension()
            .and_then(|n| n.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("parquet") => true,
            Some("csv") => false,
            _ => return Err("Choose a .csv or .parquet file.".into()),
        };
        let names: Vec<String> = if parquet {
            let reader =
                SerializedFileReader::new(File::open(path).map_err(message)?).map_err(message)?;
            reader
                .metadata()
                .file_metadata()
                .schema()
                .get_fields()
                .iter()
                .map(|c| c.name().to_owned())
                .collect()
        } else {
            csv::Reader::from_path(path)
                .map_err(message)?
                .headers()
                .map_err(message)?
                .iter()
                .map(String::from)
                .collect()
        };
        if names.is_empty() || names.iter().any(|n| n.contains(['\n', '\r'])) {
            return Err("Choose a file with single-line column names.".into());
        }
        Ok(Self {
            path: path.to_owned(),
            parquet,
            names,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn columns(&self) -> &[String] {
        &self.names
    }
    pub fn suggest(&self, relationships: bool) -> String {
        let mut names = self.names.clone();
        if !names.iter().any(|n| {
            n.to_ascii_uppercase().contains(":ID") || n.to_ascii_uppercase().contains(":START_ID")
        }) {
            if relationships && names.len() >= 2 {
                names[0] = ":START_ID".into();
                names[1] = ":END_ID".into();
            } else if !relationships {
                let key = names
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case("id"))
                    .unwrap_or(0);
                names[key] = format!("{}:ID", names[key].split(':').next().unwrap_or_default());
            }
        }
        let mut writer = csv::Writer::from_writer(Vec::new());
        writer.write_record(names).expect("in-memory header");
        String::from_utf8(writer.into_inner().expect("header"))
            .expect("UTF-8 headers")
            .trim_end_matches('\n')
            .to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    pub source: Source,
    pub relationships: bool,
    pub tag: String,
    /// One CSV record in Relate's typed header notation.
    pub header: String,
}
impl Mapping {
    fn fields(&self) -> Result<csv::StringRecord> {
        if self.tag.trim().is_empty()
            || self.tag.starts_with('-')
            || self.tag.trim() != self.tag
            || self.tag.contains(['=', ',', '\n', '\r'])
        {
            return Err(
                "Supply a node label or relationship type without a leading dash, commas or equals signs.".into(),
            );
        }
        if self.header.contains(['\n', '\r']) {
            return Err("Use one line for each header.".into());
        }
        let mut reader = csv::ReaderBuilder::new()
            .has_headers(false)
            .trim(csv::Trim::All)
            .from_reader(self.header.as_bytes());
        let fields = reader
            .records()
            .next()
            .ok_or("Enter the typed column names.")?
            .map_err(message)?;
        if fields.len() != self.source.names.len() || fields.iter().any(str::is_empty) {
            return Err(format!(
                "{} needs {} named columns in source order.",
                self.tag,
                self.source.names.len()
            ));
        }
        Ok(fields)
    }
    fn write(&self, dest: &Path, include_data: bool) -> Result<()> {
        let fields = self.fields()?;
        let mut writer = csv::Writer::from_writer(File::create_new(dest).map_err(message)?);
        writer.write_record(&fields).map_err(message)?;
        if self.source.parquet {
            writer.write_record(&self.source.names).map_err(message)?;
        } else if include_data {
            // CSV has no separate mapping option. Stream the body beneath
            // the chosen header, preserving quoted commas and newlines.
            let mut input = csv::Reader::from_path(&self.source.path).map_err(message)?;
            if !input
                .headers()
                .map_err(message)?
                .iter()
                .eq(self.source.names.iter())
            {
                return Err("The header changed. Choose the source file again.".into());
            }
            for row in input.byte_records() {
                writer
                    .write_byte_record(&row.map_err(message)?)
                    .map_err(message)?;
            }
        }
        writer.flush().map_err(message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub target: PathBuf,
    pub files: Vec<Mapping>,
}

fn new_target(path: &Path) -> Result<()> {
    if !path.is_absolute() || !path.parent().is_some_and(Path::is_dir) || path.file_name().is_none()
    {
        return Err("Enter a full path for a new database in an existing folder.".into());
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(message(e)),
        Ok(_) => Err("That destination is already taken. Choose a new path.".into()),
    }
}
fn cli(runner: &dyn CliRunner) -> Result<PathBuf> {
    match runner.status() {
        CliStatus::Ready { program, .. } => Ok(program),
        status => Err(status.message()),
    }
}

impl Plan {
    /// Export just the reusable mapping records. CSV takes the first row
    /// as its header. Parquet needs a second row naming source columns.
    pub fn save_mappings(&self, parent: &Path) -> Result<PathBuf> {
        if self.files.is_empty() {
            return Err("Add source files first.".into());
        }
        let folder = tempfile::Builder::new()
            .prefix("import-mappings-")
            .tempdir_in(parent)
            .map_err(message)?;
        for (i, file) in self.files.iter().enumerate() {
            file.write(&folder.path().join(format!("mapping-{}.csv", i + 1)), false)?;
        }
        Ok(folder.keep())
    }

    pub fn check(self, runner: &dyn CliRunner) -> Result<Checked> {
        let program = cli(runner)?;
        new_target(&self.target)?;
        if !self.files.iter().any(|f| !f.relationships) {
            return Err("Add at least one node file.".into());
        }
        let folder = tempfile::Builder::new()
            .prefix("relatitor-import-")
            .tempdir()
            .map_err(message)?;
        let mut command = CliCommand::new()
            .args(["import", "--json", "--database"])
            .arg(&self.target);
        for (i, mapping) in self.files.iter().enumerate() {
            if Source::inspect(mapping.source.path())? != mapping.source {
                return Err("Column names changed. Choose the file again.".into());
            }
            let csv = folder.path().join(format!("input-{}.csv", i + 1));
            let name = csv
                .to_str()
                .filter(|p| !p.contains([',', '*', '?']))
                .ok_or("The temporary folder name cannot be expressed as a Relate file list.")?;
            mapping.write(&csv, true)?;
            let mut spec = format!("{}={name}", mapping.tag);
            if mapping.source.parquet {
                let data = csv.with_extension("parquet");
                fs::copy(mapping.source.path(), &data).map_err(message)?;
                spec.push(',');
                spec.push_str(data.to_str().ok_or("Invalid temporary path.")?);
            }
            command = command
                .arg(if mapping.relationships {
                    "--relationships"
                } else {
                    "--nodes"
                })
                .arg(spec);
        }
        let stamps = stamps(&folder)?;
        let report = run(runner, &command.clone().arg("--check"), true)?;
        Ok(Checked {
            plan: self,
            program,
            command,
            report,
            folder,
            stamps,
        })
    }
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}
#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Schema {
    pub kind: String,
    pub tag: String,
    pub columns: Vec<Column>,
}
#[derive(Debug, Deserialize)]
pub struct Report {
    check: bool,
    pub nodes: u64,
    pub relationships: u64,
    pub schema: Vec<Schema>,
}
fn run(runner: &dyn CliRunner, command: &CliCommand, checking: bool) -> Result<Report> {
    let output = runner.run(command, MAX_WAIT).map_err(message)?;
    if !output.success() {
        let reason = output
            .json::<serde_json::Value>()
            .ok()
            .and_then(|j| j.pointer("/error/message")?.as_str().map(str::to_owned));
        return Err(reason.unwrap_or_else(|| {
            format!(
                "Import stopped (exit {:?}). Check the input files and destination.",
                output.code
            )
        }));
    }
    let report = output.json::<Report>().map_err(message)?;
    if report.check != checking || report.schema.is_empty() {
        return Err("Unexpected import report from Relate.".into());
    }
    Ok(report)
}

// Revalidate the prepared inputs, including Parquet mapping files, before
// the new database is created. The wizard shows their paths in the command.
pub(super) fn stamps(folder: &TempDir) -> Result<Vec<(PathBuf, [u8; 32])>> {
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader};
    let mut stamps = Vec::new();
    for file in fs::read_dir(folder.path()).map_err(message)? {
        let file = file.map_err(message)?;
        if !file.file_type().map_err(message)?.is_file() {
            return Err("Invalid prepared input.".into());
        }
        let mut source =
            BufReader::with_capacity(131072, File::open(file.path()).map_err(message)?);
        let mut hash = Sha256::new();
        loop {
            let buf = source.fill_buf().map_err(message)?;
            if buf.is_empty() {
                break;
            }
            hash.update(buf);
            let len = buf.len();
            source.consume(len);
        }
        stamps.push((file.path(), hash.finalize().into()));
    }
    stamps.sort();
    Ok(stamps)
}

#[derive(Debug)]
pub struct Checked {
    plan: Plan,
    program: PathBuf,
    command: CliCommand,
    report: Report,
    folder: TempDir,
    stamps: Vec<(PathBuf, [u8; 32])>,
}
impl Checked {
    pub fn plan(&self) -> &Plan {
        &self.plan
    }
    pub fn preview(&self) -> &Report {
        &self.report
    }
    pub fn command(&self) -> String {
        self.command.shown_as(&self.program)
    }
    /// The wizard consumes this preview, even if the CLI fails partway.
    pub fn import(self, runner: &dyn CliRunner) -> Result<Report> {
        if cli(runner)? != self.program {
            return Err("The Relate executable changed. Check the files again.".into());
        }
        if stamps(&self.folder)? != self.stamps {
            return Err("The prepared input files changed. Check them again.".into());
        }
        new_target(&self.plan.target)?;
        let actual = run(runner, &self.command, false)?;
        if actual.nodes != self.report.nodes
            || actual.relationships != self.report.relationships
            || actual.schema != self.report.schema
        {
            return Err("The import finished but differed from its dry run. Inspect the new database before using it.".into());
        }
        Ok(actual)
    }
}
