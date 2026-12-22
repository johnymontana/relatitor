//! Explicit, in-memory sharing of selected Fleet evidence (AF8).
//! The preview is the only text that can leave this module. Local references
//! are kept for verification and never formatted or persisted.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use super::{
    Row, Status, context,
    read::{Event, Reads, wait},
    references::{RecordRef, exact_excerpt},
};
use crate::result::{Value, table::cell_text};
use crate::session::{CancelToken, SessionError, StoreForm};

/// Optional comparison fields. Neither arbitrary properties nor graph routes
/// are part of a handoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Project,
    Release,
    Status,
    Date,
}

impl Field {
    pub const ALL: [Self; 4] = [Self::Project, Self::Release, Self::Status, Self::Date];

    fn property(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Release => "release",
            Self::Status => "status",
            Self::Date => "date",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Release => "Release",
            Self::Status => "Status",
            Self::Date => "Date",
        }
    }
}

#[derive(Clone)]
pub struct Item {
    row: Arc<Row>,
    record: Arc<RecordRef>,
    heading: String,
    fields: BTreeMap<Field, String>,
    included: BTreeSet<Field>,
    wording: Option<String>,
    excerpt: Option<Range<usize>>,
}

impl Item {
    pub fn heading(&self) -> &str {
        &self.heading
    }

    /// For the local selection guard only.
    pub fn source_path(&self) -> &Path {
        &self.row.path
    }

    pub fn same_source(&self, row: &Row) -> bool {
        row.same_observation(&self.row)
    }

