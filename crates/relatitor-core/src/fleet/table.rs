//! Fleet rows, order, filters and selection. Selection follows canonical
//! paths across refreshes, never an index that now names a different store.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::catalog::ColdCatalog;
use crate::result::table::SortDirection;
use crate::session::StoreForm;

use super::{
    Row, Snapshot, Status,
    context::{Checked, OntologyCheck, OntologyStatus},
    review::{self, Baseline},
};
use crate::ontology::Document;
use crate::settings::StoreIdentity;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum GroupBy {
    #[default]
    Filename,
    Ontology,
}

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
            "{} {} {} {} {} {} {}",
            self.path.display(),
            self.context_name(),
            self.context.group_label(),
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
    Ontology,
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
            Self::Ontology => row.context.group_label().to_owned(),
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

#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupKey {
    Filename(String),
    NamedOntology(String),
    OntologyStatus(OntologyStatus),
}

impl GroupKey {
    pub fn heading(&self) -> String {
        match self {
            Self::Filename(name) => name.clone(),
            Self::NamedOntology(name) => {
                // Quote names that resemble status headings, including names
                // that contain those quotes themselves.
                let unquoted = name.trim_matches(['“', '”']);
                if OntologyStatus::ALL
                    .iter()
                    .any(|status| status.label() == unquoted)
                {
                    format!("“{name}”")
                } else {
                    name.clone()
                }
            }
            Self::OntologyStatus(status) => status.label().to_owned(),
        }
    }
}

pub enum Entry {
    /// All indexes refer to rows in the current snapshot.
    Group {
        key: GroupKey,
        members: Vec<usize>,
        collapsed: bool,
    },
    Store(usize),
}

