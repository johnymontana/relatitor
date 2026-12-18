//! Review one completed Fleet run before sharing it (#675).

use super::*;
use crate::shell::{
    StatusMessage,
    export::{ExportFormat, save},
};
use crate::ui::pill::PillTone;

actions!(fleet, [ReviewAcrossExport]);

#[derive(Default)]
pub(super) struct ExportReview {
    include_paths: bool,
}

pub(in crate::shell) fn register_actions(r: &mut ActionRegistry) -> Result<(), RegistryError> {
    r.register(ActionEntry::new::<ReviewAcrossExport>(
        "fleet.export_across",
        "Review Query across results for copy or export",
        ActionScope::Fleet,
        MapsTo::AppOnly,
    ))
}

pub(super) fn on_actions<E: InteractiveElement>(this: E, cx: &mut Context<Shell>) -> E {
    this.on_action(cx.listener(|s, _: &ReviewAcrossExport, _, cx| s.review_across_export(true, cx)))
}

impl QueryTab {
    pub(super) fn export_menu(&self, run: &Across, cx: &mut Context<Shell>) -> Popover {
        let open = self.export_review.is_some();
        let owner = cx.entity().downgrade();
        let popover = Popover::new("across-export-menu", open)
            .trigger(
                div().debug_selector(|| "across-export".into()).child(
                    Button::new("across-export", "Copy and export")
                        .icon(Icon::ChevronDown)
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.review_across_export(!open, cx)),
                        ),
                ),
            )
            .on_dismiss(move |_, cx| {
                let _ = owner.update(cx, |s, cx| s.review_across_export(false, cx));
            });
        let Some(review) = &self.export_review else {
            return popover;
        };
        let theme = cx.theme().clone();
        let stack = run.stack();
        let rows = stack.totals().shown;
        let coverage = if stack.partial() {
            "Partial coverage"
        } else {
            "Complete coverage"
        };
        let copy = if self.selected.is_empty() {
            "Copy all".to_string()
        } else {
            format!("Copy selection ({})", group_thousands(self.selected.len()))
        };
        let sources = stack.targets().iter().map(|source| {
            let mut line = format!("{} · {}", source.name(), source.coverage_label());
            if review.include_paths {
                line.push_str(&format!("\n{}", source.path.display()));
            }
            div()
                .whitespace_normal()
                .when(source.progress.problem(), |d| d.text_color(theme.warn))
                .debug_selector(|| format!("across-coverage-{line}"))
                .child(line)
        });
        popover.content(popover_panel(&theme)
            .debug_selector(|| "across-export-preview".into())
            .w(px(490.))
            .child(HEADING.text(coverage))
            .child(div().whitespace_normal().child(summary(run)))
            .child(
                SMALL.apply(div())
                    .id("across-export-coverage")
                    .max_h(px(200.))
                    .overflow_y_scroll()
                    .children(sources),
            )
            .child(
                div().whitespace_normal().child(format!(
                    "Export saves all {} shown. Check result rows in the database column to copy a subset. Both include coverage for every source.",
                    rows_words(rows)
                )),
            )
            .child(
                div().flex().self_start().debug_selector(|| "across-export-paths".into()).child(Switch::new("across-export-paths", review.include_paths)
                    .label("Include database paths")
                    .on_change(cx.listener(|s, paths: &bool, _, cx| {
                        if let Some(review) = s.across_mut().and_then(|tab| tab.export_review.as_mut()) {
                            review.include_paths = *paths;
                            cx.notify();
                        }
                    }))),
            )
            .child(
                div().flex().flex_wrap().gap(px(6.))
                    .child(
                        div().debug_selector(|| copy.clone()).child(
                            Button::new("across-copy", copy)
                                .icon(Icon::Copy)
                                .on_click(cx.listener(|s, _, _, cx| s.copy_across(cx))),
                        ),
                    )
                    .children([ExportFormat::Csv, ExportFormat::Json].map(|format| {
                        let label = format!("Export {}", format.word());
                        div().debug_selector(move || format!("across-export-{}", format.word()))
                            .child(
                                Button::new(format.word(), label)
                                    .icon(Icon::Download)
                                    .on_click(cx.listener(move |s, _, _, cx| s.save_across(format, cx))),
                            )
                    })),
            ))
    }
}

impl Shell {
    fn review_across_export(&mut self, open: bool, cx: &mut Context<Self>) {
        if showing(&self.route)
            && let Some(tab) = self.across_mut()
            && tab.run.is_some()
            && !tab.busy()
        {
            tab.export_review = open.then(ExportReview::default);
            cx.notify();
        }
    }

    fn copy_across(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.across() else {
            return;
        };
        let Some(review) = &tab.export_review else {
            return;
        };
        let Some(stack) = tab.run.as_ref().and_then(Across::completed) else {
            return;
        };
        let count = if tab.selected.is_empty() {
            stack.totals().shown
        } else {
            tab.selected.len()
        };
        text_clipboard::write(stack.copy_tsv(&tab.selected, review.include_paths), cx);
        self.update_status_bar(cx, |bar| {
            bar.set_global_message(Some(StatusMessage {
                text: format!("Copied {} and source coverage", rows_words(count)).into(),
                icon: Icon::Copy,
                tone: PillTone::Neutral,
            }))
        });
    }

    fn save_across(&mut self, format: ExportFormat, cx: &mut Context<Self>) {
        let Some(tab) = self.across() else {
            return;
        };
        let Some(review) = &tab.export_review else {
            return;
        };
        let Some(stack) = tab.run.as_ref().and_then(Across::completed) else {
            return;
        };
        let paths = review.include_paths;
        save(
            format,
            cx,
            move |path| {
                let text = match format {
                    ExportFormat::Csv => stack.export_csv(paths),
                    ExportFormat::Json => stack.export_json(paths),
                };
                std::fs::write(path, text)?;
                Ok(stack.totals().shown)
            },
            |shell, message, cx| {
                shell.update_status_bar(cx, |bar| bar.set_global_message(Some(message)));
            },
        );
    }
}
