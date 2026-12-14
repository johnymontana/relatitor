//! Fleet rows, order, filters and selection. Selection follows canonical
//! paths across refreshes, never an index that now names a different store.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use crate::catalog::ColdCatalog;
use crate::result::table::SortDirection;
use crate::session::StoreForm;

use super::{Row, Snapshot, Status};

impl Row {
    pub fn catalog(&self) -> Option<&ColdCatalog> {
        self.metadata.as_ref()?.catalog.as_ref()
    }

    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub fn format(&self) -> Option<String> {
        if self.form == StoreForm::MarkdownVault {
            return Some("Markdown".into());
        }
        Some(
            self.metadata
                .as_ref()?
                .store
                .snapshot_format
                .as_ref()?
                .to_string(),
        )
    }

    pub fn form_name(&self) -> &'static str {
        match self.form {
            StoreForm::Bundle => ".rl",
            StoreForm::Directory => "Directory",
            StoreForm::MarkdownVault => "Vault",
            StoreForm::Memory => "Memory",
            StoreForm::Remote => "Remote",
        }
    }

    pub fn status_name(&self) -> String {
        match &self.status {
            Status::Idle if self.form == StoreForm::MarkdownVault => "Vault".into(),
            Status::Idle => "Idle".into(),
            Status::WriterActive => "Writer active".into(),
            Status::Served { ports } => format!(
                "Served · {}",
                ports
                    .iter()
                    .map(u16::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Status::UnbootstrappedVault => "Vault".into(),
            Status::Unknown => "Unknown".into(),
        }
    }

    fn matches(&self, filter: &str, tag: Option<&str>) -> bool {
        if tag.is_some_and(|t| !self.tags.iter().any(|s| s == t)) {
            return false;
        }
        if filter.is_empty() {
            return true;
        }
        let mut text = format!(
            "{} {} {} {} {}",
            self.path.display(),
            self.form_name(),
            self.format().unwrap_or_default(),
            self.status_name(),
            self.tags.join(" ")
        );
        for n in [
            Column::Size,
            Column::Nodes,
            Column::Relationships,
            Column::Checkpoint,
        ]
        .into_iter()
        .filter_map(|column| column.number(self))
        {
            text.push(' ');
            text.push_str(&n.to_string());
        }
        let text = text.to_lowercase();
        filter.split_whitespace().all(|term| text.contains(term))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Column {
    Name,
    Status,
    Form,
    Format,
    Size,
    Nodes,
    Relationships,
    Checkpoint,
    Tags,
    Path,
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
enum Key {
    Number(u64),
    Text(String),
}

impl Column {
    pub fn number(self, row: &Row) -> Option<u64> {
        match self {
            Self::Size => Some(row.metadata.as_ref()?.total_bytes),
            Self::Nodes => Some(row.catalog()?.nodes),
            Self::Relationships => Some(row.catalog()?.relationships),
            Self::Checkpoint => row.metadata.as_ref()?.checkpoint_lsn,
            _ => None,
        }
    }

    fn key(self, row: &Row) -> Option<Key> {
        let text = match self {
            Self::Name => row.name(),
            Self::Path => row.path.to_string_lossy().into_owned(),
            Self::Form => row.form_name().into(),
            Self::Format => row.format()?,
            Self::Status => row.status_name(),
            Self::Tags => row.tags.join(" "),
            _ => return self.number(row).map(Key::Number),
        };
        Some(Key::Text(text.to_lowercase()))
    }
}

pub enum Entry {
    /// All indexes refer to rows in the current snapshot.
    Group {
        key: String,
        members: Vec<usize>,
        collapsed: bool,
    },
    Store(usize),
}

impl Entry {
    fn members(&self) -> &[usize] {
        match self {
            Self::Group { members, .. } => members,
            Self::Store(row) => std::slice::from_ref(row),
        }
    }
}

pub struct Table {
    snapshot: Snapshot,
    entries: Vec<Entry>,
    sort: (Column, SortDirection),
    filter: String,
    tag: Option<String>,
    collapsed: BTreeSet<String>,
    selected: BTreeSet<PathBuf>,
    focus: Option<usize>,
    anchor: Option<PathBuf>,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            entries: vec![],
            sort: (Column::Name, SortDirection::Ascending),
            filter: String::new(),
            tag: None,
            collapsed: BTreeSet::new(),
            selected: BTreeSet::new(),
            focus: None,
            anchor: None,
        }
    }
}

impl Table {
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn sort(&self) -> (Column, SortDirection) {
        self.sort
    }
    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }
    pub fn selected(&self) -> &BTreeSet<PathBuf> {
        &self.selected
    }
    pub fn preview(&self) -> Option<&Row> {
        self.focus.map(|i| &self.snapshot.rows[i])
    }
    pub fn targets(&self) -> Vec<Row> {
        self.snapshot
            .rows
            .iter()
            .filter(|row| self.selected.contains(&row.path))
            .cloned()
            .collect()
    }
    pub fn checked(&self, entry: &Entry) -> usize {
        entry
            .members()
            .iter()
            .filter(|&&i| self.selected.contains(&self.snapshot.rows[i].path))
            .count()
    }

    pub fn replace(&mut self, snapshot: Snapshot) {
        self.focus = self
            .preview()
            .and_then(|old| snapshot.rows.iter().position(|row| row.path == old.path));
        self.snapshot = snapshot;
        self.rebuild();
    }

    pub fn sort_by(&mut self, column: Column) {
        let direction = if column == self.sort.0 {
            self.sort.1.reversed()
        } else {
            SortDirection::Ascending
        };
        self.sort = (column, direction);
        self.rebuild();
    }
    pub fn filter(&mut self, text: &str) {
        self.filter = text.trim().to_lowercase();
        self.rebuild();
    }
    pub fn filter_tag(&mut self, tag: Option<String>) {
        self.tag = tag;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let rows = &self.snapshot.rows;
        let (column, direction) = self.sort;
        let mut order: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.matches(&self.filter, self.tag()))
            .map(|(i, row)| (i, column.key(row)))
            .collect();
        order.sort_by(|(i, a), (j, b)| {
            // Unknowns always trail real measurements in either direction.
            let cmp = match (a, b) {
                (Some(a), Some(b)) if direction == SortDirection::Descending => b.cmp(a),
                (Some(a), Some(b)) => a.cmp(b),
                _ => a.is_none().cmp(&b.is_none()),
            };
            cmp.then_with(|| rows[*i].path.cmp(&rows[*j].path))
        });
        // Never hand a hidden database to Compare, Query across or a batch tag.
        // Folding is visual only. A folded group's checked state remains visible.
        let matching: BTreeSet<_> = order.iter().map(|(i, _)| &rows[*i].path).collect();
        self.selected.retain(|path| matching.contains(path));
        self.anchor = self.anchor.take().filter(|path| matching.contains(path));
        self.focus = self
            .focus
            .filter(|i| matching.contains(&rows[*i].path))
            .or_else(|| order.first().map(|(i, _)| *i));
        let mut groups = Vec::<Vec<usize>>::new();
        let mut by_name = HashMap::new();
        for (i, _) in order {
            let index = *by_name.entry(&rows[i].group).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[index].push(i);
        }
        self.entries.clear();
        for members in groups {
            let key = &rows[members[0]].group;
            if members.len() > 1 {
                let collapsed = self.collapsed.contains(key);
                self.entries.push(Entry::Group {
                    key: key.clone(),
                    members: members.clone(),
                    collapsed,
                });
                if collapsed {
                    continue;
                }
            }
            self.entries.extend(members.into_iter().map(Entry::Store));
        }
    }

    pub fn collapse(&mut self, index: usize) {
        if let Some(Entry::Group { key, .. }) = self.entries.get(index) {
            if !self.collapsed.remove(key) {
                self.collapsed.insert(key.clone());
            }
            self.rebuild();
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// A row click previews, a checkbox toggles, Shift extends the range.
    pub fn click(&mut self, index: usize, checkbox: bool, shift: bool) {
        let Some(entry) = self.entries.get(index) else {
            return;
        };
        let rows = &self.snapshot.rows;
        let first = entry.members()[0];
        if !checkbox && !shift && matches!(entry, Entry::Group { .. }) {
            self.collapse(index);
            return;
        }
        self.focus = Some(first);
        if shift
            && let Some(start) = self
                .anchor
                .as_ref()
                .and_then(|path| position(&self.entries, rows, path))
        {
            for entry in &self.entries[start.min(index)..=start.max(index)] {
                // Passing a header must not select children outside the range.
                if matches!(
                    entry,
                    Entry::Store(_)
                        | Entry::Group {
                            collapsed: true,
                            ..
                        }
                ) {
                    self.selected
                        .extend(entry.members().iter().map(|&i| rows[i].path.clone()));
                }
            }
            self.selected
                .extend(entry.members().iter().map(|&i| rows[i].path.clone()));
            return;
        }
        self.anchor = Some(rows[first].path.clone());
        if checkbox || shift {
            let remove = self.checked(entry) == entry.members().len();
            for &i in entry.members() {
                if remove {
                    self.selected.remove(&rows[i].path);
                } else {
                    self.selected.insert(rows[i].path.clone());
                }
            }
        }
    }
}

fn position(entries: &[Entry], rows: &[Row], path: &Path) -> Option<usize> {
    entries.iter().position(|entry| match entry {
        Entry::Store(i) => rows[*i].path == path,
        Entry::Group {
            members, collapsed, ..
        } => *collapsed && members.iter().any(|&i| rows[i].path == path),
    })
}

#[cfg(test)]
mod tests;
