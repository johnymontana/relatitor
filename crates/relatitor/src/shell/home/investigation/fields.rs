//! Additional local text fields belong to the displayed search and one row.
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

impl Picker {
    fn new(db: usize, cx: &mut Context<Shell>) -> Self {
        let filter = cx.new(|cx| TextInput::new(cx).placeholder("Filter by label or property"));
        let input = cx.subscribe(&filter, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            db,
            filter,
            selected: vec![],
            _input: input,
        }
    }

    fn choices(
        &self,
        report: &Report,
        shell: &Entity<Shell>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let needle = self.filter.read(cx).text().trim().to_lowercase();
        let total = self.selected.len();
        let mut choices = column()
            .id("fleet-field-options")
            .max_h(px(200.))
            .overflow_y_scroll();
        let mut empty = true;
        for (index, field) in report.omitted.iter().enumerate() {
            let label = field.qualified_name();
            if !label.to_lowercase().contains(&needle) {
                continue;
            }
            empty = false;
            let checked = self.selected.contains(field);
            let weak = shell.downgrade();
            let field = field.clone();
            let id = self.filter.entity_id();
            let i = self.db;
            choices = choices.child(
                Switch::new(("fleet-field", index), checked)
                    .label(label)
                    .disabled(!checked && total >= MAX_TEXT_READS)
                    .on_change(move |on, _, cx| {
                        weak.update(cx, |s, cx| {
                            if let Some(tab) = s.fleet.investigation_mut() {
                                tab.select_field(i, id, &field, *on);
                            }
                            cx.notify();
                        })
                        .ok();
                    }),
            );
        }
        choices.when(empty, |d| d.child("No fields match this filter."))
    }
}

impl Investigation {
    pub(super) fn select_field(&mut self, db: usize, id: gpui::EntityId, field: &Field, on: bool) {
        let Some(p) = self
            .fields
            .as_mut()
            .filter(|p| p.db == db && p.filter.entity_id() == id)
        else {
            return;
        };
        if !on {
            p.selected.retain(|item| item != field);
        } else if p.selected.len() < MAX_TEXT_READS && !p.selected.contains(field) {
            p.selected.push(field.clone());
        }
    }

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
        let results_id = self.results_id.clone();
        let picker_id = picker.map(|p| p.filter.entity_id());
        let mut popover = Popover::new(("fleet-omitted", i), picker.is_some())
            .trigger(view::control(
                shell,
                format!("fleet-fields-{i}"),
                format!("Text not covered · {}…", report.omitted.len()),
                disabled,
                move |s, cx| {
                    if let Some(tab) = s.fleet.investigation_mut()
                        && tab.database_at(&results_id, i).is_some()
                        && !tab.busy()
                        && !tab.unavailable.contains_key(&i)
                    {
                        tab.fields = Some(Picker::new(i, cx));
                    }
                },
            ))
            .on_dismiss(move |_, cx| {
                weak.update(cx, |s, cx| {
                    if let Some(tab) = s.fleet.investigation_mut()
                        && tab
                            .fields
                            .as_ref()
                            .is_some_and(|p| p.db == i && Some(p.filter.entity_id()) == picker_id)
                    {
                        tab.fields = None;
                        cx.notify();
                    }
                })
                .ok();
            });
        if let Some(picker) = picker {
            let total = picker.selected.len();
            popover = popover.content(
                popover_panel(cx.theme()).w(px(344.))
                    .debug_selector(|| "fleet-fields-panel".into())
                    .child(HEADING.apply(div()).truncate().child(db.row.context_name()))
                    .child(SMALL.text(format!(
                        "Local only · {total} of {MAX_TEXT_READS} selected · up to {FALLBACK_HITS} hits per field"
                    )))
                    .child(picker.filter.clone())
                    .child(picker.choices(report,shell,cx))
                    .child(view::control(
                        shell,
                        "fleet-fields-submit",
                        "Search selected fields",
                        total == 0 || disabled,
                        move |s,cx| {
                            if s.fleet.investigation().and_then(|t|t.fields.as_ref()).is_some_and(|p|p.db==i && Some(p.filter.entity_id())==picker_id){
                                s.search_selected_fields(cx);
                            }
                        },
                    ))
            );
        }
        let mut preview = report
            .omitted
            .iter()
            .take(4)
            .map(Field::qualified_name)
            .collect::<Vec<_>>()
            .join(", ");
        if report.omitted.len() > 4 {
            preview.push('…');
        }
        row().child(popover).child(SMALL.text(preview))
    }
}

impl Shell {
    pub(super) fn search_selected_fields(&mut self, cx: &mut Context<Shell>) {
        self.fleet.check_investigation_selection(false, cx);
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
