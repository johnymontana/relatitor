//! The first fully read column is the reference. A checkpoint-only
//! column remains visible and carries its own reason in the header.

use std::path::Path;
use std::time::Duration;

use super::{Shell, Tool, content};
use crate::icons::Icon;
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, SMALL};
use crate::ui::button::Button;
use crate::ui::pill::{Pill, PillTone};
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_list::VirtualListState;
use crate::ui::virtual_table::{Column, VirtualTable};
use gpui::{AnyElement, App, Context, Task, div, prelude::*, px};
use relatitor_core::fleet::Row;
use relatitor_core::fleet::compare::{Comparison, Filter, Section, State};
use relatitor_core::session::SessionError;
use relatitor_core::shell::{DatabaseId, OpenDatabase};

pub(super) use relatitor_core::fleet::context::source_label as identity;

gpui::actions!(fleet, [SwitchToWriter]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<SwitchToWriter>(
        "fleet.switch_to_writer",
        "Switch to the first database being edited in this comparison",
        ActionScope::Fleet,
        MapsTo::AppOnly,
    ))
}

impl Shell {
    pub(super) fn switch_to_writer(
        &mut self,
        requested: Option<(usize, DatabaseId)>,
        cx: &mut Context<Self>,
    ) {
        let Some(Tool::Compare(tab)) = &self.fleet.tool else {
            return;
        };
        let Some((i, id)) = requested
            .or_else(|| (0..tab.targets.len()).find_map(|i| Some((i, tab.writer(i, self)?.id()))))
        else {
            return;
        };
        let Some(target) = tab.targets.get(i).cloned() else {
            return;
        };
        let settings = self.fleet.sources.settings_path.clone();
        // A replacement may still be inside the watcher's debounce interval.
        // Check the selected file off the UI thread, then recheck the editor.
        let check = cx.background_spawn(async move { target.refreshed(settings) });
        cx.spawn(async move |this, cx| {
            let current = check.await;
            let _ = this.update(cx, |shell, cx| {
                if super::showing(&shell.route)
                    && let Some(Tool::Compare(tab)) = &shell.fleet.tool
                    && let Ok(row) = current
                    && tab
                        .targets
                        .get(i)
                        .is_some_and(|target| row.same_store(target))
                    && tab.writer(i, shell).is_some_and(|db| db.id() == id)
                    && row.status == super::Status::WriterActive
                {
                    shell.activate_database(id, cx);
                }
            });
        })
        .detach();
    }
}

pub(super) fn writer_controls(i: usize, db: &OpenDatabase, cx: &mut Context<Shell>) -> gpui::Div {
    let id = db.id();
    let name = identity(i, &db.database().name);
    let status = format!("Editing in this window · {name}");
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .id(("compare-owner", i))
                .role(gpui::Role::Status)
                .aria_label(status)
                .child(
                    Pill::new(("compare-editing", i), "Editing in this window")
                        .tone(PillTone::Warning)
                        .icon(Icon::Edit),
                ),
        )
        .child(
            div()
                .debug_selector(move || format!("compare-switch-{i}"))
                .child(
                    Button::new(("compare-switch", i), "Switch to database")
                        .aria_label(format!("Switch to database {name}"))
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.switch_to_writer(Some((i, id)), cx);
                        })),
                ),
        )
}

pub(super) struct CompareTab {
    pub comparison: Comparison,
    pub targets: Vec<Row>,
    pub content: Option<Box<content::ContentTab>>,
    pub filter: Filter,
    visible: Vec<usize>,
    list: VirtualListState,
    _poll: Task<()>,
}

impl CompareTab {
    pub fn new(
        rows: &[Row],
        settings: Option<&Path>,
        cx: &mut Context<Shell>,
    ) -> Result<Self, String> {
        let comparison = Comparison::start(rows, settings)?;
        let mut tab = Self {
            comparison,
            targets: rows.to_vec(),
            content: None,
            filter: Filter::default(),
            visible: Vec::new(),
            list: VirtualListState::fixed(0, px(44.)),
            _poll: Self::poll_schemas(None, cx),
        };
        tab.refilter();
        Ok(tab)
    }

