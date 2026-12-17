//! Additional local text fields belong to the displayed search and one row.
use super::setup::mapping::name;
use super::*;
use crate::ui::{
    popover::{Popover, popover_panel},
    switch::Switch,
};
use relatitor_core::{
    fleet::{context_search::MAX_TEXT_READS, evidence::Field},
    search::FALLBACK_HITS,
};

actions!(fleet, [SearchFields]);

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<SearchFields>(
        "fleet.search_fields",
        "Search selected fields locally",
        ActionScope::Fleet,
        MapsTo::Relate("relate query --read-only"),
    ))
}

pub(super) struct Picker {
    pub(super) db: usize,
    filter: Entity<TextInput>,
    selected: Vec<Field>,
    _input: Subscription,
}

impl Investigation {
    pub(super) fn field_picker(
        &self,
        i: usize,
        db: &Database,
        report: &Report,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> Div {
        let picker = self.fields.as_ref().filter(|p| p.db == i);
        let disabled = self.busy()
            || self.unavailable.contains_key(&i)
            || self.text != self.query.read(cx).text();
        let weak = shell.downgrade();
        let mut popover = Popover::new(("fleet-omitted", i), picker.is_some())
            .trigger(view::control(
                shell,
                format!("fleet-fields-{i}"),
                format!("Text not covered · {}…", report.omitted.len()),
                disabled,
                move |s, cx| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        let filter = cx.new(|cx| {
                            TextInput::new(cx).placeholder("Filter by label or property")
                        });
                        let input = cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify());
                        tab.fields = Some(Picker {
                            db: i,
                            filter,
                            selected: Vec::new(),
                            _input: input,
                        });
                    }
                },
            ))
            .on_dismiss(move |_, cx| {
                weak.update(cx, |s, cx| {
                    if let Some(tab) = s.fleet.investigation_mut() {
                        tab.fields = None;
                        cx.notify();
                    }
                })
                .ok();
            });
        if let Some(picker) = picker {
            let needle = picker.filter.read(cx).text().trim().to_lowercase();
            let total = picker.selected.len();
            let mut choices = column()
                .id("fleet-field-options")
                .max_h(px(200.))
                .overflow_y_scroll();
            let mut empty = true;
            for (index, field) in report.omitted.iter().enumerate() {
                let label = name(field);
                if !label.to_lowercase().contains(&needle) {
                    continue;
                }
                empty = false;
                let checked = picker.selected.contains(field);
                let weak = shell.downgrade();
                let field = field.clone();
                choices = choices.child(
                    Switch::new(("fleet-field", index), checked)
                        .label(label)
                        .disabled(!checked && total >= MAX_TEXT_READS)
                        .on_change(move |on, _, cx| {
                            weak.update(cx, |s, cx| {
                                let Some(p) = s
                                    .fleet
                                    .investigation_mut()
                                    .and_then(|t| t.fields.as_mut())
                                    .filter(|p| p.db == i)
                                else {
                                    return;
                                };
                                if *on {
                                    p.selected.push(field.clone());
                                } else {
                                    p.selected.retain(|item| item != &field);
                                }
                                cx.notify();
                            })
                            .ok();
                        }),
                );
            }
            popover = popover.content(
                popover_panel(cx.theme()).w(px(344.))
                    .debug_selector(|| "fleet-fields-panel".into())
                    .child(HEADING.apply(div()).truncate().child(db.row.context_name()))
                    .child(SMALL.text(format!(
                        "Local only · {total} of {MAX_TEXT_READS} selected · up to {FALLBACK_HITS} hits per field"
                    )))
                    .child(picker.filter.clone())
                    .child(choices.when(empty, |d| d.child("No fields match this filter.")))
                    .child(view::control(
                        shell,
                        "fleet-fields-submit",
                        "Search selected fields",
                        total == 0 || disabled,
                        Shell::search_selected_fields,
                    ))
            );
        }
        let mut preview = report
            .omitted
            .iter()
            .take(4)
            .map(name)
            .collect::<Vec<_>>()
            .join(", ");
        if report.omitted.len() > 4 {
            preview.push_str("…");
        }
        row().child(popover).child(SMALL.text(preview))
    }
}

impl Shell {
    pub(super) fn search_selected_fields(&mut self, cx: &mut Context<Shell>) {
        self.fleet.check_investigation_selection(false);
        let Some(tab) = self.fleet.investigation_mut() else {
            return;
        };
        if tab.busy()
            || tab.stale
            || !matches!(tab.page, Page::Results)
            || tab.text != tab.query.read(cx).text()
        {
            return;
        }
        let Some(picker) = tab.fields.take() else {
            return;
        };
        let Some(run) = &mut tab.run else { return };
        let db = picker.db;
        let settings = self.persist.store.as_ref().map(|store| store.store_path());
        match run.search_fields(db, picker.selected, settings.as_deref()) {
            Ok(()) => {
                tab.notice = None;
                tab.poll_results(Some(db), cx);
            }
            Err(error) => tab.notice = Some(error),
        }
        cx.notify();
    }
}