    pub fn original(&self) -> Option<&str> {
        let Value::Node(node) = self.record.value() else {
            return None;
        };
        match node.properties.get(self.wording.as_ref()?)? {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn excerpt(&self) -> Option<&str> {
        self.original()?.get(self.excerpt.clone()?)
    }

    pub fn value(&self, field: Field) -> Option<&str> {
        self.fields.get(&field).map(String::as_str)
    }

    pub fn includes(&self, field: Field) -> bool {
        self.included.contains(&field)
    }

    fn text(&self) -> String {
        let mut lines = vec![self.heading.clone()];
        for field in &self.included {
            lines.push(format!("{} · {}", field.label(), self.fields[field]));
        }
        if let Some(excerpt) = self.excerpt() {
            lines.push(quote(excerpt));
        }
        lines.join("\n")
    }
}

/// Preserve line endings, including CRLF, and mark each line of a multiline
/// passage so a heading inside a quote cannot look like a separate citation.
fn quote(excerpt: &str) -> String {
    if !excerpt.contains(LINE_BREAKS) {
        return excerpt.to_owned();
    }
    let mut quoted = String::new();
    let mut previous = '\n';
    for ch in excerpt.chars() {
        if LINE_BREAKS.contains(&previous) && !(previous == '\r' && ch == '\n') {
            quoted.push_str("> ");
        }
        quoted.push(ch);
        previous = ch;
    }
    quoted
}

/// Fleet's suggested context name can include a private parent folder.
/// Only use a user-supplied name or the store's own name for sharing.
fn source_name(row: &Row) -> String {
    row.context.correction.clone().unwrap_or_else(|| {
        if row.form == StoreForm::Bundle {
            row.path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            row.name()
        }
    })
}

/// Only the source attribution is included when a record is first added.
/// Keep both the excerpt and the optional fields opt-in.
#[derive(Clone, Default)]
pub struct Draft {
    items: Vec<Item>,
}

const IDENTIFY: &str = "Choose a record with a stored text or integer ID.";
const CHANGED: &str = "The source changed or is unavailable. Search again and review the record.";
const STOPPED: &str = "Handoff check stopped.";
const LINE_BREAKS: [char; 4] = ['\n', '\r', '\u{2028}', '\u{2029}'];

fn single_line(value: &str) -> bool {
    !value.trim().is_empty() && !value.contains(LINE_BREAKS) && !value.chars().any(char::is_control)
}

impl Draft {
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Pass the row and the wording property for the exact selected occurrence.
    /// A local node number cannot identify a record in a fresh snapshot.
    pub fn add(
        &mut self,
        row: &Row,
        record: RecordRef,
        wording: Option<&str>,
    ) -> Result<usize, &'static str> {
        if !row.complete_observation()
            || row.status == Status::WriterActive
            || !record.origin().matches_row(row)
        {
            return Err(CHANGED);
        }
        let Value::Node(node) = record.value() else {
            return Err(IDENTIFY);
        };
        // The citation gives only the ID. A composite lookup could be
        // unique even though that ID alone points to several records.
        if record.key().len() != 1 {
            return Err(IDENTIFY);
        }
        let id = match record.key().get("id") {
            Some(value @ (Value::String(_) | Value::Integer(_))) => cell_text(value),
            _ => return Err(IDENTIFY),
        };
        let name = source_name(row);
        let label = record.owner().name();
        if [&name[..], label, &id[..]]
            .into_iter()
            .any(|part| !single_line(part) || part.contains(['/', '\\']))
        {
            return Err("Use a context name, label and ID without paths or line breaks.");
        }
        let heading = format!("{name} · {label} {id}");
        for item in self.items.iter().filter(|item| item.heading == heading) {
            if !item.same_source(row) {
                return Err("Give these contexts distinct names before sharing this reference.");
            }
            // Text and integer IDs can have identical display values. Two
            // passages may share a heading only when their references agree.
            if item.record.owner() != record.owner() || item.record.key() != record.key() {
                return Err("Another record in this handoff has the same displayed reference.");
            }
        }
        let fields = Field::ALL
            .into_iter()
            .filter_map(|field| {
                let value = node.properties.get(field.property())?;
                match value {
                    Value::String(_)
                    | Value::Integer(_)
                    | Value::Float(_)
                    | Value::Boolean(_)
                    | Value::Date(_)
                    | Value::DateTime(_)
                    | Value::LocalDateTime(_) => {
                        let text = cell_text(value);
                        single_line(&text).then_some((field, text))
                    }
                    _ => None,
                }
            })
            .collect();
        let index = self.items.len();
        self.items.push(Item {
            row: Arc::new(row.clone()),
            record: Arc::new(record),
            heading,
            fields,
            included: BTreeSet::new(),
            wording: wording.map(str::to_owned),
            excerpt: None,
        });
        Ok(index)
    }

    pub fn remove(&mut self, index: usize) -> bool {
        if index >= self.items.len() {
            return false;
        }
        self.items.remove(index);
        true
    }

    pub fn move_to(&mut self, from: usize, to: usize) -> bool {
        if from == to || from >= self.items.len() || to >= self.items.len() {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        true
    }

    pub fn toggle(&mut self, index: usize, field: Field) -> bool {
        let Some(item) = self
            .items
            .get_mut(index)
            .filter(|item| item.value(field).is_some())
        else {
            return false;
        };
        if !item.included.remove(&field) {
            item.included.insert(field);
        }
        true
    }

    /// An empty choice clears the passage. Reject edits or oversized excerpts
    /// without changing the last valid selection.
    pub fn set_excerpt(&mut self, index: usize, text: &str) -> Result<(), &'static str> {
        let item = self.items.get_mut(index).ok_or("Select a record.")?;
        item.excerpt = if text.is_empty() {
            None
        } else {
            if text
                .chars()
                .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t'))
            {
                return Err("Choose a passage without control characters.");
            }
            let original = item
                .original()
                .ok_or("This record has no wording to quote.")?;
            Some(exact_excerpt(original, 0..original.len(), text)?)
        };
        Ok(())
    }

    pub fn preview(&self) -> String {
        self.items
            .iter()
            .map(Item::text)
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Blocking. Run on a frozen copy off the UI thread. Read each source
    /// once, using the same bounded, verified snapshots as context search.
    /// Refuse the entire copy if any record cannot be verified.
    pub fn verified_text(
        &self,
        settings: Option<&Path>,
        cancel: &CancelToken,
    ) -> Result<String, String> {
        if self.items.is_empty() {
            return Err("Add a record to the handoff.".into());
        }
        if cancel.is_cancelled() {
            return Err(STOPPED.into());
        }
        let mut grouped = BTreeMap::new();
        for item in &self.items {
            let source = grouped.entry(item.source_path()).or_insert_with(|| Review {
                row: item.row.clone(),
                records: vec![],
            });
            if !item.same_source(&source.row) {
                return Err(CHANGED.into());
            }
            source.records.push(item.record.clone());
        }
        let rows = Arc::new(grouped.into_values().collect::<Vec<_>>());
        let expected = rows.clone();
        let selected = rows.clone();
        let path = settings.map(Path::to_owned);
        let reads = Reads::start_rows(
            rows.iter()
                .enumerate()
                .map(|(i, source)| (i, source.row.as_ref())),
            settings,
            move |i| context::verify(&expected[i].row, path.clone()),
            move |i, session, stop| {
                for record in &selected[i].records {
                    if stop.is_cancelled() {
                        return Err(SessionError::Cancelled);
                    }
                    wait(record.resolve(session), stop)?.map_err(|_| context::changed())?;
                }
                Ok(())
            },
        )
        .map_err(|_| "Could not start the handoff check.")?;
        let mut completed = 0;
        let mut failure = None;
        while let Some(event) = reads.wait(cancel).map_err(|_| STOPPED)? {
            if let Event::Done(i, result) = event {
                // Stop the remaining checks on the first rejection. Drain
                // the pool off the UI thread so a retry or an immediate
                // writer cannot race a still-open reader on another source.
                if result.is_err() && failure.is_none() {
                    failure = Some(rows[i].error());
                    reads.cancel();
                }
                completed += 1;
            }
        }
        if let Some(error) = failure {
            return Err(error);
        }
        if completed != rows.len() {
            return Err(CHANGED.into());
        }
        // The first source can change while a slower source is still reading.
        for source in rows.iter() {
            context::verify(&source.row, settings.map(Path::to_owned))
                .map_err(|_| source.error())?;
        }
        if cancel.is_cancelled() {
            return Err(STOPPED.into());
        }
        Ok(self.preview())
    }
}

struct Review {
    row: Arc<Row>,
    records: Vec<Arc<RecordRef>>,
}

impl Review {
    fn error(&self) -> String {
        format!("{} · {CHANGED}", source_name(&self.row))
    }
}
