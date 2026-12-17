//! Editable field choices from this row's loaded schema. Only Compare reads a snapshot.

use super::{ContentTab, Field, Fields, Mode, Shell, current_mut};
use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::SMALL;
use crate::ui::{
    button::Button,
    popover::{Popover, popover_panel},
};
use gpui::{Context, Div, Focusable, div, prelude::*, px};
use relatitor_core::{catalog::base_types, fleet::content::FieldIssue};

impl ContentTab {
    pub(super) fn editors(
        &self,
        i: usize,
        fields: &Fields,
        row: Div,
        cx: &mut Context<Shell>,
    ) -> Div {
        let row = row
            .child(self.editor(i, fields, Field::Label, cx))
            .child(self.editor(i, fields, Field::Name, cx))
            .when(self.mode.needs_property(), |row| {
                row.child(self.editor(i, fields, Field::Property, cx))
            });
        let mut mapping = fields.read(cx);
        let undo = !mapping.unobserved.is_empty();
        let message = match mapping.check(self.mode, &fields.schema) {
            Err(issue) => {
                let message = issue.message();
                if let FieldIssue::Unobserved { keys, .. } = issue {
                    mapping.unobserved = keys;
                }
                message
            }
            Ok(()) if undo => format!("Using unobserved keys · {}", mapping.unobserved.join(", ")),
            Ok(()) => return row,
        };
        let letter = char::from(b'A' + i as u8);
        let message = format!("{letter} · {message}");
        let notice = SMALL
            .apply(div().id(("content-warning", i)))
            .debug_selector(move || format!("content-warning-{i}"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .text_color(cx.theme().warn)
            .child(
                div()
                    .id("notice")
                    .role(gpui::Role::Status)
                    .aria_label(message.clone())
                    .child(message),
            )
            .when(!mapping.unobserved.is_empty(), |row| {
                let label = if undo { "Undo override" } else { "Use anyway" };
                row.child(
                    div()
                        .debug_selector(move || format!("content-override-{i}"))
                        .child(
                            Button::new(("content-override", i), label)
                                .aria_label(format!(
                                    "{label} · {letter} · {}.{}",
                                    mapping.label,
                                    mapping.unobserved.join(", ")
                                ))
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    if let Some(tab) = current_mut(shell)
                                        && let Ok(fields) = &mut tab.fields[i]
                                    {
                                        fields.approved = (!undo).then(|| mapping.clone());
                                        cx.notify();
                                    }
                                })),
                        ),
                )
            });
        div().child(row).child(notice)
    }

    fn editor(&self, i: usize, fields: &Fields, role: Field, cx: &mut Context<Shell>) -> Div {
        let (key, input, title) = match role {
            Field::Label => ("label", &fields.label, "Labels"),
            Field::Name => ("name", &fields.name, "Name properties"),
            Field::Property if self.mode == Mode::Vectors => {
                ("property", &fields.property, "Vector properties")
            }
            Field::Property => ("property", &fields.property, "Properties"),
        };
        let open = self.choices == Some((i, role));
        let choices = Button::icon_only(
            (key, i),
            Icon::ChevronDown,
            format!("{title} · {}", char::from(b'A' + i as u8)),
        )
        .on_click(cx.listener(move |s, _, _, cx| {
            if let Some(tab) = current_mut(s) {
                tab.choices = (!open).then_some((i, role));
                cx.notify();
            }
        }));
        let owner = cx.entity().downgrade();
        let popover = Popover::new(format!("content-choices-{key}-{i}"), open)
            .trigger(choices)
            .on_dismiss(move |_, cx| {
                let _ = owner.update(cx, |s, cx| {
                    if let Some(tab) = current_mut(s) {
                        tab.choices = None;
                        cx.notify();
                    }
                });
            });
        let popover = if open {
            let label = fields.label.read(cx).text();
            let options: Vec<_> = match role {
                Field::Label => fields.schema.keys().map(|k| (k, k.clone())).collect(),
                _ => fields
                    .schema
                    .get(label)
                    .into_iter()
                    .flatten()
                    .filter(|p| role.accepts(self.mode, p))
                    .map(|p| {
                        (
                            &p.name,
                            format!("{} · {}", p.name, base_types(&p.types).join(", ")),
                        )
                    })
                    .collect(),
            };
            let panel = popover_panel(cx.theme()).w(px(340.)).child(
                div()
                    .id("content-options")
                    .max_h(px(240.))
                    .overflow_y_scroll()
                    .when(options.is_empty(), |d| {
                        d.child(SMALL.text("No matching fields observed."))
                    })
                    .children(options.into_iter().enumerate().map(|(j, (name, text))| {
                        let name = name.clone();
                        let input = input.clone();
                        Button::new(("content-option", j), text).on_click(cx.listener(
                            move |s, _, window, cx| {
                                if let Some(tab) = current_mut(s) {
                                    tab.choices = None;
                                    input.update(cx, |v, cx| v.set_text(&name, cx));
                                    window.focus(&input.focus_handle(cx), cx);
                                    cx.notify();
                                }
                            },
                        ))
                    })),
            );
            popover.content(panel)
        } else {
            popover
        };
        div()
            .debug_selector(move || format!("content-{key}-{i}"))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(input.clone()))
            .child(popover)
    }
}
