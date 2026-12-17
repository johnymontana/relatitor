//! Read-only, user-initiated content comparisons. The schema comparison
//! supplies defaults. Changing a pair only rearranges in-memory results.

#[cfg(test)]
#[path = "tests/comparison_coverage.rs"]
mod comparison_coverage;
mod inputs;
#[cfg(test)]
mod tests;
mod view;

use super::{Shell, Tool};
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::ui::text_input::TextInput;
use crate::ui::virtual_list::VirtualListState;
use gpui::{App, Context, Entity, Task, actions, prelude::*, px};
use relatitor_core::fleet::{
    Row, compare,
    content::{self, Detail, Field, FieldSchema, Group, Mapping, Mode, Report},
};
use relatitor_core::session::{CancelToken, SessionError};
use std::sync::Arc;

actions!(
    fleet,
    [
        CompareContents,
        RetryComparison,
        RunComparison,
        StopComparison,
        ComparisonQueries
    ]
);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    r.register(ActionEntry::new::<CompareContents>(
        "fleet.compare_contents",
        "Choose fields to compare",
        Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<RetryComparison>(
        "fleet.retry_comparison",
        "Retry the first unavailable comparison schema",
        Fleet,
        MapsTo::Relate("db.schema.* · SHOW INDEXES · SHOW CONSTRAINTS · MATCH"),
    ))?;
    r.register(ActionEntry::new::<RunComparison>(
        "fleet.run_comparison",
        "Compare database contents",
        Fleet,
        MapsTo::Relate("relate query --read-only"),
    ))?;
    r.register(ActionEntry::new::<StopComparison>(
        "fleet.stop_comparison",
        "Stop comparing database contents",
        Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<ComparisonQueries>(
        "fleet.comparison_queries",
        "Show content comparison queries",
        Fleet,
        MapsTo::AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &CompareContents, _, cx| show(s, cx)))
        .on_action(cx.listener(|s, _: &RetryComparison, _, cx| retry(s, None, cx)))
        .on_action(cx.listener(|s, _: &RunComparison, _, cx| run(s, cx)))
        .on_action(cx.listener(|s, _: &StopComparison, _, cx| stop(s, cx)))
        .on_action(cx.listener(|s, _: &ComparisonQueries, _, cx| queries(s, cx)))
}

struct Fields {
    schema: FieldSchema,
    label: Entity<TextInput>,
    name: Entity<TextInput>,
    property: Entity<TextInput>,
    approved: Option<Mapping>,
}

impl Fields {
    fn new(column: &compare::Column, cx: &mut Context<Shell>) -> Result<Self, SessionError> {
        let labels = &column.readable_catalog()?.labels;
        let label = labels
            .iter()
            .find(|l| l.properties.iter().any(|p| p.name == "name"))
            .or_else(|| labels.first());
        let properties = label.map_or(&[][..], |l| l.properties.as_slice());
        let name = properties
            .iter()
            .find(|p| p.name == "name" && Field::Name.accepts(Mode::Names, p))
            .or_else(|| {
                properties
                    .iter()
                    .find(|p| Field::Name.accepts(Mode::Names, p))
            })
            .map_or("name", |p| p.name.as_str());
        let label = label.map_or("", |l| l.name.as_str());
        let fields = Self {
            schema: labels
                .iter()
                .map(|l| (l.name.clone(), l.properties.clone()))
                .collect(),
            label: cx.new(|cx| TextInput::new(cx).placeholder("Label").text_value(label)),
            name: cx.new(|cx| {
                TextInput::new(cx)
                    .placeholder("Name property")
                    .text_value(name)
            }),
            property: cx.new(|cx| TextInput::new(cx).placeholder("Property")),
            approved: None,
        };
        // Re-evaluate the row and the Compare button as each editor changes.
        for input in [&fields.label, &fields.name, &fields.property] {
            cx.observe(input, |_, _, cx| cx.notify()).detach();
        }
        Ok(fields)
    }

    fn read(&self, cx: &App) -> Mapping {
        let mut mapping = Mapping {
            label: self.label.read(cx).text().into(),
            name: self.name.read(cx).text().into(),
            property: self.property.read(cx).text().into(),
            unobserved: vec![],
        };
        if let Some(approved) = &self.approved
            && mapping.label == approved.label
            && mapping.name == approved.name
            && mapping.property == approved.property
        {
            mapping.unobserved.clone_from(&approved.unobserved);
        }
        mapping
    }
}

type Pair = (usize, usize);

#[derive(Default)]
struct Rows {
    pair: Pair,
    all: Vec<Detail>,
    shared: Vec<usize>,
    left: Vec<usize>,
    right: Vec<usize>,
}

impl Rows {
    fn new(report: &Report, pair: Pair) -> Self {
        let mut rows = Self {
            pair,
            all: report.details(pair.0, pair.1),
            ..Self::default()
        };
        for (i, row) in rows.all.iter().enumerate() {
            match row.group {
                Group::Shared => rows.shared.push(i),
                Group::LeftOnly => rows.left.push(i),
                Group::RightOnly => rows.right.push(i),
            }
        }
        rows
    }

    fn indices(&self, group: Option<Group>) -> Option<&[usize]> {
        match group? {
            Group::Shared => Some(&self.shared),
            Group::LeftOnly => Some(&self.left),
            Group::RightOnly => Some(&self.right),
        }
    }
}

pub(super) struct ContentTab {
    fields: Vec<Result<Fields, SessionError>>,
    choices: Option<(usize, Field)>,
    mode: Mode,
    report: Option<Arc<Report>>,
    rows: Rows,
    filter: Option<Group>,
    list: VirtualListState,
    show_queries: bool,
    error: Option<String>,
    cancel: Option<CancelToken>,
    task: Option<Task<()>>,
}

impl Drop for ContentTab {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }
}

