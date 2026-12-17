//! Fleet Query across (#81). Freeze the list of candidates on entry.
//! A changed discovery result can neither add a target nor switch its path.

pub(in crate::shell) mod export;

use std::collections::BTreeSet;
use std::time::Duration;

use super::{Shell, Tool, showing, table::checkmark};
use crate::icons::{Icon, icon};
use crate::shell::registry::{ActionEntry, ActionRegistry, ActionScope, MapsTo, RegistryError};
use crate::theme::ActiveTheme;
use crate::typography::{HEADING, MONO, SMALL};
use crate::ui::button::{Button, ButtonKind};
use crate::ui::code_editor::{CodeEditor, EditorEvent};
use crate::ui::interaction::focus_ring;
use crate::ui::popover::{Popover, popover_panel};
use crate::ui::switch::Switch;
use crate::ui::text_clipboard;
use crate::ui::text_input::TextInput;
use crate::ui::tooltip::Tooltip;
use crate::ui::virtual_list::{VirtualList, VirtualListState};
use crate::ui::virtual_table::{Column, VirtualTable};
use gpui::{
    AnyElement, App, Context, Entity, Subscription, Task, Toggled, actions, div, prelude::*, px,
};
use relatitor_core::fleet::{
    Row,
    across::{Across, Entry, Progress, Target, parameters},
    table::Table,
};
use relatitor_core::result::{Value, group_thousands, table::cell_text};
use relatitor_core::settings::Guardrails;

actions!(fleet, [RunAcross, StopAcross, GroupAcross]);

