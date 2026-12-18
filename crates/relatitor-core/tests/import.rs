use relatitor_core::{
    cli::{CliCommand, CliError, CliOutput, CliRunner, CliStatus, SystemCli},
    operate::import::{ColumnRole, ColumnSpec, Mapping, Plan, Source},
};
use std::{
    fs,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

fn pair(root: &Path) -> Plan {
    let files = [
        (
            "my, people.csv",
            "id,name,age\n1,\"A, B\",12\n2,C,22\n",
            false,
            "Person",
            "id:ID(Person),name:string,age:int",
        ),
        (
            "edges.csv",
            "from,to\n1,2\n",
            true,
            "KNOWS",
            ":START_ID(Person),:END_ID(Person)",
        ),
    ]
    .into_iter()
    .map(|(name, text, relationships, tag, header)| {
        let path = root.join(name);
        fs::write(&path, text).unwrap();
        Mapping {
            source: Source::inspect(&path).unwrap(),
            relationships,
            tag: tag.into(),
            header: header.into(),
        }
    })
    .collect();
    Plan {
        target: root.join("new graph.rl"),
        files,
    }
}
#[derive(Default)]
struct Stub(Mutex<Vec<CliCommand>>);
impl CliRunner for Stub {
    fn status(&self) -> CliStatus {
        CliStatus::Ready {
            program: "test-relate".into(),
            version: "1.6.0".into(),
        }
    }
    fn run(&self, command: &CliCommand, _: Duration) -> Result<CliOutput, CliError> {
        self.0.lock().unwrap().push(command.clone());
        let check = command.arguments().iter().any(|a| a == "--check");
        let stdout=serde_json::json!({"check":check,"nodes":2,"relationships":1,"schema":[{"kind":"nodes","tag":"Person","columns":[{"name":"age","type":"int"}]}]}).to_string();
        Ok(CliOutput {
            code: Some(0),
            stdout,
            stderr: String::new(),
        })
    }
}
#[test]
fn stages_typed_copies_and_refuses_a_destination_created_after_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let plan = pair(tmp.path());
    assert_eq!(plan.files[0].source.suggest(false), "id:ID,name,age");
    assert_eq!(plan.files[1].source.suggest(true), ":START_ID,:END_ID");
    let saved = plan.save_mappings(tmp.path()).unwrap();
    assert_eq!(
        fs::read_to_string(saved.join("mapping-1.csv")).unwrap(),
        "id:ID(Person),name:string,age:int\n"
    );
    let stub = Stub::default();
    let reviewed = plan.clone().check(&stub).unwrap();
    assert!(!plan.target.exists());
    let cmd = stub.0.lock().unwrap()[0].clone();
    let args = cmd.arguments();
    assert_eq!(args[3], plan.target);
    assert_eq!(args[4], "--nodes");
    assert_eq!(args.last().unwrap(), "--check");
    let copy = Path::new(args[5].to_str().unwrap().strip_prefix("Person=").unwrap());
    assert_eq!(
        fs::read_to_string(copy).unwrap(),
        "id:ID(Person),name:string,age:int\n1,\"A, B\",12\n2,C,22\n"
    );
    fs::write(&plan.target, "original").unwrap();
    assert!(reviewed.import(&stub).unwrap_err().contains("taken"));
    assert!(!copy.exists());
    assert_eq!(fs::read_to_string(plan.target).unwrap(), "original");
    assert_eq!(stub.0.lock().unwrap().len(), 1);
}
#[test]
fn source_and_mapping_errors_precede_the_cli() {
    let tmp = tempfile::tempdir().unwrap();
    let mut plan = pair(tmp.path());
    let stub = Stub::default();
    plan.files[0].header = "x:ID".into();
    assert!(plan.clone().check(&stub).is_err());
    plan.files[0].header = "x:ID,name,age".into();
    fs::write(plan.files[0].source.path(), "id,value,new\n").unwrap();
    assert!(plan.check(&stub).unwrap_err().contains("changed"));
    assert!(stub.0.lock().unwrap().is_empty());
}
fn local_cli() -> Option<SystemCli> {
    let cli = SystemCli::find();
    let status = cli.status();
    if !status.is_ready() {
        eprintln!("Skipping installed CLI check. {}", status.message());
        return None;
    }
    Some(cli)
}
#[test]
fn real_csv_pair_matches_the_preview_and_bad_type_stops_before_writing() {
    let Some(cli) = local_cli() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let plan = pair(tmp.path());
    let mut invalid = plan.clone();
    invalid.files[0].header = "id:ID(Person),name:int,age:int".into();
    assert!(invalid.check(&cli).unwrap_err().contains("valid int"));
    assert!(!plan.target.exists());
    let check = plan.clone().check(&cli).unwrap();
    assert_eq!(
        (check.preview().nodes, check.preview().relationships),
        (2, 1)
    );
    assert!(!plan.target.exists());
    // The exact checked bytes are used even if the original file changes.
    fs::write(plan.files[0].source.path(), "id,name,age\n").unwrap();
    let report = check.import(&cli).unwrap();
    assert_eq!((report.nodes, report.relationships), (2, 1));
    assert!(plan.target.is_file());
}

