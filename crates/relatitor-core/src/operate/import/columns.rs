//! Column controls and the advanced CSV header describe the same ordered fields.
use super::{Result, Source, message};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColumnRole {
    Property,
    Id,
    Start,
    End,
    Label,
    Type,
}

impl ColumnRole {
    pub fn choices(relationships: bool) -> &'static [Self] {
        if relationships {
            &[Self::Property, Self::Start, Self::End, Self::Type]
        } else {
            &[Self::Property, Self::Id, Self::Label]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Property => "Property",
            Self::Id => "ID",
            Self::Start => "Start ID",
            Self::End => "End ID",
            Self::Label => "Label",
            Self::Type => "Type",
        }
    }

    pub fn stores_name(self) -> bool {
        matches!(self, Self::Property | Self::Id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnSpec {
    pub name: String,
    pub role: ColumnRole,
    /// Empty means infer. Keep arrays, aliases and vector declarations intact.
    pub kind: String,
    pub skip: bool,
    group: String,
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
        let spec = spec.trim();
        let token = spec.split('(').next().unwrap_or_default();
        let skip = spec.eq_ignore_ascii_case("IGNORE");
        let role = match token.to_ascii_uppercase().as_str() {
            "ID" => ColumnRole::Id,
            "START_ID" => ColumnRole::Start,
            "END_ID" => ColumnRole::End,
            "LABEL" => ColumnRole::Label,
            "TYPE" => ColumnRole::Type,
            _ => ColumnRole::Property,
        };
        Self {
            name: if skip { source.into() } else { name.into() },
            role,
            kind: if role == ColumnRole::Property && !skip {
                spec.into()
            } else {
                String::new()
            },
            skip,
            group: if role == ColumnRole::Property {
                String::new()
            } else {
                spec[token.len()..].into()
            },
        }
    }

    pub fn set_role(&mut self, role: ColumnRole, source: &str) {
        if role != self.role {
            self.role = role;
            self.group.clear();
            self.kind.clear();
            if !role.stores_name() {
                self.name.clear();
            } else if self.name.is_empty() {
                self.name = source.split(':').next().unwrap_or_default().into();
            }
        }
    }

    fn field(&self) -> String {
        if self.skip {
            return ":IGNORE".into();
        }
        let token = match self.role {
            ColumnRole::Id => "ID",
            ColumnRole::Start => "START_ID",
            ColumnRole::End => "END_ID",
            ColumnRole::Label => "LABEL",
            ColumnRole::Type => "TYPE",
            ColumnRole::Property if self.kind.is_empty() => return self.name.clone(),
            ColumnRole::Property => &self.kind,
        };
        format!("{}:{token}{}", self.name, self.group)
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
                && ((c.role == ColumnRole::Property
                    && detail.contains(&format!("column '{}':", c.name)))
                    || (c.role == ColumnRole::Id && detail.contains("duplicate id in group")))
        })?;
        Some((column, format!("Check failed · {detail}")))
    }

    fn problem(&self, relationships: bool, samples: &[String]) -> Option<String> {
        if !ColumnRole::choices(relationships).contains(&self.role) {
            return Some(format!(
                "Choose a different role. {} does not apply to this file.",
                self.role.label()
            ));
        }
        if !self.group.is_empty()
            && (!self.group.ends_with(')')
                || matches!(self.role, ColumnRole::Label | ColumnRole::Type))
        {
            return Some("Only IDs take a group in parentheses.".into());
        }
        if self.name.contains(':') || self.name.trim() != self.name {
            return Some("Remove colons and surrounding spaces from the output name.".into());
        }
        if self.role == ColumnRole::Property && self.name.is_empty() {
            return Some("Enter an output name or skip this column.".into());
        }
        let kind = self.kind.to_ascii_lowercase();
        for (i, value) in samples.iter().enumerate() {
            if value.ends_with('…') {
                continue; // A shortened cell cannot tell us whether conversion will succeed.
            }
            if matches!(
                self.role,
                ColumnRole::Id | ColumnRole::Start | ColumnRole::End
            ) {
                if value.is_empty() {
                    return Some(format!(
                        "Empty {} in sample row {}.",
                        self.role.label(),
                        i + 1
                    ));
                }
                if self.role == ColumnRole::Id && samples[..i].contains(value) {
                    return Some(format!("Duplicate ID in sample row {}.", i + 1));
                }
            }
            if value.is_empty() {
                continue;
            }
            let valid = match kind.as_str() {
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
                return Some(format!(
                    "Sample row {} is not a valid {}.",
                    i + 1,
                    self.kind
                ));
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
            if matches!(
                column.role,
                ColumnRole::Id | ColumnRole::Start | ColumnRole::End
            ) && let Some(previous) = ids.insert(column.role, i)
            {
                errors[i] = Some(format!("Choose just one {}.", column.role.label()));
                errors[previous] = errors[i].clone();
            }
        }
        let required: &[ColumnRole] = if relationships {
            &[ColumnRole::Start, ColumnRole::End]
        } else {
            &[ColumnRole::Id]
        };
        if let Some(first) = errors.first_mut()
            && required.iter().any(|role| !ids.contains_key(role))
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
        columns[1].kind = "string".into();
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
    fn import_columns_put_conflicts_and_bad_values_on_their_own_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("links.csv");
        std::fs::write(&path, "from,to,value\n1,2,\n1,3,no\n").unwrap();
        let source = Source::inspect(&path).unwrap();
        let mut columns = source.parse_header("a:ID,b:ID,c:int").unwrap();
        let errors = source.problems(&columns, false);
        assert!(errors.iter().all(Option::is_some));
        assert!(errors[2].as_ref().unwrap().contains("Sample row 2"));
        columns[1].set_role(ColumnRole::Property, "to");
        let errors = source.problems(&columns, false);
        assert!(errors[0].as_ref().unwrap().contains("Duplicate ID"));
        columns[0].set_role(ColumnRole::Start, "from");
        columns[1].set_role(ColumnRole::End, "to");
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