fn current(s: &Shell) -> Option<&ContentTab> {
    let Tool::Compare(tab) = s.fleet.tool.as_ref()? else {
        return None;
    };
    tab.content.as_deref()
}

fn current_mut(s: &mut Shell) -> Option<&mut ContentTab> {
    let Tool::Compare(tab) = s.fleet.tool.as_mut()? else {
        return None;
    };
    tab.content.as_deref_mut()
}

pub(super) fn show(s: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(Tool::Compare(tab)) = &mut s.fleet.tool
        && !tab.comparison.busy()
        && tab.content.is_none()
    {
        tab.content = Some(Box::new(ContentTab {
            fields: tab
                .comparison
                .columns()
                .iter()
                .map(|c| Fields::new(c, cx))
                .collect(),
            mode: Mode::Names,
            choices: None,
            report: None,
            rows: Rows::default(),
            filter: None,
            list: VirtualListState::fixed(0, px(32.)),
            show_queries: false,
            error: None,
            cancel: None,
            task: None,
        }));
        cx.notify();
    }
}

fn retry(s: &mut Shell, index: Option<usize>, cx: &mut Context<Shell>) {
    let Some(Tool::Compare(parent)) = &mut s.fleet.tool else {
        return;
    };
    let Some(tab) = parent.content.as_deref_mut() else {
        return;
    };
    let Some(i) = index.or_else(|| tab.fields.iter().position(Result::is_err)) else {
        return;
    };
    if parent.comparison.busy() || tab.cancel.is_some() || tab.fields[i].is_ok() {
        return;
    }
    tab.setup(tab.mode, cx);
    if let Err(e) = parent.retry(i, s.fleet.sources.settings_path.as_deref(), cx)
        && let Some(tab) = parent.content.as_mut()
    {
        tab.error = Some(e);
    }
}

fn stop(s: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(tab) = current_mut(s)
        && let Some(cancel) = tab.cancel.take()
    {
        cancel.cancel();
        tab.task = None;
        tab.error = Some("Stopped.".into());
        cx.notify();
    }
}

fn queries(s: &mut Shell, cx: &mut Context<Shell>) {
    if let Some(tab) = current_mut(s)
        && tab.report.is_some()
    {
        tab.show_queries = !tab.show_queries;
        cx.notify();
    }
}