/// The identity of an entry is independent of sort order and row recycling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKey {
    Group(GroupKey),
    Store(PathBuf),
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
    group_by: GroupBy,
    revision: u64,
    entries: Vec<Entry>,
    sort: (Column, SortDirection),
    filter: String,
    since_review: bool,
    reviews: HashMap<PathBuf, Baseline>,
    tag: Option<String>,
    collapsed: BTreeSet<GroupKey>,
    selected: BTreeSet<PathBuf>,
    cursor: Option<EntryKey>,
    focus: Option<usize>,
    anchor: Option<PathBuf>,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            group_by: GroupBy::default(),
            revision: 0,
            entries: vec![],
            sort: (Column::Name, SortDirection::Ascending),
            filter: String::new(),
            since_review: false,
            reviews: HashMap::new(),
            tag: None,
            collapsed: BTreeSet::new(),
            selected: BTreeSet::new(),
            cursor: None,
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
    pub fn entry_key(&self, entry: &Entry) -> EntryKey {
        match entry {
            Entry::Group { key, .. } => EntryKey::Group(key.clone()),
            Entry::Store(i) => EntryKey::Store(self.snapshot.rows[*i].path.clone()),
        }
    }

    /// The keyboard cursor can land on a group or a checkbox without
    /// changing the preview. A folded group stands in for a hidden member.
    pub fn cursor(&self) -> Option<usize> {
        match self.cursor.as_ref()? {
            EntryKey::Group(group) => self
                .entries
                .iter()
                .position(|entry| matches!(entry, Entry::Group {key, ..} if key == group)),
            EntryKey::Store(path) => position(&self.entries, &self.snapshot.rows, path),
        }
    }

    /// Arrows preview stores without extending a range or folding a group.
    pub fn move_to(&mut self, index: usize) {
        if let Some(entry) = self.entries.get(index) {
            self.cursor = Some(self.entry_key(entry));
            if let Entry::Store(i) = entry {
                self.focus = Some(*i);
            }
        }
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

    pub fn replace(&mut self, mut snapshot: Snapshot) {
        let previous: HashMap<_, _> = self
            .snapshot
            .rows
            .iter()
            .map(|row| (&row.path, row))
            .collect();
        for row in &mut snapshot.rows {
            if let Some(saved) = previous.get(&row.path) {
                if row.same_store(saved) {
                    row.restore_context(&saved.identity(), &saved.context);
                } else {
                    self.selected.remove(&row.path);
                    if self.anchor.as_ref() == Some(&row.path) {
                        self.anchor = None;
                    }
                }
            }
        }
        self.focus = self
            .preview()
            .and_then(|old| snapshot.rows.iter().position(|row| row.path == old.path));
        self.snapshot = snapshot;
        self.rebuild();
    }

    pub fn grouping(&self) -> GroupBy {
        self.group_by
    }

    pub fn group_by(&mut self, grouping: GroupBy) {
        if self.group_by != grouping {
            self.group_by = grouping;
            self.collapsed.clear();
            self.rebuild();
        }
    }

    /// Empty text restores the suggestion. Never change the database path or
    /// the filename group, even if the correction affects the active filter.
    pub fn correct_context(&mut self, key: &StoreIdentity, name: &str) {
        if let Some(row) = self
            .snapshot
            .rows
            .iter_mut()
            .find(|row| row.identity() == *key)
        {
            row.context.correct(name);
            self.rebuild();
        }
    }

    pub fn ontology_check(&mut self) -> OntologyCheck {
        OntologyCheck::freeze(
            self.snapshot
                .rows
                .iter_mut()
                .filter(|r| self.selected.contains(&r.path)),
        )
    }

    /// Return only accepted results for persistence. A superseded request
    /// must not overwrite another window's settings for the same path.
    pub fn apply_checks(&mut self, checks: Vec<Checked>) -> Vec<StoreIdentity> {
        let mut contexts: HashMap<_, _> = self
            .snapshot
            .rows
            .iter_mut()
            .map(|row| (row.identity(), &mut row.context))
            .collect();
        let accepted = checks
            .into_iter()
            .filter_map(|result| contexts.get_mut(&result.identity)?.apply(result))
            .collect();
        self.rebuild();
        accepted
    }

    /// After a confirmed save or restore (including a history-only failure),
    /// first replace the snapshot with fresh observations. None means a
    /// confirmed drop. For uncertain outcomes use invalidate_ontology.
    pub fn confirmed_ontology(&mut self, before: &Row, stored: Option<&Document>) {
        if let Some(row) = self
            .snapshot
            .rows
            .iter_mut()
            .find(|row| row.same_store(before))
        {
            if row.status == Status::Idle {
                row.context
                    .confirmed(stored.map(Document::metadata), std::time::SystemTime::now());
            } else {
                row.context.invalidate();
            }
            self.rebuild();
        }
    }

    pub fn invalidate_ontology(&mut self, key: &StoreIdentity) {
        if let Some(row) = self
            .snapshot
            .rows
            .iter_mut()
            .find(|row| row.identity() == *key)
        {
            row.context.invalidate();
            row.context.status(&row.status);
            self.rebuild();
        }
    }

    /// Capture this with a rendered index to reject clicks delivered after
    /// a filter, sort, regroup or watch update has reused that index.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Apply a rendered entry's action if its revision and index still match.
    pub fn click_at(&mut self, revision: u64, index: usize, checkbox: bool, shift: bool) -> bool {
        if revision != self.revision || index >= self.entries.len() {
            return false;
        }
        self.click(index, checkbox, shift);
        true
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

    pub fn reviews(&self) -> &HashMap<PathBuf, Baseline> {
        &self.reviews
    }

    pub fn restore_reviews(&mut self, reviews: impl IntoIterator<Item = (PathBuf, Baseline)>) {
        self.reviews.extend(reviews);
        self.rebuild();
    }

    pub fn clear_reviews(&mut self) -> HashMap<PathBuf, Baseline> {
        let old = std::mem::take(&mut self.reviews);
        self.rebuild();
        old
    }

    pub fn review_state(&self, row: &Row) -> review::State {
        self.state_at(row, SystemTime::now())
    }

    fn state_at(&self, row: &Row, now: SystemTime) -> review::State {
        review::state(row, self.reviews.get(&row.path), now)
    }

    pub fn since_review(&self) -> bool {
        self.since_review
    }

    pub fn filter_since_review(&mut self, enabled: bool) {
        self.since_review = enabled;
        self.rebuild();
    }

    fn rebuild(&mut self) {
        let now = SystemTime::now();
        self.revision = self.revision.wrapping_add(1);
        let rows = &self.snapshot.rows;
        let (column, direction) = self.sort;
        let mut order: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.matches(&self.filter, self.tag()))
            .filter(|(_, row)| {
                !self.since_review || self.state_at(row, now) != review::State::Unchanged
            })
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
        let mut groups = Vec::<(GroupKey, Vec<usize>)>::new();
        let mut by_key = HashMap::new();
        for (i, _) in order {
            let row = &rows[i];
            let key = match self.group_by {
                GroupBy::Filename => GroupKey::Filename(row.group.clone()),
                GroupBy::Ontology => row.context.group_name().map_or_else(
                    || GroupKey::OntologyStatus(row.context.group_status()),
                    |name| GroupKey::NamedOntology(name.to_owned()),
                ),
            };
            let index = *by_key.entry(key.clone()).or_insert_with(|| {
                groups.push((key, Vec::new()));
                groups.len() - 1
            });
            groups[index].1.push(i);
        }
        self.entries.clear();
        for (key, members) in groups {
            if members.len() > 1 || self.group_by == GroupBy::Ontology {
                let collapsed = self.collapsed.contains(&key);
                self.entries.push(Entry::Group {
                    key,
                    members: members.clone(),
                    collapsed,
                });
                if collapsed {
                    continue;
                }
            }
            self.entries.extend(members.into_iter().map(Entry::Store));
        }
        if self.cursor().is_none() {
            self.cursor = self.entries.first().map(|entry| self.entry_key(entry));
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
        self.cursor = Some(self.entry_key(entry));
        if !checkbox && !shift && matches!(entry, Entry::Group { .. }) {
            self.collapse(index);
            return;
        }
        if !checkbox || shift {
            self.focus = Some(first);
        }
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