fn summary(run: &Across) -> String {
    let targets = run.stack().targets().len();
    let databases = if targets == 1 {
        "database"
    } else {
        "databases"
    };
    let counts = run.stack().totals();
    let shown = group_thousands(counts.shown);
    let rows = if (counts.shown as u64) < counts.total {
        format!(
            "{shown} of {} rows shown",
            super::table::number(Some(counts.total))
        )
    } else if counts.shown == 1 {
        "1 row".into()
    } else {
        format!("{shown} rows")
    };
    let mut parts = vec![
        format!(
            "Last run · {} of {targets} {databases} finished",
            targets - run.pending()
        ),
        rows,
        format!("{} succeeded", counts.succeeded),
    ];
    let errors = if counts.failed == 1 {
        "error"
    } else {
        "errors"
    };
    for (count, label) in [
        (counts.failed, errors),
        (counts.locked, "locked"),
        (counts.timed_out, "timed out"),
        (counts.stopped, "stopped"),
    ] {
        if count > 0 {
            parts.push(format!("{count} {label}"));
        }
    }
    parts.join(" · ")
}

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    use ActionScope::Fleet;
    r.register(ActionEntry::new::<RunAcross>(
        "fleet.run_across",
        "Run the fleet query",
        Fleet,
        MapsTo::Relate("relate query --read-only"),
    ))?;
    r.register(ActionEntry::new::<StopAcross>(
        "fleet.stop_across",
        "Stop the fleet query",
        Fleet,
        MapsTo::AppOnly,
    ))?;
    r.register(ActionEntry::new::<GroupAcross>(
        "fleet.group_across",
        "Group fleet results by database",
        Fleet,
        MapsTo::AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    export::on_actions(this, cx)
        .on_action(cx.listener(|s, _: &RunAcross, _, cx| s.run_across(cx)))
        .on_action(cx.listener(|s, _: &StopAcross, _, cx| s.stop_across(cx)))
        .on_action(cx.listener(|s, _: &GroupAcross, _, cx| s.group_across(cx)))
}

pub(super) struct QueryTab {
    rows: Vec<Row>,
    checked: BTreeSet<usize>,
    unavailable: BTreeSet<usize>,
    progress: Vec<Option<usize>>,
    pub editor: Entity<CodeEditor>,
    pub params: Entity<TextInput>,
    _subscription: Subscription,
    targets: VirtualListState,
    results: VirtualListState,
    pub grouped: bool,
    pub run: Option<Across>,
    error: Option<String>,
    /// Target index in the last run, independent of table grouping.
    detail: Option<usize>,
    /// Data rows keep their target and row indices across regrouping.
    selected: BTreeSet<Entry>,
    export_open: bool,
    include_paths: bool,
    poll: Option<Task<()>>,
}

impl QueryTab {
    pub fn new(table: &Table, cx: &mut Context<Shell>) -> Self {
        let mut rows = table.snapshot().rows.clone();
        let selected = table.selected();
        rows.sort_by_key(|row| !selected.contains(&row.path));
        let editor = cx.new(|cx| {
            CodeEditor::new(cx)
                .with_text("MATCH (n) RETURN count(n) AS nodes")
                .max_lines(6)
        });
        let params = cx.new(|cx| {
            TextInput::new(cx)
                .mono(true)
                .placeholder("JSON object")
                .text_value("{}")
        });
        let subscription = cx.subscribe(&editor, |shell, _, event: &EditorEvent, cx| {
            if matches!(event, EditorEvent::Run) {
                shell.run_across(cx);
            }
        });
        Self {
            targets: VirtualListState::fixed(rows.len(), px(46.)),
            progress: vec![None; rows.len()],
            checked: (0..selected.len()).collect(),
            unavailable: BTreeSet::new(),
            rows,
            editor,
            params,
            _subscription: subscription,
            grouped: false,
            run: None,
            results: VirtualListState::fixed(0, px(32.)),
            error: None,
            detail: None,
            selected: BTreeSet::new(),
            export_open: false,
            include_paths: false,
            poll: None,
        }
    }

    /// Keep the chosen paths and their order. A new writer observation
    /// should affect the next Run even if this editor stayed open.
    pub(super) fn refresh(&mut self, rows: &[Row]) {
        let latest: std::collections::BTreeMap<_, _> = rows.iter().map(|r| (&r.path, r)).collect();
        for (i, candidate) in self.rows.iter_mut().enumerate() {
            if let Some(row) = latest
                .get(&candidate.path)
                .filter(|r| r.same_store(candidate))
            {
                candidate.status = row.status.clone();
            } else {
                self.unavailable.insert(i);
                if self.checked.remove(&i) {
                    self.error = Some("A selected database changed or disappeared. Return to Fleet and select it again.".into());
                }
            }
        }
    }

    fn busy(&self) -> bool {
        self.run.as_ref().is_some_and(|run| run.pending() > 0)
    }

    fn sync(&mut self) {
        let count = self
            .run
            .as_ref()
            .map_or(0, |run| run.stack().len(self.grouped));
        self.results.set_count(count);
    }

    fn toggle(&mut self, index: usize, cx: &mut Context<Shell>) {
        if self.busy() || self.unavailable.contains(&index) {
            return;
        }
        if !self.checked.remove(&index) {
            self.checked.insert(index);
        }
        self.error = None;
        cx.notify();
    }

    fn target(&self, index: usize) -> Option<&Target> {
        let target = self.progress[index]?;
        Some(&self.run.as_ref()?.stack().targets()[target])
    }

    pub fn render(&self, limits: Guardrails, cx: &mut Context<Shell>) -> AnyElement {
        let theme = cx.theme().clone();
        let n = self.checked.len();
        let scope = cx.entity().downgrade();
        let targets = VirtualList::new("fleet-query-targets", &self.targets, move |i, win, cx| {
            let Some(shell) = scope.upgrade() else {
                return div().into_any_element();
            };
            let Some(tab) = shell.read(cx).across() else {
                return div().into_any_element();
            };
            let row = &tab.rows[i];
            let theme = cx.theme();
            let checked = tab.checked.contains(&i);
            let target = tab.target(i);
            let name = target.map_or_else(|| row.context_name(), |t| t.name().to_owned());
            let progress = target.map(|t| &t.progress);
            let unavailable = tab.unavailable.contains(&i);
            let label = if unavailable {
                "Unavailable · select again in Fleet".to_owned()
            } else {
                progress.map_or_else(|| row.status_name(), Progress::label)
            };
            let problem = unavailable || progress.is_some_and(Progress::problem);
            let enabled = !tab.busy() && !unavailable;
            let state = if checked {
                Toggled::True
            } else {
                Toggled::False
            };
            let detail = format!("{name} · {label}\n{}", row.path.display());
            let ring = focus_ring(theme);
            let item = div()
                .id(("fleet-query-target", i))
                .debug_selector(move || format!("fleet-query-target-{i}"))
                .role(gpui::Role::CheckBox)
                .aria_label(name.clone())
                .aria_toggled(state)
                .focus_visible(move |s| s.shadow(ring))
                .size_full()
                .flex()
                .gap(px(8.))
                .items_center()
                .px(px(8.))
                .border_b_1()
                .border_color(theme.line)
                .when(enabled, |d| d.cursor_pointer())
                .when(!enabled, |d| {
                    d.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
                })
                .child(checkmark(state, cx).flex_none())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .child(name.clone())
                                .debug_selector(move || format!("across-check-{i}-{name}")),
                        )
                        .child(
                            SMALL
                                .apply(div())
                                .truncate()
                                .text_color(if problem { theme.warn } else { theme.muted })
                                .child(label),
                        ),
                )
                .on_click(move |_, _, cx| {
                    shell.update(cx, |s, cx| {
                        if let Some(tab) = s.across_mut() {
                            tab.toggle(i, cx);
                        }
                    })
                });
            Tooltip::on_focus_and_hover(item, format!("across-check-{i}"), detail, 46., win, cx)
                .into_any_element()
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .flex_wrap()
            .child(
                Button::new("across-back", "Back")
                    .icon(Icon::ChevronLeft)
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.fleet.tool = None;
                        cx.notify();
                    })),
            )
            .child(HEADING.text("Query across"))
            .child(div().flex_1())
            .when_some(self.run.as_ref().filter(|_| !self.busy()), |d, run| {
                d.child(self.export_menu(run, cx))
            })
            .child(
                div().debug_selector(|| "across-group".into()).child(
                    Switch::new("across-group", self.grouped)
                        .label("Group by database")
                        .on_change(cx.listener(|s, _, _, cx| s.group_across(cx))),
                ),
            )
            .when(self.busy(), |d| {
                d.child(
                    div().debug_selector(|| "across-stop".into()).child(
                        Button::new("across-stop", "Stop")
                            .on_click(cx.listener(|s, _, _, cx| s.stop_across(cx))),
                    ),
                )
            })
            .child(
                div().debug_selector(|| "across-run".into()).child(
                    Button::new("across-run", format!("Run on {n}"))
                        .kind(ButtonKind::Primary)
                        .disabled(n == 0 || self.busy())
                        .on_click(cx.listener(|s, _, _, cx| s.run_across(cx))),
                ),
            );
        let summary = self.run.as_ref().map(summary);
        let rows = if limits.row_limit == 0 {
            "Show all rows".to_owned()
        } else {
            format!("Show first {} rows", limits.row_limit)
        };
        let info = format!(
            "Read-only snapshots · {} s per database · {rows} per database · Safe mode {}",
            limits.timeout().as_secs(),
            if limits.safe_mode { "on" } else { "off" }
        );
        div()
            .debug_selector(|| "fleet-targets".into())
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.))
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(12.))
                    .child(
                        div()
                            .w(px(234.))
                            .flex_none()
                            .h_full()
                            .overflow_hidden()
                            .rounded(px(5.))
                            .bg(theme.deep)
                            .border_1()
                            .border_color(theme.line)
                            .child(targets),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .gap(px(8.))
                            .child(SMALL.apply(div()).text_color(theme.muted).child(info))
                            .child(div().flex_none().child(self.editor.clone()))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .items_center()
                                    .child("Params · JSON")
                                    .child(div().flex_1().child(self.params.clone())),
                            )
                            .when_some(self.error.as_ref(), |d, e| {
                                d.child(div().text_color(theme.warn).child(e.clone()))
                            })
                            .when_some(summary, |d, msg| {
                                d.child(
                                    SMALL
                                        .apply(div())
                                        .flex_none()
                                        .text_color(theme.muted)
                                        .child(msg.clone())
                                        .debug_selector(move || msg.clone()),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .overflow_hidden()
                                    .bg(theme.deep)
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(theme.line)
                                    .child(self.table(cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn table(&self, cx: &mut Context<Shell>) -> AnyElement {
        let Some(run) = &self.run else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(cx.theme().muted)
                .child("Choose databases, then run one statement.")
                .into_any_element();
        };
        let stack = run.stack();
        let columns = stack
            .columns()
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let width = if i == 0 { 220. } else { 168. };
                Column::new(name.clone(), px(width))
            })
            .collect::<Vec<_>>();
        let scope = cx.entity().downgrade();
        let headings = scope.clone();
        VirtualTable::new(
            "across-results",
            &self.results,
            columns,
            move |row, col, window, cx| {
                if let Some(shell) = scope.upgrade() {
                    return Self::cell(&shell, row, col, window, cx);
                }
                div().into_any_element()
            },
        )
        .full_width_rows(move |row, window, cx| {
            Self::heading(&headings.upgrade()?, row, window, cx)
        })
        .into_any_element()
    }

    fn heading(
        shell: &Entity<Shell>,
        row: usize,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let tab = shell.read(cx).across()?;
        let stack = tab.run.as_ref()?.stack();
        let Entry::Group(i) = stack.entry(row, tab.grouped)? else {
            return None;
        };
        let target = &stack.targets()[i];
        let theme = cx.theme();
        let name = target.name().to_owned();
        let detail = format!("{name}\n{}", target.path.display());
        let problem = target.progress.problem();
        let status = target.progress.label();
        let expanded = !target.collapsed();
        let ring = focus_ring(theme);
        let source = div()
            .id(("across-heading", i))
            .role(gpui::Role::RowHeader)
            .aria_label(format!("{name} · {status}"))
            .focus_visible(move |s| s.shadow(ring))
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .flex_1()
            .when(
                matches!(target.progress, Progress::Done { shown: 1.., .. }),
                |d| {
                    let owner = shell.downgrade();
                    d.role(gpui::Role::Button)
                        .aria_expanded(expanded)
                        .cursor_pointer()
                        .child(
                            icon(if expanded {
                                Icon::ChevronDown
                            } else {
                                Icon::ChevronRight
                            })
                            .size(px(14.)),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if let Some(tab) = s.across_mut()
                                    && let Some(run) = &mut tab.run
                                {
                                    run.toggle_group(i);
                                    tab.sync();
                                    cx.notify();
                                }
                            });
                        })
                },
            )
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .max_w(px(360.))
                    .truncate()
                    .child(name.clone())
                    .debug_selector(move || format!("across-source-{row}-{name}")),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(if problem { theme.warn } else { theme.muted })
                    .child(status.clone())
                    .debug_selector(move || format!("across-outcome-{i}-{status}")),
            );
        let details = matches!(target.progress, Progress::Failed(_))
            .then(|| tab.failure_details(i, target, shell, cx));
        let heading = div()
            .debug_selector(move || format!("across-heading-{row}"))
            .size_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .bg(theme.raised)
            .border_b_1()
            .border_color(theme.line)
            .child(Tooltip::on_focus_and_hover(
                source,
                format!("across-source-{row}"),
                detail,
                24.,
                window,
                cx,
            ))
            .children(details);
        Some(heading.into_any_element())
    }

    fn failure_details(
        &self,
        index: usize,
        target: &Target,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> Popover {
        let open = self.detail == Some(index);
        let owner = shell.downgrade();
        let set_detail = move |detail, cx: &mut App| {
            let _ = owner.update(cx, |s, cx| {
                if let Some(tab) = s.across_mut() {
                    tab.detail = detail;
                    cx.notify();
                }
            });
        };
        let toggle = set_detail.clone();
        let mut popover = Popover::new(("across-failure", index), open)
            .trigger(
                Button::new(("across-details", index), "Details")
                    .aria_label(format!("Error details for {}", target.name()))
                    .icon(Icon::ChevronDown)
                    .on_click(move |_, _, cx| toggle((!open).then_some(index), cx)),
            )
            .on_dismiss(move |_, cx| set_detail(None, cx));
        if open && let Some(detail) = target.failure_detail() {
            popover = popover.content(
                popover_panel(cx.theme())
                    .w(px(360.))
                    .child(
                        div()
                            .id("across-error-message")
                            .debug_selector(move || format!("across-error-message-{index}"))
                            .whitespace_normal()
                            .max_h(px(240.))
                            .overflow_y_scroll()
                            .child(detail.clone()),
                    )
                    .child(
                        Button::new("across-copy-error", "Copy")
                            .aria_label(format!("Copy error for {}", target.name()))
                            .icon(Icon::Copy)
                            .on_click(move |_, _, cx| text_clipboard::write(detail.clone(), cx)),
                    ),
            );
        }
        popover
    }

    fn cell(
        shell: &Entity<Shell>,
        row: usize,
        col: usize,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> AnyElement {
        let Some(tab) = shell.read(cx).across() else {
            return div().into_any_element();
        };
        let Some(stack) = tab.run.as_ref().map(Across::stack) else {
            return div().into_any_element();
        };
        let Some(entry @ Entry::Row { target: i, .. }) = stack.entry(row, tab.grouped) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let target = &stack.targets()[i];
        let cell = MONO
            .apply(div())
            .id(("across-cell", row * stack.columns().len() + col))
            .debug_selector(move || format!("across-cell-{row}-{col}"));
        if col == 0 {
            let name = target.name().to_owned();
            let detail = format!("{name}\n{}", target.path.display());
            let ring = focus_ring(theme);
            let state = if tab.selected.contains(&entry) {
                Toggled::True
            } else {
                Toggled::False
            };
            let owner = shell.downgrade();
            let source = cell
                .role(gpui::Role::CheckBox)
                .aria_label(format!(
                    "Select result row {} from {name} for copying",
                    row + 1
                ))
                .aria_toggled(state)
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(checkmark(state, cx).flex_none())
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if let Some(tab) = s.across_mut() {
                            if !tab.selected.remove(&entry) {
                                tab.selected.insert(entry);
                            }
                            cx.notify();
                        }
                    });
                })
                .focus_visible(move |s| s.shadow(ring))
                .min_w_0()
                .text_color(theme.text)
                .child(
                    div()
                        .truncate()
                        .child(name.clone())
                        .debug_selector(move || format!("across-source-{row}-{name}")),
                );
            return Tooltip::on_focus_and_hover(
                source,
                format!("across-source-{row}"),
                detail,
                22.,
                window,
                cx,
            )
            .into_any_element();
        }
        let Some(value) = stack.cell(entry, col) else {
            return div().into_any_element();
        };
        let (text, colour) = if matches!(value, Value::Null) {
            ("null".into(), theme.muted)
        } else {
            (cell_text(value), theme.text)
        };
        cell.text_color(colour)
            .truncate()
            .tooltip(Tooltip::text(text.clone(), None))
            .child(text)
            .into_any_element()
    }
}