fn run(s: &mut Shell, cx: &mut Context<Shell>) {
    if !super::showing(&s.route) {
        return;
    }
    let Some(Tool::Compare(parent)) = &mut s.fleet.tool else {
        return;
    };
    let Some(tab) = parent.content.as_deref_mut() else {
        return;
    };
    if parent.comparison.busy()
        || tab.cancel.is_some()
        || tab.report.is_some()
        || !tab.can_compare(cx)
    {
        return;
    }
    let mut targets = parent.targets.clone();
    let latest = &s.fleet.table.snapshot().rows;
    for (target, fields) in targets.iter_mut().zip(&tab.fields) {
        if fields.is_err() {
            continue;
        }
        // Only a successful explicit retry can supply a mapping for an
        // originally locked row. Its worker checks the actual lease again.
        if target.status == super::Status::WriterActive {
            target.status = super::Status::Unknown;
        } else if let Some(row) = latest.iter().find(|r| r.path == target.path) {
            target.status = row.status.clone();
        }
    }
    let settings = s.fleet.sources.settings_path.clone();
    let mappings = tab
        .fields
        .iter()
        .map(|f| {
            f.as_ref()
                .map(|fields| fields.read(cx))
                .map_err(Clone::clone)
        })
        .collect();
    let mode = tab.mode;
    tab.choices = None;
    let cancel = CancelToken::new();
    tab.cancel = Some(cancel.clone());
    tab.error = None;
    let work = cx.background_spawn(async move {
        let report = content::compare(&targets, mappings, mode, settings.as_deref(), &cancel)?;
        let mut readable = report
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| c.facts.is_ok())
            .map(|(i, _)| i);
        let pair = match (readable.next(), readable.next()) {
            (Some(i), Some(j)) => (i, j),
            _ => (0, 1),
        };
        let rows = Rows::new(&report, pair);
        Ok::<_, String>((report, rows))
    });
    tab.task = Some(cx.spawn(async move |this, cx| {
        let result = work.await;
        let _ = this.update(cx, |s, cx| {
            if let Some(tab) = current_mut(s) {
                tab.cancel = None;
                match result {
                    Ok((mut report, rows)) => {
                        // Keep the edited fields on schema drift. A store with
                        // no readable schema needs Retry before another run.
                        for (fields, column) in tab.fields.iter_mut().zip(&mut report.columns) {
                            if let (Ok(fields), Some(schema)) = (&mut *fields, column.schema.take())
                            {
                                fields.schema = schema;
                                fields.approved = None;
                            } else if let Err(error) = &column.facts {
                                *fields = Err(error.clone());
                            }
                        }
                        tab.report = Some(Arc::new(report));
                        tab.rows = rows;
                        tab.filter(None);
                    }
                    Err(e) => tab.error = Some(e),
                }
                cx.notify();
            }
        });
    }));
    cx.notify();
}

impl ContentTab {
    pub(super) fn locked(&self, i: usize) -> bool {
        matches!(self.fields[i], Err(SessionError::Locked { .. }))
    }

    fn enough_readers(&self) -> bool {
        self.fields.iter().flatten().count() >= 2
    }

    fn can_compare(&self, cx: &App) -> bool {
        self.enough_readers()
            && self
                .fields
                .iter()
                .flatten()
                .all(|fields| fields.read(cx).check(self.mode, &fields.schema).is_ok())
    }

    pub(super) fn retried(&mut self, i: usize, column: &compare::Column, cx: &mut Context<Shell>) {
        self.fields[i] = Fields::new(column, cx);
    }

    fn setup(&mut self, mode: Mode, cx: &mut Context<Shell>) {
        if self.cancel.is_some() {
            return;
        }
        if mode != self.mode {
            for fields in self.fields.iter_mut().flatten() {
                fields.approved = None;
            }
        }
        self.choices = None;
        self.mode = mode;
        self.error = None;
        self.task = None;
        self.report = None;
        self.rows = Rows::default();
        self.show_queries = false;
        cx.notify();
    }

    fn filter(&mut self, group: Option<Group>) {
        self.filter = group;
        let count = self.count(group);
        self.list.set_count(count);
        if count > 0 {
            self.list.scroll_to(0);
        }
    }

    fn count(&self, group: Option<Group>) -> usize {
        self.rows
            .indices(group)
            .map_or(self.rows.all.len(), |r| r.len())
    }

    fn select(&mut self, pair: Pair, cx: &mut Context<Shell>) {
        let Some(report) = self.report.clone() else {
            return;
        };
        let work = cx.background_spawn(async move { Rows::new(&report, pair) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let rows = work.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(tab) = current_mut(s) {
                    tab.rows = rows;
                    tab.filter(None);
                    cx.notify();
                }
            });
        }));
    }
}