#[test]
fn import_columns_locates_a_conversion_failure_after_the_sample() {
    let Some(cli) = local_cli() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let mut plan = pair(tmp.path());
    let people = &mut plan.files[0];
    fs::write(
        people.source.path(),
        "id,name,age\n1,A,\n2,B,11\n3,C,13\n4,D,unknown\n",
    )
    .unwrap();
    people.source = Source::inspect(people.source.path()).unwrap();
    let columns = people.source.parse_header(&people.header).unwrap();
    assert_eq!(people.source.problems(&columns, false), [None, None, None]);
    let message = plan.clone().check(&cli).unwrap_err();
    assert_eq!(
        ColumnSpec::check_error(&columns, 0, &message).map(|(i, _)| i),
        Some(2),
        "{message}"
    );
    assert_eq!(ColumnSpec::check_error(&columns, 1, &message), None);
    fs::write(
        plan.files[0].source.path(),
        "id,name,age\n1,A,\n2,B,11\n3,C,13\n2,D,14\n",
    )
    .unwrap();
    let message = plan.check(&cli).unwrap_err();
    assert_eq!(
        ColumnSpec::check_error(&columns, 0, &message).map(|(i, _)| i),
        Some(0),
        "{message}"
    );
}
#[test]
fn parquet_mapping_uses_two_records_and_imports_the_mapped_columns() {
    use parquet::{
        data_type::Int64Type, file::writer::SerializedFileWriter,
        schema::parser::parse_message_type,
    };
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ids.parquet");
    let schema =
        parse_message_type("message ids { REQUIRED INT64 Key; REQUIRED INT64 Years; }").unwrap();
    let mut writer = SerializedFileWriter::new(
        fs::File::create(&path).unwrap(),
        Arc::new(schema),
        Default::default(),
    )
    .unwrap();
    let mut group = writer.next_row_group().unwrap();
    for values in [[1, 2], [19, 23]] {
        let mut column = group.next_column().unwrap().unwrap();
        column
            .typed::<Int64Type>()
            .write_batch(&values, None, None)
            .unwrap();
        column.close().unwrap();
    }
    group.close().unwrap();
    writer.close().unwrap();
    let source = Source::inspect(&path).unwrap();
    assert_eq!(source.columns(), ["Key", "Years"]);
    assert_eq!(source.samples(0), ["1", "2"]);
    assert_eq!(source.samples(1), ["19", "23"]);
    let plan = Plan {
        target: tmp.path().join("graph"),
        files: vec![Mapping {
            source,
            relationships: false,
            tag: "Person".into(),
            header: "id:ID(Person),age:int".into(),
        }],
    };
    let mappings = plan.save_mappings(tmp.path()).unwrap();
    assert_eq!(
        fs::read_to_string(mappings.join("mapping-1.csv")).unwrap(),
        "id:ID(Person),age:int\nKey,Years\n"
    );
    let Some(cli) = local_cli() else { return };
    let checked = plan.check(&cli).unwrap();
    assert_eq!(checked.preview().nodes, 2);
    assert_eq!(checked.import(&cli).unwrap().nodes, 2);
}

#[test]
fn import_columns_checks_and_imports_two_projects_without_header_syntax() {
    use relate::{Database, Value};
    let Some(cli) = local_cli() else { return };
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("projects.csv");
    fs::write(&path, "id,name\n1,\"Blue, green\"\n2,Pear\n").unwrap();
    let source = Source::inspect(&path).unwrap();
    let mut columns = source.parse_header(&source.suggest(false)).unwrap();
    columns[1].role = ColumnRole::Property("string".into());
    assert!(source.problems(&columns, false).iter().all(Option::is_none));
    let target = tmp.path().join("new.rl");
    let checked = Plan {
        target: target.clone(),
        files: vec![Mapping {
            source,
            relationships: false,
            tag: "Project".into(),
            header: ColumnSpec::header(&columns),
        }],
    }
    .check(&cli)
    .unwrap();
    assert_eq!(
        (checked.preview().nodes, checked.preview().relationships),
        (2, 0)
    );
    assert!(!target.exists());
    fs::write(&path, "id,name\n3,Changed\n").unwrap();
    checked.import(&cli).unwrap();
    let database = Database::open_read_only(target.to_str().unwrap()).unwrap();
    let rows = database
        .connect()
        .unwrap()
        .query("MATCH (p:Project) RETURN p.id, p.name ORDER BY p.id")
        .unwrap()
        .rows;
    assert_eq!(
        rows,
        [
            [Value::Int(1), Value::String("Blue, green".into())],
            [Value::Int(2), Value::String("Pear".into())]
        ]
    );
}

#[test]
fn option_like_tag_and_mutated_prepared_copy_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let mut plan = pair(tmp.path());
    let runner = Stub::default();
    plan.files[0].tag = "--other".into();
    assert!(plan.clone().check(&runner).is_err());
    plan.files[0].tag = "Person".into();
    let checked = plan.check(&runner).unwrap();
    let args = runner.0.lock().unwrap()[0].clone();
    let copy = Path::new(
        args.arguments()[5]
            .to_str()
            .unwrap()
            .strip_prefix("Person=")
            .unwrap(),
    );
    let forged = fs::read_to_string(copy).unwrap().replace("12", "42");
    fs::write(copy, forged).unwrap();
    assert!(checked.import(&runner).unwrap_err().contains("changed"));
    assert_eq!(runner.0.lock().unwrap().len(), 1);
}