impl Shell {
    fn across(&self) -> Option<&QueryTab> {
        if let Some(Tool::QueryAcross(tab)) = &self.fleet.tool {
            Some(tab)
        } else {
            None
        }
    }
    fn across_mut(&mut self) -> Option<&mut QueryTab> {
        if let Some(Tool::QueryAcross(tab)) = &mut self.fleet.tool {
            Some(tab)
        } else {
            None
        }
    }

    fn run_across(&mut self, cx: &mut Context<Shell>) {
        if !showing(&self.route) {
            return;
        }
        let settings = self.fleet.sources.settings_path.clone();
        let limits = self.fleet.limits;
        let Some(tab) = self.across_mut() else {
            return;
        };
        if tab.busy() {
            return;
        }
        let selected: Vec<_> = tab.checked.iter().map(|&i| tab.rows[i].clone()).collect();
        let next = parameters(tab.params.read(cx).text()).and_then(|params| {
            Across::start(
                &selected,
                settings.as_deref(),
                tab.editor.read(cx).text(),
                params,
                limits,
            )
        });
        match next {
            Err(e) => tab.error = Some(e),
            Ok(run) => {
                tab.error = None;
                tab.progress.fill(None);
                for (index, &candidate) in tab.checked.iter().enumerate() {
                    tab.progress[candidate] = Some(index);
                }
                tab.detail = None;
                tab.selected.clear();
                tab.export_open = false;
                tab.include_paths = false;
                tab.run = Some(run);
                tab.sync();
                tab.results.scroll_to(0);
                tab.poll = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(Duration::from_millis(80))
                            .await;
                        let busy = this.update(cx, |shell, cx| {
                            let Some(tab) = shell.across_mut() else {
                                return false;
                            };
                            if let Some(run) = &mut tab.run
                                && run.poll()
                            {
                                tab.sync();
                                cx.notify();
                            }
                            tab.busy()
                        });
                        if !matches!(busy, Ok(true)) {
                            break;
                        }
                    }
                }));
            }
        }
        cx.notify();
    }

    fn stop_across(&mut self, cx: &mut Context<Shell>) {
        if let Some(tab) = self.across_mut()
            && let Some(run) = &mut tab.run
        {
            run.stop();
            tab.poll = None;
            tab.sync();
            cx.notify();
        }
    }

    fn group_across(&mut self, cx: &mut Context<Shell>) {
        if let Some(tab) = self.across_mut() {
            tab.grouped = !tab.grouped;
            tab.detail = None;
            tab.sync();
            cx.notify();
        }
    }
}
