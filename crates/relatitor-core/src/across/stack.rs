//! The stack stores each result once. Column mappings and prefix offsets
//! make individual typed cells available to a virtual table without filling
//! whole columns of nulls for stores that lack them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::result::{ResultSet, Value};
use crate::session::{Rejection, SessionError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Waiting,
    Reading,
    Done { shown: usize, total: u64 },
    Locked,
    TimedOut,
    Stopped,
    Failed(SessionError),
}

impl Progress {
    pub fn pending(&self) -> bool {
        matches!(self, Self::Waiting | Self::Reading)
    }
    pub fn problem(&self) -> bool {
        !self.pending() && !matches!(self, Self::Done { .. })
    }
    pub fn label(&self) -> String {
        match self {
            Self::Waiting => "Waiting".into(),
            Self::Reading => "Running".into(),
            Self::Done { shown, total } if (*shown as u64) < *total => {
                format!("First {shown} of {total} rows")
            }
            Self::Done { shown: 1, .. } => "1 row".into(),
            Self::Done { shown, .. } => format!("{shown} rows"),
            Self::Locked => "Locked".into(),
            Self::TimedOut => "Timed out".into(),
            Self::Stopped => "Stopped".into(),
            Self::Failed(SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            }) => "Safe mode · add LIMIT".into(),
            Self::Failed(error) => format!("Failed · {error}"),
        }
    }
}

/// Counts from completed reads. A successful empty result counts as one
/// success, while a status row or a group heading contributes no data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub shown: usize,
    pub total: u64,
    pub succeeded: usize,
    pub failed: usize,
    pub locked: usize,
    pub timed_out: usize,
    pub stopped: usize,
}

/// One target's virtual entries in a layout. A pending target has a
/// zero-width span, as does an empty success in the flat table.
#[derive(Clone, Copy, Default)]
struct Span {
    start: usize,
    heading: bool,
    rows: usize,
}

impl Span {
    fn end(self) -> usize {
        self.start + usize::from(self.heading) + self.rows
    }
}

#[derive(Clone)]
pub struct Target<S> {
    /// A desktop path or the exact browser source incarnation.
    pub path: S,
    pub progress: Progress,
    name: Value,
    // A group can fold while a background export still shares this stack.
    result: Option<Arc<ResultSet>>,
    collapsed: bool,
    /// From a column in the union to a column in this store.
    columns: BTreeMap<usize, usize>,
    flat: Span,
    grouped: Span,
}

impl<S> Target<S> {
    fn span(&self, grouped: bool) -> Span {
        if grouped { self.grouped } else { self.flat }
    }

    /// Display only. The run keeps the letter and context name it started
    /// with, even if the next selection or a Fleet correction changes.
    pub fn name(&self) -> &str {
        match &self.name {
            Value::String(name) => name,
            _ => unreachable!(),
        }
    }

    /// The same complete text is shown and copied. Relate 1.6.0 wraps a
    /// safe-mode refusal in a syntax error even for a well-formed read.
    pub fn failure_detail(&self) -> Option<String> {
        let Progress::Failed(error) = &self.progress else {
            return None;
        };
        let reason = match error {
            SessionError::Rejected {
                reason: Rejection::SafeMode,
                ..
            } => "Safe mode refused this read because it could return every match. \
                  The display limit only changes how many rows you see. \
                  Add a LIMIT to the query and run it again.\n\nExample\nMATCH (n) RETURN n LIMIT 5"
                .to_owned(),
            _ => error.to_string(),
        };
        Some(format!("{}\n{reason}", self.name()))
    }