    pub(super) fn retry(
        &mut self,
        i: usize,
        settings: Option<&Path>,
        cx: &mut Context<Shell>,
    ) -> Result<(), String> {
        self.comparison.retry(i, &self.targets[i], settings)?;
        self._poll = Self::poll_schemas(Some(i), cx);
        Ok(())
    }

    fn poll_schemas(retry: Option<usize>, cx: &mut Context<Shell>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let busy = this.update(cx, |shell, cx| {
                    let Some(Tool::Compare(tab)) = &mut shell.fleet.tool else {
                        return false;
                    };
                    if tab.comparison.poll() {
                        tab.refilter();
                        if let Some(i) = retry
                            && !tab.comparison.busy()
                            && let Some(content) = &mut tab.content
                        {
                            content.retried(i, &tab.comparison.columns()[i], cx);
                        }
                        cx.notify();
                    }
                    tab.comparison.busy()
                });
                if !matches!(busy, Ok(true)) {
                    break;
                }
            }
        })
    }

    fn refilter(&mut self) {
        self.visible = self
            .comparison
            .rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| self.filter.includes(row))
            .map(|(i, _)| i)
            .collect();
        self.list.set_count(self.visible.len());
    }

    fn writer<'a>(&self, i: usize, shell: &'a Shell) -> Option<&'a OpenDatabase> {
        let locked = match &self.content {
            Some(content) => content.locked(i),
            None => self.comparison.columns()[i].state.locked(),
        };
        if !locked {
            return None;
        }
        let latest = &shell.fleet.table.snapshot().rows;
        let row = latest.iter().find(|row| row.same_store(&self.targets[i]))?;
        let mut owners = shell.workspace().iter().filter(|db| {
            db.session()
                .is_some_and(|session| row.matches_writer(session))
        });
        let owner = owners.next()?;
        owners.next().is_none().then_some(owner)
    }

    pub fn render(&self, shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
        let writers: Vec<_> = (0..self.targets.len())
            .map(|i| self.writer(i, shell))
            .collect();
        if let Some(contents) = &self.content {
            return contents.render(&self.targets, &writers, self.comparison.busy(), cx);
        }
        let theme = cx.theme().clone();
        let columns = self.comparison.columns();
        let reference = self.comparison.reference();
        let count = self
            .comparison
            .rows()
            .iter()
            .filter(|r| r.differs())
            .count();
        let mut headers =
            vec![Column::new("Schema", px(226.)).subtitle(format!("{count} differences"))];
        for (i, column) in columns.iter().enumerate() {
            let mut state = column.state.word().to_owned();
            if reference == Some(i) {
                state.push_str(" · Reference");
            } else if !column.state.ready() {
                state.push_str(" · Checkpoint only");
            }
            headers.push(
                Column::new(identity(i, &self.targets[i].context_name()), px(238.))
                    .filename(column.path.display().to_string())
                    .subtitle(state),
            );
        }
        let this = cx.entity().downgrade();
        let table = VirtualTable::new(
            "fleet-comparison",
            &self.list,
            headers,
            move |row, col, _, cx| {
                if let Some(shell) = this.upgrade()
                    && let Some(Tool::Compare(tab)) = &shell.read(cx).fleet.tool
                {
                    return tab.cell(row, col, cx);
                }
                div().into_any_element()
            },
        );
        let status = if self.comparison.busy() {
            "Reading schemas in read-only snapshots…".to_owned()
        } else if columns.iter().filter(|c| c.state.ready()).count() < 2 {
            "At least two readable schemas are needed to identify differences.".to_owned()
        } else if count == 0 {
            "No differences between readable schemas.".to_owned()
        } else {
            format!("{count} rows differ from the reference database.")
        };
        div()
            .debug_selector(|| "fleet-targets".into())
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div().debug_selector(|| "compare-back".into()).child(
                            Button::new("compare-back", "Back")
                                .icon(Icon::ChevronLeft)
                                .on_click(cx.listener(|shell, _, _, cx| {
                                    shell.fleet.tool = None;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(HEADING.text(format!("Compare schemas · {}", columns.len())))
                    .child(
                        div().debug_selector(|| "compare-content".into()).child(
                            Button::new("compare-content", "Contents")
                                .disabled(self.comparison.busy())
                                .on_click(cx.listener(|s, _, _, cx| content::show(s, cx))),
                        ),
                    )
                    .child(div().flex_1())
                    .child(self.pill("compare-differences", "Only differences", None, cx))
                    .child(self.pill("compare-labels", "Only labels", Some(Section::Labels), cx))
                    .child(self.pill(
                        "compare-catalog",
                        "Only catalog",
                        Some(Section::Catalog),
                        cx,
                    ))
                    .when(self.comparison.busy(), |d| {
                        d.child(Button::new("compare-stop", "Stop").on_click(cx.listener(
                            |shell, _, _, cx| {
                                if let Some(Tool::Compare(tab)) = &mut shell.fleet.tool {
                                    tab.comparison.stop();
                                    cx.notify();
                                }
                            },
                        )))
                    }),
            )
            .child(SMALL.apply(div()).text_color(theme.muted).child(status))
            .children(columns.iter().enumerate().filter_map(|(i, col)| {
                let reason = match &col.state {
                    State::Failed(SessionError::Locked { .. }) => {
                        "Writer active at last check".into()
                    }
                    State::Failed(SessionError::Cancelled) => "Stopped".into(),
                    State::Failed(error) => error.to_string(),
                    _ => return None,
                };
                Some(
                    SMALL
                        .apply(div())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(8.))
                        .text_color(theme.warn)
                        .debug_selector(move || format!("compare-problem-{i}"))
                        .child(format!(
                            "{} · {reason}. Excluded from differences.",
                            identity(i, &col.name)
                        ))
                        .when_some(writers[i], |d, writer| {
                            d.child(writer_controls(i, writer, cx))
                        }),
                )
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .rounded(px(5.))
                    .bg(theme.deep)
                    .border_1()
                    .border_color(theme.line)
                    .child(table),
            )
            .when(self.visible.is_empty() && !self.comparison.busy(), |d| {
                d.child(SMALL.text("No matching rows."))
            })
            .into_any_element()
    }

    fn pill(
        &self,
        id: &'static str,
        title: &'static str,
        section: Option<Section>,
        cx: &mut Context<Shell>,
    ) -> AnyElement {
        let selected = section.map_or(self.filter.differences, |s| self.filter.section == s);
        div()
            .debug_selector(move || id.into())
            .child(
                Pill::new(id, title)
                    .tone(if selected {
                        PillTone::Accent
                    } else {
                        PillTone::Neutral
                    })
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        if let Some(Tool::Compare(tab)) = &mut shell.fleet.tool {
                            match section {
                                None => tab.filter.differences = !tab.filter.differences,
                                Some(section) => {
                                    tab.filter.section =
                                        if selected { Section::All } else { section }
                                }
                            }
                            tab.refilter();
                            if !tab.visible.is_empty() {
                                tab.list.scroll_to(0);
                            }
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    fn cell(&self, row: usize, col: usize, cx: &App) -> AnyElement {
        let Some(&index) = self.visible.get(row) else {
            return div().into_any_element();
        };
        let record = &self.comparison.rows()[index];
        let theme = cx.theme();
        let cell = div()
            .id((
                "comparison-cell",
                row * (self.comparison.columns().len() + 1) + col,
            ))
            .debug_selector(move || format!("comparison-cell-{row}-{col}"))
            .flex()
            .flex_col()
            .min_w_0();
        if col == 0 {
            let title = record.metric.title();
            return cell
                .tooltip(Tooltip::text(title.clone(), None))
                .child(div().truncate().child(title))
                .into_any_element();
        }
        let fact = &record.cells[col - 1];
        let column = &self.comparison.columns()[col - 1];
        let detail = format!(
            "{} · {} · {}",
            column.path.display(),
            record.metric.title(),
            fact.value
        );
        cell.tooltip(Tooltip::text(detail, None))
            .when(!column.state.ready(), |d| d.text_color(theme.muted))
            .child(div().truncate().child(fact.value.clone()))
            .when_some(fact.difference, |d, mark| {
                d.child(
                    SMALL
                        .apply(div())
                        .text_color(theme.warn)
                        .debug_selector(move || format!("compare-mark-{index}-{col}"))
                        .child(mark.word()),
                )
            })
            .into_any_element()
    }
}
