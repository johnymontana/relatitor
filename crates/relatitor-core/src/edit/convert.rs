//! Convert a profiled property to DATE through a staged group (#74).
//! The Time charts count a bounded sample of distinct values. A conversion
//! instead pages over every stored element of the named label or type.

use std::collections::{BTreeMap, HashSet};

use super::{Change, ElementId, GroupId, Stage, Target, bulk::CONFIRM_ABOVE};
use crate::catalog::{Owner, Profile, PropertyRow};
use crate::cypher::quote_name;
use crate::explore::time::{TimeProperty, parse_text_date, parse_year};
use crate::result::{Date, Value, table::cell_text};
use crate::session::{Params, Pending, RunOptions, Session, SessionError};

const PAGE: i64 = 512;
const SAMPLES: usize = 5;

/// A candidate from one of the two profilers. A real DATE is never eligible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    owner: Owner,
    property: String,
    years: bool,
}

impl Source {
    pub fn time(property: &TimeProperty) -> Option<Self> {
        property.is_inferred().then(|| Self {
            owner: Owner::Label(property.label.clone()),
            property: property.property.clone(),
            years: property.is_year(),
        })
    }

    pub fn schema(row: &PropertyRow, profile: &Profile) -> Option<Self> {
        let years = !profile.date_as_text
            && profile.min.as_ref().and_then(parse_year).is_some()
            && profile.max.as_ref().and_then(parse_year).is_some();
        (years || profile.date_as_text).then(|| Self {
            owner: row.owner.clone(),
            property: row.property.clone(),
            years,
        })
    }

    pub fn name(&self) -> String {
        format!("{}.{}", self.owner.display(), self.property)
    }

    pub fn suggested_key(&self) -> String {
        format!("{}Date", self.property)
    }

    fn statement(&self) -> String {
        let name = quote_name(self.owner.name());
        let pattern = match self.owner {
            Owner::Label(_) => format!("(e:{name})"),
            Owner::RelationshipType(_) => format!("()-[e:{name}]->()"),
        };
        format!(
            "MATCH {pattern} RETURN id(e) AS id, e[$source] AS original, keys(e) AS names ORDER BY id SKIP $skip LIMIT $limit"
        )
    }

    /// Keep all reads on the same editor queue. The entire owner is counted,
    /// independently of display limits and any active Explore conditions.
    pub fn preview(&self, session: &Session, options: RunOptions) -> Pending<Preview> {
        let editing = session.is_editor();
        let source = self.clone();
        session.submit(move |engine, cancel| {
            if !editing {
                return Err(SessionError::Unsupported {
                    message: "Enter edit mode to convert dates.".into(),
                });
            }
            let options = RunOptions {
                safe_mode: None,
                ..options.as_background()
            };
            let statement = source.statement();
            let mut params = Params::from([
                ("source".into(), Value::String(source.property.clone())),
                ("limit".into(), Value::Integer(PAGE)),
            ]);
            let mut preview = Preview {
                source,
                existing: HashSet::new(),
                parsed: Vec::new(),
                examples: Vec::new(),
                skipped: 0,
                unparsed: Vec::new(),
                timestamps: 0,
            };
            let mut failures = BTreeMap::new();
            let mut skip = 0;
            loop {
                if cancel.is_cancelled() {
                    return Err(SessionError::Cancelled);
                }
                params.insert("skip".into(), Value::Integer(skip));
                let page = engine.run(&statement, &params, &options, cancel)?;
                for row in &page.rows {
                    let [Value::Integer(id), value, Value::List(names)] = row.as_slice() else {
                        return Err(bad_row());
                    };
                    for key in names {
                        let Value::String(key) = key else {
                            return Err(bad_row());
                        };
                        if !preview.existing.contains(key) {
                            preview.existing.insert(key.clone());
                        }
                    }
                    if value == &Value::Null {
                        continue;
                    }
                    if let Some(date) = preview.date(value) {
                        if preview.examples.len() < SAMPLES {
                            preview.examples.push((cell_text(value), date));
                        }
                        let id = ElementId::Stored(*id);
                        let target = match preview.source.owner {
                            Owner::Label(_) => Target::Node(id),
                            Owner::RelationshipType(_) => Target::Relationship(id),
                        };
                        preview.parsed.push((target, date));
                    } else {
                        preview.skipped += 1;
                        let display = match value {
                            Value::String(s) => format!("{s:?}"),
                            other => format!("{} ({})", cell_text(other), other.type_name()),
                        };
                        *failures.entry(display).or_insert(0) += 1;
                    }
                }
                if page.rows.len() < PAGE as usize {
                    break;
                }
                skip += PAGE;
            }
            preview.unparsed = failures.into_iter().collect();
            Ok(preview)
        })
    }
}

