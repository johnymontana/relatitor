//! Column controls and the advanced CSV header describe the same ordered fields.
use super::{Result, Source, message};
use std::{collections::HashMap, mem::discriminant};

pub(super) const ID: &str = "ID";
pub(super) const START_ID: &str = "START_ID";
pub(super) const END_ID: &str = "END_ID";
const LABEL: &str = "LABEL";
const TYPE: &str = "TYPE";
const IGNORE: &str = "IGNORE";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColumnRole {
    /// Empty means infer. Keep arrays, aliases and vector declarations intact.
    Property(String),
    Id(Option<String>),
    Start(Option<String>),
    End(Option<String>),
    Label,
    Type,
    /// Keep a malformed declaration verbatim while another row is edited.
    InvalidGroup(String),
}

impl ColumnRole {
    pub fn choices(relationships: bool) -> &'static [Self] {
        const NODES: &[ColumnRole] = &[
            ColumnRole::Property(String::new()),
            ColumnRole::Id(None),
            ColumnRole::Label,
        ];
        const LINKS: &[ColumnRole] = &[
            ColumnRole::Property(String::new()),
            ColumnRole::Start(None),
            ColumnRole::End(None),
            ColumnRole::Type,
        ];
        if relationships { LINKS } else { NODES }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Property(_) => "Property",
            Self::Id(_) => ID,
            Self::Start(_) => "Start ID",
            Self::End(_) => "End ID",
            Self::Label => "Label",
            Self::Type => "Type",
            Self::InvalidGroup(_) => "Invalid",
        }
    }

    pub fn stores_name(&self) -> bool {
        matches!(self, Self::Property(_) | Self::Id(_))
    }

    fn is_id(&self) -> bool {
        matches!(self, Self::Id(_) | Self::Start(_) | Self::End(_))
    }

    fn parse(spec: &str) -> Self {
        let token = spec.split(['(', ')']).next().unwrap_or_default();
        let suffix = &spec[token.len()..];
        let id = match token.trim_end().to_ascii_uppercase().as_str() {
            ID => Self::Id,
            START_ID => Self::Start,
            END_ID => Self::End,
            LABEL if suffix.is_empty() => return Self::Label,
            TYPE if suffix.is_empty() => return Self::Type,
            IGNORE if suffix.is_empty() => return Self::Property(String::new()),
            LABEL | TYPE | IGNORE => return Self::InvalidGroup(spec.into()),
            _ => return Self::Property(spec.into()),
        };
        if suffix.is_empty() {
            return id(None);
        }
        match suffix.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            Some(group) if !group.trim().is_empty() && !group.contains(['(', ')']) => {
                id(Some(group.into()))
            }
            _ => Self::InvalidGroup(spec.into()),
        }
    }

    fn declaration(&self) -> (&str, Option<&str>) {
        match self {
            Self::Property(kind) | Self::InvalidGroup(kind) => (kind, None),
            Self::Id(group) => (ID, group.as_deref()),
            Self::Start(group) => (START_ID, group.as_deref()),
            Self::End(group) => (END_ID, group.as_deref()),
            Self::Label => (LABEL, None),
            Self::Type => (TYPE, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnSpec {
    pub name: String,
    pub role: ColumnRole,
    pub skip: bool,
}

pub(super) fn record(fields: impl IntoIterator<Item = String>) -> String {
    let mut writer = csv::Writer::from_writer(Vec::new());
    writer.write_record(fields).expect("in-memory header");
    String::from_utf8(writer.into_inner().expect("header"))
        .expect("UTF-8 headers")
        .trim_end_matches('\n')
        .to_owned()
}

impl ColumnSpec {
    fn parse(field: &str, source: &str) -> Self {
        let (name, spec) = field.split_once(':').unwrap_or((field, ""));
        let skip = spec.trim().eq_ignore_ascii_case(IGNORE);
        // An explicit IGNORE contains no mapping to restore. Start with
        // the source field, which may itself have a typed header.
        let (name, spec) = if skip {
            source.split_once(':').unwrap_or((source, ""))
        } else {
            (name, spec)
        };
        Self {
            name: name.into(),
            role: ColumnRole::parse(spec.trim()),
            skip,
        }
    }

    pub fn set_role(&mut self, role: &ColumnRole, source: &str) {
        if discriminant(role) == discriminant(&self.role) {
            return;
        }
        self.role = role.clone();
        if !role.stores_name() {
            self.name.clear();
        } else if self.name.is_empty() {
            self.name = source.split(':').next().unwrap_or_default().into();
        }
    }

    fn field(&self) -> String {
        if self.skip {
            return format!(":{IGNORE}");
        }
        let (token, group) = self.role.declaration();
        match group {
            Some(group) => format!("{}:{token}({group})", self.name),
            None if token.is_empty() => self.name.clone(),
            None => format!("{}:{token}", self.name),
        }
    }

    pub fn header(columns: &[Self]) -> String {
        record(columns.iter().map(Self::field))
    }

    /// The 1.6 JSON error envelope has no separate location. Attach a hint
    /// only for a named field in this prepared copy. The panel always keeps
    /// the original message and the check always fails regardless of a match.
    pub fn check_error(columns: &[Self], file: usize, message: &str) -> Option<(usize, String)> {
        let (_, detail) = ["csv", "parquet"]
            .into_iter()
            .find_map(|ext| message.split_once(&format!("input-{}.{ext}:", file + 1)))?;
        let column = columns.iter().position(|c| {
            !c.skip
                && ((matches!(c.role, ColumnRole::Property(_))
                    && detail.contains(&format!("column '{}':", c.name)))
                    || (matches!(c.role, ColumnRole::Id(_))
                        && detail.contains("duplicate id in group")))
        })?;
        Some((column, format!("Check failed · {detail}")))
    }

    fn problem(&self, relationships: bool, samples: &[String]) -> Option<String> {
        if matches!(self.role, ColumnRole::InvalidGroup(_)) {
            return Some("Only IDs take a group. Use one nonempty name in parentheses.".into());
        }
        if !ColumnRole::choices(relationships)
            .iter()
            .any(|role| discriminant(role) == discriminant(&self.role))
        {
            return Some(format!(
                "Choose a different role. {} does not apply to this file.",
                self.role.label()
            ));
        }
        if self.name.contains(':') || self.name.trim() != self.name {
            return Some("Remove colons and surrounding spaces from the output name.".into());
        }
        if matches!(self.role, ColumnRole::Property(_)) && self.name.is_empty() {
            return Some("Enter an output name or skip this column.".into());
        }
        let kind = match &self.role {
            ColumnRole::Property(kind) => kind.as_str(),
            _ => "",
        };
        let normalized = kind.to_ascii_lowercase();
        for (i, value) in samples.iter().enumerate() {
            if value.ends_with('…') {
                continue; // A shortened cell cannot tell us whether conversion will succeed.
            }
            if self.role.is_id() {
                if value.is_empty() {
                    return Some(format!(
                        "Empty {} in sample row {}.",
                        self.role.label(),
                        i + 1
                    ));
                }
                if matches!(self.role, ColumnRole::Id(_)) && samples[..i].contains(value) {
                    return Some(format!("Duplicate ID in sample row {}.", i + 1));
                }
            }
            if value.is_empty() {
                continue;
            }
            let valid = match normalized.as_str() {
                "int" | "long" | "short" | "byte" | "integer" => {
                    value.trim().parse::<i64>().is_ok()
                }
                "float" | "double" => value.trim().parse::<f64>().is_ok(),
                "bool" | "boolean" => matches!(
                    value.trim(),
                    "true" | "True" | "TRUE" | "false" | "False" | "FALSE"
                ),
                _ => true, // The CLI checks all rows and advanced types.
            };
            if !valid {
                return Some(format!("Sample row {} is not a valid {}.", i + 1, kind));
            }
        }
        None
    }
}

impl Source {
    pub(super) fn fields(&self, header: &str) -> Result<csv::StringRecord> {
        if header.contains(['\n', '\r']) {
            return Err("Use one line for each header.".into());
        }
        let fields = csv::ReaderBuilder::new()
            .has_headers(false)
            .trim(csv::Trim::All)
            .from_reader(header.as_bytes())
            .records()
            .next()
            .ok_or("Enter the typed column names.")?
            .map_err(message)?;
        if fields.len() != self.names.len() {
            return Err(format!(
                "Enter {} fields in source order.",
                self.names.len()
            ));
        }
        Ok(fields)
    }

    pub fn parse_header(&self, header: &str) -> Result<Vec<ColumnSpec>> {
        Ok(self
            .fields(header)?
            .iter()
            .zip(&self.names)
            .map(|(field, source)| ColumnSpec::parse(field, source))
            .collect())
    }

    pub fn samples(&self, column: usize) -> Vec<String> {
        self.samples
            .iter()
            .filter_map(|row| row.get(column).cloned())
            .collect()
    }

    /// Per-column feedback before a full check. Flag both sides of a conflict.
    pub fn problems(&self, columns: &[ColumnSpec], relationships: bool) -> Vec<Option<String>> {
        let mut errors = vec![None; columns.len()];
        let mut names = HashMap::new();
        let mut ids = HashMap::new();
        for (i, column) in columns.iter().enumerate().filter(|(_, c)| !c.skip) {
            errors[i] = column.problem(relationships, &self.samples(i));
            if column.role.stores_name()
                && !column.name.is_empty()
                && let Some(previous) = names.insert(&column.name, i)
            {
                errors[i] = Some("Choose a unique output name.".into());
                errors[previous] = errors[i].clone();
            }
            if column.role.is_id()
                && let Some(previous) = ids.insert(discriminant(&column.role), i)
            {
                errors[i] = Some(format!("Choose just one {}.", column.role.label()));
                errors[previous] = errors[i].clone();
            }
        }
        let mut required = ColumnRole::choices(relationships)
            .iter()
            .filter(|role| role.is_id());
        if let Some(first) = errors.first_mut()
            && required.any(|role| !ids.contains_key(&discriminant(role)))
        {
            first.get_or_insert_with(|| {
                if relationships {
                    "Choose one Start ID and one End ID.".into()
                } else {
                    "Choose one ID column.".into()
                }
            });
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_columns_samples_are_bounded_and_follow_csv_records() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.csv");
        let long = "π".repeat(80);
        let csv = format!(
            "id,\"display,name\",notes\n1,\"A, B\",\n2,Smith,\"two\nlines\"\n3,C,{long}\n4,D,last\n"
        );
        std::fs::write(&path, csv).unwrap();
        let source = Source::inspect(&path).unwrap();
        assert_eq!(source.samples(1), ["A, B", "Smith", "C"]);
        let notes = source.samples(2);
        assert_eq!(notes[0], "");
        assert_eq!(notes[1], "two\nlines");
        assert_eq!(notes[2].chars().count(), 40);
        assert!(notes[2].ends_with('…'));
        let mut columns = source.parse_header(&source.suggest(false)).unwrap();
        columns[1].role = ColumnRole::Property("string".into());
        columns[2].skip = true;
        assert_eq!(
            ColumnSpec::header(&columns),
            "id:ID,\"display,name:string\",:IGNORE"
        );
        let advanced = "key:ID(Project),\"title,name:string[]\",\"vec:vector{coordinateType:FLOAT32,dimensions:3}\"";
        let mut columns = source.parse_header(advanced).unwrap();
        assert_eq!(ColumnSpec::header(&columns), advanced);
        columns[1].name = "title".into();
        assert_eq!(
            ColumnSpec::header(&columns),
            advanced.replace("\"title,name:string[]\"", "title:string[]")
        );
        assert!(source.parse_header("id:ID,name").is_err());
    }

    #[test]
    fn import_columns_round_trip_roles_and_keep_only_compatible_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("header.csv");
        std::fs::write(&path, "key,title,cost,tags,kind,notes\n").unwrap();
        let source = Source::inspect(&path).unwrap();
        let nodes = "code:ID(Project),\"book,title\",price:double,tags:string[],:LABEL,:IGNORE";
        let links = "from:START_ID(Project),to:END_ID(Team),n:long,\"vec:vector{coordinateType:FLOAT32,dimensions:3}\",:TYPE,:IGNORE";
        for (header, relationships) in [(nodes, false), (links, true)] {
            let fields = source.parse_header(header).unwrap();
            assert_eq!(ColumnSpec::header(&fields), header);
            assert!(
                source
                    .problems(&fields, relationships)
                    .iter()
                    .all(Option::is_none)
            );
        }

        let mut ignored = ColumnSpec::parse(":ignore", "code:ID(Project)");
        assert_eq!(ignored.field(), ":IGNORE");
        ignored.skip = false;
        assert_eq!(ignored.role, ColumnRole::Id(Some("Project".into())));
        assert_eq!(ignored.name, "code");

        let mut fields = source.parse_header(nodes).unwrap();
        let id = &mut fields[0];
        id.skip = true;
        assert_eq!(id.field(), ":IGNORE");
        id.skip = false;
        id.set_role(&ColumnRole::Id(None), "key");
        assert_eq!(id.field(), "code:ID(Project)");
        id.set_role(&ColumnRole::Property(String::new()), "key");
        assert_eq!(id.field(), "code");
        let price = &mut fields[2];
        price.set_role(&ColumnRole::Property(String::new()), "cost");
        assert_eq!(price.field(), "price:double");
        price.set_role(&ColumnRole::Id(None), "cost");
        assert_eq!(price.field(), "price:ID");
        price.set_role(&ColumnRole::Label, "cost");
        assert_eq!(price.field(), ":LABEL");
        price.set_role(&ColumnRole::Property(String::new()), "cost");
        assert_eq!(price.field(), "cost");

        let mut fields = source.parse_header(links).unwrap();
        fields[0].set_role(&ColumnRole::End(None), "key");
        assert_eq!(fields[0].field(), ":END_ID");
        let errors = source.problems(&fields, true);
        assert!(
            errors[..2]
                .iter()
                .all(|why| why.as_ref().unwrap().contains("just one End ID"))
        );
    }

    #[test]
    fn import_columns_report_invalid_groups_and_file_roles_on_their_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("header.csv");
        std::fs::write(&path, "key,item,other\n").unwrap();
        let source = Source::inspect(&path).unwrap();
        for invalid in [
            "ID(",
            "ID()",
            "ID(  )",
            "ID(a)(b)",
            "START_ID((a))",
            "END_ID(a)tail",
            "LABEL(a)",
            "TYPE(a)",
            "IGNORE(a)",
        ] {
            let header = format!("key:ID,:{invalid},other");
            let columns = source.parse_header(&header).unwrap();
            assert_eq!(ColumnSpec::header(&columns), header);
            let [first, second, third]: [_; 3] =
                source.problems(&columns, false).try_into().unwrap();
            assert!(first.is_none() && third.is_none());
            assert!(second.unwrap().contains("group"), "{invalid}");
        }
        for (header, relationships) in [
            ("key:ID,item,:TYPE", false),
            (":START_ID(People),:END_ID(Company),:LABEL", true),
        ] {
            let columns = source.parse_header(header).unwrap();
            let errors = source.problems(&columns, relationships);
            assert!(errors[..2].iter().all(Option::is_none));
            assert!(errors[2].as_ref().unwrap().contains("does not apply"));
        }
    }

    #[test]
    fn import_columns_put_conflicts_and_bad_values_on_their_own_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("links.csv");
        std::fs::write(&path, "from,to,value\n1,2,\n1,3,no\n").unwrap();
        let source = Source::inspect(&path).unwrap();
        let mut columns = source.parse_header("a:ID,b:ID,c:int").unwrap();
        let errors = source.problems(&columns, false);
        assert!(errors.iter().all(Option::is_some));
        assert!(errors[2].as_ref().unwrap().contains("Sample row 2"));
        columns[1].set_role(&ColumnRole::Property(String::new()), "to");
        let errors = source.problems(&columns, false);
        assert!(errors[0].as_ref().unwrap().contains("Duplicate ID"));
        columns[0].set_role(&ColumnRole::Start(None), "from");
        columns[1].set_role(&ColumnRole::End(None), "to");
        columns[2].skip = true;
        assert_eq!(ColumnSpec::header(&columns), ":START_ID,:END_ID,:IGNORE");
        assert_eq!(source.problems(&columns, true), [None, None, None]);
        columns[1].skip = true;
        assert!(source.problems(&columns, true)[0].is_some());
        let advanced = ":END_ID(People),:START_ID(Projects),:TYPE";
        let columns = source.parse_header(advanced).unwrap();
        assert_eq!(ColumnSpec::header(&columns), advanced);
        assert!(source.problems(&columns, false)[1].is_some());
    }
}
