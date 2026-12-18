//! Export only stored data entries, independent of the virtual table's
//! grouping. Coverage is always about the original run, even for a copy
//! of just the checked rows.

use std::borrow::Cow;
use std::collections::BTreeSet;

use serde::{Serialize, Serializer, ser::SerializeMap};

use super::{Entry, Progress, Stack, Target, stack::unique_title};
use crate::result::{
    Value,
    table::{cell_text, csv_field, tsv_cell},
};

impl Target {
    /// Diagnostics may contain local paths. Share only the outcome.
    pub fn coverage_label(&self) -> String {
        match self.progress {
            Progress::Failed(_) => "Failed".into(),
            _ => self.progress.label(),
        }
    }
}

impl Stack {
    pub fn partial(&self) -> bool {
        let counts = self.totals();
        counts.succeeded < self.targets().len() || (counts.shown as u64) < counts.total
    }

    fn data_columns(&self) -> &[String] {
        &self.columns()[1..]
    }

    fn data_rows(&self) -> impl Iterator<Item = (Entry, &Target)> {
        self.targets()
            .iter()
            .enumerate()
            .flat_map(|(target, source)| {
                let count = match source.progress {
                    Progress::Done { shown, .. } => shown,
                    _ => 0,
                };
                (0..count).map(move |row| (Entry::Row { target, row }, source))
            })
    }

    /// As in Table, no selection copies every kept row.
    pub fn copy_tsv(&self, selected: &BTreeSet<Entry>, paths: bool) -> String {
        self.delimited(paths, selected, "\t", tsv_cell)
    }

    pub fn export_csv(&self, paths: bool) -> String {
        self.delimited(paths, &BTreeSet::new(), ",", csv_field)
    }

    /// Keep a single rectangular table. The reserved status field distinguishes
    /// an all-null data row from a coverage record, even for a zero-row store.
    fn delimited(
        &self,
        paths: bool,
        selected: &BTreeSet<Entry>,
        separator: &str,
        escape: fn(&str) -> String,
    ) -> String {
        enum Column<'a> {
            Database,
            Status,
            Path(String),
            Data(usize, &'a str),
        }

        let mut columns = vec![Column::Database, Column::Status];
        if paths {
            columns.push(Column::Path(unique_title(
                "path",
                &mut self.columns().iter().cloned().collect(),
            )));
        }
        columns.extend(
            self.data_columns()
                .iter()
                .enumerate()
                .map(|(i, name)| Column::Data(i + 1, name)),
        );
        let mut text = String::new();
        let mut write_record = |cells: &mut dyn Iterator<Item = Cow<'_, str>>| {
            for (i, value) in cells.enumerate() {
                if i > 0 {
                    text.push_str(separator);
                }
                text.push_str(&escape(&value));
            }
            text.push('\n');
        };
        write_record(&mut columns.iter().map(|column| {
            Cow::Borrowed(match column {
                Column::Database => "database",
                Column::Status => "status",
                Column::Path(name) => name.as_str(),
                Column::Data(_, name) => name,
            })
        }));
        let coverage = if self.partial() {
            "Partial"
        } else {
            "Complete"
        };
        for source in self.targets() {
            let status = format!("{coverage} · {}", source.coverage_label());
            write_record(&mut columns.iter().map(|column| match column {
                Column::Database => Cow::Borrowed(source.name()),
                Column::Status => Cow::Borrowed(status.as_str()),
                Column::Path(_) => source.path.to_string_lossy(),
                Column::Data(..) => Cow::Borrowed(""),
            }));
        }
        for (entry, source) in self.data_rows() {
            if selected.is_empty() || selected.contains(&entry) {
                write_record(&mut columns.iter().map(|column| {
                    match column {
                        Column::Database => Cow::Borrowed(source.name()),
                        Column::Status => Cow::Borrowed("Data"),
                        Column::Path(_) => source.path.to_string_lossy(),
                        Column::Data(i, _) => self
                            .cell(entry, *i)
                            .map_or(Cow::Borrowed(""), |value| Cow::Owned(cell_text(value))),
                    }
                }));
            }
        }
        text
    }

    /// JSON keeps values in the same typed form as the Query table. Each
    /// row refers to its source's coverage record by the frozen database label.
    pub fn export_json(&self, paths: bool) -> String {
        #[derive(Serialize)]
        struct Coverage<'a> {
            database: &'a str,
            status: String,
            #[serde(skip_serializing_if = "Option::is_none")]
            path: Option<Cow<'a, str>>,
        }
        #[derive(Serialize)]
        struct Row<'a> {
            database: &'a str,
            values: Values<'a>,
        }
        #[derive(Serialize)]
        struct Report<'a> {
            partial: bool,
            coverage: Vec<Coverage<'a>>,
            rows: Rows<'a>,
        }
        struct Rows<'a> {
            stack: &'a Stack,
            columns: &'a [(usize, &'a String)],
        }
        impl Serialize for Rows<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.collect_seq(self.stack.data_rows().map(|(entry, source)| Row {
                    database: source.name(),
                    values: Values {
                        entry,
                        stack: self.stack,
                        columns: self.columns,
                    },
                }))
            }
        }
        struct Values<'a> {
            entry: Entry,
            stack: &'a Stack,
            columns: &'a [(usize, &'a String)],
        }
        impl Serialize for Values<'_> {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(Some(self.columns.len()))?;
                for &(i, name) in self.columns {
                    let value = self.stack.cell(self.entry, i + 1).unwrap_or(&Value::Null);
                    map.serialize_entry(name, value)?;
                }
                map.end()
            }
        }
        let coverage = self
            .targets()
            .iter()
            .map(|source| Coverage {
                database: source.name(),
                status: source.coverage_label(),
                path: paths.then(|| source.path.to_string_lossy()),
            })
            .collect();
        let mut columns: Vec<_> = self.data_columns().iter().enumerate().collect();
        columns.sort_unstable_by(|(_, a), (_, b)| a.cmp(b));
        let rows = Rows {
            stack: self,
            columns: &columns,
        };
        let report = Report {
            partial: self.partial(),
            coverage,
            rows,
        };
        let mut text = serde_json::to_string_pretty(&report).expect("typed values serialize");
        text.push('\n');
        text
    }
}