    pub fn collapsed(&self) -> bool {
        self.collapsed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Entry {
    /// One heading per completed target. Problems keep this single
    /// status line in flat view as well. Only Row has query cells.
    Group(usize),
    Row {
        target: usize,
        row: usize,
    },
}

#[derive(Clone)]
pub struct Stack<S> {
    targets: Vec<Target<S>>,
    columns: Vec<String>,
}

pub(crate) fn unique_title(name: &str, used: &mut BTreeSet<String>) -> String {
    let mut title = name.to_owned();
    let mut next = 2;
    while !used.insert(title.clone()) {
        title = format!("{name} ({next})");
        next += 1;
    }
    title
}

/// Match duplicate column names by occurrence, independently per database.
fn keys(result: &ResultSet) -> impl Iterator<Item = (&str, usize)> {
    let mut counts = BTreeMap::new();
    result.columns.iter().map(move |column| {
        let count = counts.entry(&column.name).or_insert(0);
        *count += 1;
        (column.name.as_str(), *count)
    })
}

impl<S> Stack<S> {
    pub(super) fn union_width(&self, incoming: &ResultSet) -> usize {
        self.targets
            .iter()
            .filter_map(|t| t.result.as_deref())
            .chain(std::iter::once(incoming))
            .flat_map(keys)
            .collect::<BTreeSet<_>>()
            .len()
    }

    pub(crate) fn from_targets(rows: impl Iterator<Item = (S, String)>) -> Self {
        let targets = rows
            .map(|(path, label)| Target {
                path,
                name: Value::String(label),
                progress: Progress::Waiting,
                collapsed: false,
                result: None,
                columns: BTreeMap::new(),
                flat: Span::default(),
                grouped: Span::default(),
            })
            .collect();
        Self {
            targets,
            columns: vec!["database".into()],
        }
    }

    pub(crate) fn reading(&mut self, index: usize) {
        self.targets[index].progress = Progress::Reading;
    }

    pub(crate) fn finish(&mut self, index: usize, result: Result<ResultSet, SessionError>) {
        let target = &mut self.targets[index];
        target.progress = match result {
            Ok(data) => {
                let state = Progress::Done {
                    shown: data.rows.len(),
                    total: data.total_rows,
                };
                target.result = Some(Arc::new(data));
                state
            }
            Err(SessionError::Locked { .. }) => Progress::Locked,
            Err(SessionError::Cancelled) => Progress::Stopped,
            Err(SessionError::TimedOut { .. }) => Progress::TimedOut,
            Err(e) => Progress::Failed(e),
        };
    }

    pub(crate) fn end_pending(&mut self, error: SessionError) {
        for i in 0..self.targets.len() {
            if self.targets[i].progress.pending() {
                self.finish(i, Err(error.clone()));
            }
        }
    }

    /// Deterministic target order, including when a slow store finishes
    /// last. Preserve duplicate names by matching each occurrence in turn.
    pub(crate) fn align(&mut self) {
        self.offsets();
        self.columns.truncate(1);
        let mut used = BTreeSet::from(["database".to_owned(), "status".to_owned()]);
        let mut union = BTreeMap::new();
        for target in &mut self.targets {
            let Some(result) = &target.result else {
                continue;
            };
            target.columns.clear();
            for (source, key) in keys(result).enumerate() {
                let index = union.entry(key).or_insert_with(|| {
                    self.columns.push(unique_title(key.0, &mut used));
                    self.columns.len() - 1
                });
                target.columns.insert(*index, source);
            }
        }
    }

    /// Pending targets have no entry yet. A problem uses its heading
    /// instead of a data row. Even an empty success has a grouped heading.
    fn offsets(&mut self) {
        let (mut flat, mut grouped) = (0, 0);
        for target in &mut self.targets {
            let rows = match target.progress {
                Progress::Done { shown, .. } => shown,
                _ => 0,
            };
            target.flat = Span {
                start: flat,
                heading: target.progress.problem(),
                rows,
            };
            target.grouped = Span {
                start: grouped,
                heading: !target.progress.pending(),
                rows: if target.collapsed { 0 } else { rows },
            };
            flat = target.flat.end();
            grouped = target.grouped.end();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn toggle_group(&mut self, index: usize) {
        if let Some(target) = self.targets.get_mut(index)
            && matches!(target.progress, Progress::Done { shown: 1.., .. })
        {
            target.collapsed = !target.collapsed;
            self.offsets();
        }
    }

    pub fn partial(&self) -> bool {
        let counts = self.totals();
        counts.succeeded < self.targets().len() || (counts.shown as u64) < counts.total
    }

    pub fn targets(&self) -> &[Target<S>] {
        &self.targets
    }
    pub fn totals(&self) -> Totals {
        let mut counts = Totals::default();
        for target in &self.targets {
            match target.progress {
                Progress::Waiting | Progress::Reading => {}
                Progress::Done { shown, total } => {
                    counts.succeeded += 1;
                    counts.shown += shown;
                    counts.total = counts.total.saturating_add(total);
                }
                Progress::Failed(_) => counts.failed += 1,
                Progress::Locked => counts.locked += 1,
                Progress::TimedOut => counts.timed_out += 1,
                Progress::Stopped => counts.stopped += 1,
            }
        }
        counts
    }
    pub fn columns(&self) -> &[String] {
        &self.columns
    }
    /// Virtual table entries, including status rows and any group headings.
    pub fn len(&self, grouped: bool) -> usize {
        self.targets.last().map_or(0, |t| t.span(grouped).end())
    }
    pub fn is_empty(&self) -> bool {
        self.len(false) == 0
    }

    pub fn entry(&self, index: usize, grouped: bool) -> Option<Entry> {
        // The first span ending after this index skips all empty spans.
        let i = self
            .targets
            .partition_point(|t| t.span(grouped).end() <= index);
        let span = self.targets.get(i)?.span(grouped);
        let offset = index - span.start;
        if span.heading && offset == 0 {
            return Some(Entry::Group(i));
        }
        Some(Entry::Row {
            target: i,
            row: offset - usize::from(span.heading),
        })
    }

    /// The virtual header of a group has no data cells. Missing fields
    /// in a real row are typed nulls, not empty strings.
    pub fn cell(&self, entry: Entry, col: usize) -> Option<&Value> {
        let Entry::Row { target, row } = entry else {
            return None;
        };
        let target = self.targets.get(target)?;
        let data = target.result.as_ref()?.rows.get(row)?;
        if col >= self.columns.len() {
            return None;
        }
        if col == 0 {
            return Some(&target.name);
        }
        Some(
            target
                .columns
                .get(&col)
                .and_then(|&i| data.get(i))
                .unwrap_or(&Value::Null),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::{Row, Status};
    use crate::result::{Column, ColumnType, QueryKind};
    use crate::session::StoreForm;
    use std::path::PathBuf;
    fn row(path: &str) -> Row {
        Row {
            path: path.into(),
            form: StoreForm::Bundle,
            group: "x".into(),
            status: Status::Idle,
            tags: vec![],
            metadata: None,
            cached_while_locked: false,
            context: Default::default(),
        }
    }

    fn result(names: &[&str], values: &[i64]) -> ResultSet {
        ResultSet {
            columns: names
                .iter()
                .map(|name| Column {
                    name: (*name).into(),
                    column_type: ColumnType::Integer,
                })
                .collect(),
            rows: vec![values.iter().map(|v| Value::Integer(*v)).collect()],
            total_rows: 1,
            kept_rows: 1,
            truncated: false,
            query_kind: QueryKind::Read,
            timings: Default::default(),
            plan: None,
            notifications: vec![],
        }
    }

    #[test]
    fn safe_mode_detail_preserves_the_embedded_refusal_and_parse_error() {
        use crate::engine::RelateEngine;
        use crate::session::{Location, Params, RunOptions, Session};

        let reader = Session::open_snapshot(&RelateEngine, &Location::Memory).unwrap();
        let snapshot = reader.snapshot_time();
        let mut stack = Stack::new(&[row("docs.rl"), row("run-81.rl")]);
        let params = Params::from([("v".into(), Value::String("2.4".into()))]);
        for (i, statement) in ["MATCH (n) RETURN n.id AS ref, $v AS version", "MATCH ("]
            .into_iter()
            .enumerate()
        {
            stack.finish(
                i,
                reader
                    .run(statement, params.clone(), RunOptions::default())
                    .wait(),
            );
        }
        stack.align();
        assert_eq!(stack.totals().failed, 2);
        let [refused, invalid] = stack.targets() else {
            panic!()
        };
        assert!(
            matches!(
                refused.progress,
                Progress::Failed(SessionError::Rejected {
                    reason: Rejection::SafeMode,
                    ..
                })
            ),
            "{:?}",
            refused.progress
        );
        let detail = refused.failure_detail().unwrap();
        assert!(detail.contains("LIMIT 5") && !detail.contains("syntax error"));
        assert_eq!(refused.progress.label(), "Safe mode · add LIMIT");
        assert_eq!(stack.entry(0, false), Some(Entry::Group(0)));
        assert!(matches!(
            invalid.progress,
            Progress::Failed(SessionError::Rejected {
                reason: Rejection::Invalid,
                ..
            })
        ));
        let detail = invalid.failure_detail().unwrap();
        assert!(
            detail.contains("syntax error") && !detail.contains("LIMIT 5"),
            "{detail}"
        );
        assert!(reader.safe_mode());
        assert_eq!(reader.snapshot_time(), snapshot);
    }

    #[test]
    fn totals_count_successful_rows_even_when_null_and_keep_empty_successes() {
        let mut stack = Stack::new(&[row("a"), row("b"), row("c"), row("d")]);
        let mut data = result(&["v"], &[1]);
        data.rows[0][0] = Value::Null;
        data.total_rows = 4;
        data.truncated = true;
        stack.finish(0, Ok(data));
        let mut empty = result(&["v"], &[]);
        empty.rows.clear();
        empty.total_rows = 0;
        empty.kept_rows = 0;
        stack.finish(1, Ok(empty));
        stack.reading(2);
        stack.align();
        let completed = Totals {
            shown: 1,
            total: 4,
            succeeded: 2,
            ..Totals::default()
        };
        assert_eq!(stack.totals(), completed);
        stack.end_pending(SessionError::Cancelled);
        stack.align();
        assert_eq!(stack.len(false), 3);
        assert_eq!(stack.len(true), 5);
        assert_eq!(
            stack.totals(),
            Totals {
                stopped: 2,
                ..completed
            }
        );
    }

    #[test]
    fn across_sources_keep_duplicate_corrections_with_their_original_paths() {
        let mut rows = [row("a/memory.rl"), row("b/memory.rl"), row("c/run.rl")];
        for row in &mut rows[..2] {
            row.context.correction = Some("Docs agent".into());
        }
        let mut stack = Stack::new(&rows);
        rows[0].context.correction = Some("Renamed".into());
        rows.reverse();
        stack.finish(2, Err(SessionError::Closed));
        stack.finish(
            1,
            Err(SessionError::Locked {
                path: rows[1].path.clone(),
            }),
        );
        stack.finish(0, Ok(result(&["n"], &[3])));
        stack.align();
        for (i, (name, path)) in [
            ("A · Docs agent", "a/memory.rl"),
            ("B · Docs agent", "b/memory.rl"),
            ("C · c · run", "c/run.rl"),
        ]
        .into_iter()
        .enumerate()
        {
            let target = &stack.targets()[i];
            assert_eq!(target.name(), name);
            assert_eq!(target.path, PathBuf::from(path));
            let heading = Entry::Group(i);
            assert_eq!(stack.entry(i + usize::from(i > 0), true), Some(heading));
            if i == 0 {
                assert_eq!(stack.entry(0, false), stack.entry(1, true));
                assert_eq!(
                    stack.cell(stack.entry(0, false).unwrap(), 0),
                    Some(&Value::String(name.into()))
                );
            } else {
                assert_eq!(stack.entry(i, false), Some(heading));
            }
        }
    }

    #[test]
    fn across_groups_offset_only_visible_rows_as_targets_finish() {
        use Entry::{Group, Row};
        let mut stack = Stack::new(&[row("a"), row("b"), row("c"), row("d"), row("e")]);
        let check = |stack: &Stack<PathBuf>, flat: &[Entry], grouped: &[Entry]| {
            assert_eq!(stack.is_empty(), flat.is_empty());
            for (grouped, expected) in [(false, flat), (true, grouped)] {
                assert_eq!(stack.len(grouped), expected.len());
                for i in 0..=expected.len() + 1 {
                    assert_eq!(
                        stack.entry(i, grouped),
                        expected.get(i).copied(),
                        "index {i}, grouped {grouped}"
                    );
                }
            }
        };
        stack.reading(0);
        check(&stack, &[], &[]);
        stack.finish(3, Err(SessionError::Locked { path: "d".into() }));
        stack.align();
        check(&stack, &[Group(3)], &[Group(3)]);
        let mut data = result(&["v"], &[5]);
        data.rows.push(vec![Value::Integer(6)]);
        data.kept_rows = 2;
        data.total_rows = 4;
        data.truncated = true;
        stack.finish(2, Ok(data));
        stack.align();
        let first = Row { target: 2, row: 0 };
        let second = Row { target: 2, row: 1 };
        let flat = [first, second, Group(3)];
        check(&stack, &flat, &[Group(2), first, second, Group(3)]);
        stack.toggle_group(2);
        check(&stack, &flat, &[Group(2), Group(3)]);

        let mut empty = result(&["v"], &[]);
        empty.rows.clear();
        empty.kept_rows = 0;
        empty.total_rows = 0;
        stack.finish(0, Ok(empty));
        stack.align();
        check(&stack, &flat, &[Group(0), Group(2), Group(3)]);
        stack.finish(1, Err(SessionError::Closed));
        stack.align();
        check(
            &stack,
            &[Group(1), first, second, Group(3)],
            &[Group(0), Group(1), Group(2), Group(3)],
        );
        stack.finish(4, Ok(result(&["other"], &[8])));
        stack.align();
        let last = Row { target: 4, row: 0 };
        let flat = [Group(1), first, second, Group(3), last];
        check(
            &stack,
            &flat,
            &[Group(0), Group(1), Group(2), Group(3), Group(4), last],
        );
        for i in 0..5 {
            assert_eq!(stack.cell(Group(i), 1), None);
        }
        assert_eq!(stack.targets()[2].progress.label(), "First 2 of 4 rows");
        let export = stack.export_csv(false);
        assert!(export.ends_with("C · c,Data,5,\nC · c,Data,6,\nE · e,Data,,8\n"));
        let counts = stack.totals();
        assert_eq!(
            counts,
            Totals {
                shown: 3,
                total: 5,
                succeeded: 3,
                failed: 1,
                locked: 1,
                ..Totals::default()
            }
        );
        assert_eq!(stack.cell(second, 0), Some(&Value::String("C · c".into())));
        assert_eq!(stack.cell(second, 1), Some(&Value::Integer(6)));
        assert_eq!(stack.cell(second, 2), Some(&Value::Null));
        assert_eq!(stack.cell(last, 1), Some(&Value::Null));
        stack.toggle_group(2);
        check(
            &stack,
            &flat,
            &[
                Group(0),
                Group(1),
                Group(2),
                first,
                second,
                Group(3),
                Group(4),
                last,
            ],
        );
        assert_eq!(stack.totals(), counts);
        assert_eq!(stack.export_csv(false), export);
    }

    #[test]
    fn across_export_keeps_real_nulls_and_metadata_separate_even_with_collisions() {
        let mut rows = [
            row("/private/a.rl"),
            row("/private/b.rl"),
            row("/private/c.rl"),
        ];
        for row in &mut rows {
            row.context.correction = Some("Docs".into());
        }
        let mut stack = Stack::new(&rows);
        let mut data = result(&["database", "status", "path"], &[1, 2, 3]);
        data.rows[0][0] = Value::String("say \"yes\", please".into());
        data.rows[0][1] = Value::String("Locked".into());
        data.rows.push(vec![Value::Null; 3]);
        data.kept_rows = 2;
        data.total_rows = 4;
        data.truncated = true;
        stack.finish(0, Ok(data));
        stack.finish(
            1,
            Err(SessionError::Locked {
                path: rows[1].path.clone(),
            }),
        );
        stack.finish(
            2,
            Err(SessionError::Io {
                message: "cannot open /private/c.rl or /other/secret".into(),
            }),
        );
        stack.align();

        let csv = stack.export_csv(false);
        assert_eq!(
            csv,
            concat!(
                "database,status,database (2),status (2),path\n",
                "A · Docs,Partial · First 2 of 4 rows,,,\n",
                "B · Docs,Partial · Locked,,,\n",
                "C · Docs,Partial · Failed,,,\n",
                "A · Docs,Data,\"say \"\"yes\"\", please\",Locked,3\n",
                "A · Docs,Data,,,\n"
            )
        );
        let with_paths = stack.export_csv(true);
        assert!(with_paths.starts_with("database,status,path (2),database (2),status (2),path\n"));
        assert!(with_paths.contains("B · Docs,Partial · Locked,/private/b.rl"));
        assert!(!with_paths.contains("secret"));
        let selected = BTreeSet::from([stack.entry(2, true).unwrap()]);
        let tsv = stack.copy_tsv(&selected, false);
        assert!(tsv.ends_with("A · Docs\tData\t\t\t\n"));
        assert!(!tsv.contains("please") && !tsv.contains('/'));
        assert!(stack.copy_tsv(&selected, true).contains("/private/a.rl"));

        let json = stack.export_json(false);
        assert!(!json.contains('/'));
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(report["partial"], true);
        assert_eq!(report["coverage"][1]["status"], "Locked");
        assert_eq!(report["coverage"][2]["status"], "Failed");
        assert!(report["coverage"][0].get("path").is_none());
        let data = report["rows"].as_array().unwrap();
        assert_eq!(data.len(), 2);
        assert_eq!(data[0]["database"], "A · Docs");
        assert_eq!(data[0]["values"]["status (2)"]["value"], "Locked");
        assert_eq!(data[0]["values"]["path"]["value"], 3);
        assert_eq!(data[1]["values"]["database (2)"]["type"], "NULL");
        let with_paths = stack.export_json(true);
        assert!(with_paths.contains("/private/c.rl") && !with_paths.contains("secret"));
    }

    #[test]
    fn across_export_retains_empty_sources_and_sparse_columns_in_target_order() {
        let mut stack = Stack::new(&[row("a.rl"), row("b.rl"), row("c.rl")]);
        stack.finish(2, Ok(result(&["b"], &[3])));
        let mut empty = result(&["a"], &[]);
        empty.rows.clear();
        empty.kept_rows = 0;
        empty.total_rows = 0;
        stack.finish(1, Ok(empty));
        stack.finish(0, Ok(result(&["a"], &[1])));
        stack.align();
        assert!(!stack.partial());
        assert_eq!(
            stack.copy_tsv(&BTreeSet::new(), false),
            concat!(
                "database\tstatus\ta\tb\n",
                "A · a\tComplete · 1 row\t\t\n",
                "B · b\tComplete · 0 rows\t\t\n",
                "C · c\tComplete · 1 row\t\t\n",
                "A · a\tData\t1\t\n",
                "C · c\tData\t\t3\n"
            )
        );
    }

    #[test]
    fn union_by_name_in_target_order_including_duplicates_and_sparse_nulls() {
        let mut stack = Stack::new(&[row("a/store.rl"), row("b/store.rl"), row("c.rl")]);
        stack.finish(1, Ok(result(&["b", "a", "database"], &[4, 3, 7])));
        stack.align();
        assert_eq!(
            stack.entry(0, false),
            Some(Entry::Row { target: 1, row: 0 })
        );
        stack.finish(0, Ok(result(&["a", "a", "status"], &[1, 2, 6])));
        stack.finish(
            2,
            Err(SessionError::TimedOut {
                limit: std::time::Duration::from_secs(1),
            }),
        );
        stack.align();
        assert_eq!(
            stack.columns(),
            ["database", "a", "a (2)", "status (2)", "b", "database (2)"]
        );
        let cell = |i, j| stack.cell(stack.entry(i, false).unwrap(), j).unwrap();
        assert_eq!(cell(0, 0), &Value::String("A · a · store".into()));
        assert_eq!(cell(0, 2), &Value::Integer(2));
        assert_eq!(cell(0, 4), &Value::Null);
        assert_eq!(cell(1, 1), &Value::Integer(3));
        assert_eq!(cell(1, 2), &Value::Null);
        assert_eq!(cell(1, 5), &Value::Integer(7));
        assert_eq!(stack.targets()[2].progress.label(), "Timed out");
        assert_eq!(stack.entry(2, false), Some(Entry::Group(2)));
        assert_eq!(stack.cell(Entry::Group(2), 1), None);
        assert_eq!(stack.entry(2, true), Some(Entry::Group(1)));
        assert_eq!(stack.entry(4, true), Some(Entry::Group(2)));
        assert_eq!(stack.entry(5, true), None);

        let csv = stack.export_csv(false);
        assert!(csv.starts_with("database,status,a,a (2),status (2),b,database (2)\n"));
        assert!(csv.contains("A · a · store,Data,1,2,6,,\n"));
        let report: serde_json::Value = serde_json::from_str(&stack.export_json(false)).unwrap();
        assert_eq!(report["rows"][0]["values"]["a"]["value"], 1);
        assert_eq!(report["rows"][0]["values"]["a (2)"]["value"], 2);
        assert_eq!(report["rows"][1]["values"]["a (2)"]["type"], "NULL");
    }
}