fn bad_row() -> SessionError {
    SessionError::Engine {
        message: "Unexpected date conversion result. Nothing staged.".into(),
    }
}

#[derive(Debug)]
pub struct Preview {
    source: Source,
    existing: HashSet<String>,
    parsed: Vec<(Target, Date)>,
    pub examples: Vec<(String, Date)>,
    /// Every distinct invalid value and how often it occurred.
    pub unparsed: Vec<(String, usize)>,
    pub skipped: usize,
    timestamps: usize,
}

impl Preview {
    fn date(&mut self, value: &Value) -> Option<Date> {
        if self.source.years {
            return parse_year(value).map(|year| Date {
                year: year.into(),
                month: 1,
                day: 1,
            });
        }
        let Value::String(text) = value else {
            return None;
        };
        let date = parse_text_date(text)?;
        if text.len() > 10 {
            self.timestamps += 1;
        }
        Some(date)
    }

    pub fn count(&self) -> usize {
        self.parsed.len()
    }

    pub fn format(&self) -> &'static str {
        if self.source.years {
            "Integer year (1000–2100) · January 1 of that year"
        } else if self.timestamps == 0 {
            "ISO date · YYYY-MM-DD"
        } else if self.timestamps == self.count() {
            "ISO date-time · keeps the local day and drops the time"
        } else {
            "ISO dates and date-times · keeps the local day and drops the time"
        }
    }

    pub fn requires_confirmation(&self) -> bool {
        self.count() > CONFIRM_ABOVE
    }

    /// An absent destination replaces only successfully parsed values. A
    /// named destination must be new on this label or relationship type.
    pub fn stage(
        &self,
        stage: &mut Stage,
        new_key: Option<&str>,
        confirmed: bool,
    ) -> Result<GroupId, &'static str> {
        if self.parsed.is_empty() {
            return Err("No values read as dates.");
        }
        let key = match new_key {
            Some(name) if name.trim().is_empty() => return Err("Enter a new property name."),
            Some(name) if self.existing.contains(name.trim()) => {
                return Err("This property already exists. Choose a new property name.");
            }
            Some(name) => name.trim(),
            None => &self.source.property,
        };
        let changed: HashSet<_> = stage
            .changes()
            .filter_map(|change| match change {
                Change::SetProperty { target, key: k, .. }
                | Change::RemoveProperty { target, key: k }
                    if k == key || k == &self.source.property =>
                {
                    Some(*target)
                }
                Change::DeleteNode { id, .. } => Some(Target::Node(*id)),
                Change::DeleteRelationship { id } => Some(Target::Relationship(*id)),
                _ => None,
            })
            .collect();
        if !changed.is_empty() && self.parsed.iter().any(|(t, _)| changed.contains(t)) {
            return Err(
                "The stage already changes one of these fields or deletes its element. Review those changes first.",
            );
        }
        if self.requires_confirmation() && !confirmed {
            return Err("Confirm the number of changes before staging.");
        }
        let changes = self
            .parsed
            .iter()
            .map(|(target, date)| Change::SetProperty {
                target: *target,
                key: key.to_owned(),
                value: Value::Date(*date),
            });
        stage.push_group(changes).ok_or("No values read as dates.")
    }
}
