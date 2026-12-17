//! Export only stored data entries, independent of the virtual table's
//! grouping. Coverage is always about the original run, even for a copy
//! of just the checked rows.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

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
        &self.columns()[1..self.status_column().unwrap_or(self.columns().len())]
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
        let columns = self.data_columns();
        let mut header = vec!["database".to_owned(), "status".to_owned()];
        if paths {
            header.push(unique_title(
                "path",
                &mut self.columns().iter().cloned().collect(),
            ));
        }
        header.extend(columns.iter().map(|name| escape(name)));
        let mut text = header.join(separator);
        text.push('\n');
        let mut record = |source: &Target, status: &str, entry: Option<Entry>| {
            text.push_str(&escape(source.name()));
            text.push_str(separator);
            text.push_str(&escape(status));
            if paths {
                text.push_str(separator);
                text.push_str(&escape(&source.path.to_string_lossy()));
            }
            for i in 1..=columns.len() {
                text.push_str(separator);
                if let Some(value) = entry.and_then(|e| self.cell(e, i)) {
                    text.push_str(&escape(&cell_text(value)));
                }
            }
            text.push('\n');
        };
        let coverage = if self.partial() {
            "Partial"
        } else {
            "Complete"
        };
        for source in self.targets() {
            record(
                source,
                &format!("{coverage} · {}", source.coverage_label()),
                None,
            );
        }
        for (entry, source) in self.data_rows() {
            if selected.is_empty() || selected.contains(&entry) {
                record(source, "Data", Some(entry));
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
            path: Option<std::borrow::Cow<'a, str>>,
        }
        #[derive(Serialize)]
        struct Row<'a> {
            database: &'a str,
            values: BTreeMap<&'a str, &'a Value>,
        }
        #[derive(Serialize)]
        struct Report<'a> {
            partial: bool,
            coverage: Vec<Coverage<'a>>,
            rows: Vec<Row<'a>>,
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
        let rows = self
            .data_rows()
            .map(|(entry, source)| Row {
                database: source.name(),
                values: self
                    .data_columns()
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        (
                            name.as_str(),
                            self.cell(entry, i + 1).unwrap_or(&Value::Null),
                        )
                    })
                    .collect(),
            })
            .collect();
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
