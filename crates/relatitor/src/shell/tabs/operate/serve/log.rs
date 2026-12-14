//! The redacted process log, folded by default for the Serve panel.
use super::*;
use relatitor_core::serve::short_log;
use std::collections::VecDeque;

/// How many log lines the panel keeps.
pub(super) const KEPT_LOG: usize = 200;

/// How many lines the short log shows after folding CLI hints.
pub(super) const SHOWN_LOG: usize = 12;

#[derive(Default)]
pub(super) struct ServeLog {
    lines: VecDeque<String>,
    full: bool,
}

impl ServeLog {
    pub(super) fn push_lines(&mut self, lines: Vec<String>) -> bool {
        let any = !lines.is_empty();
        for line in lines {
            if self.lines.len() == KEPT_LOG {
                self.lines.pop_front();
            }
            self.lines.push_back(line);
        }
        any
    }

    pub(super) fn shown_lines(&self) -> Vec<String> {
        if self.full {
            self.lines.iter().cloned().collect()
        } else {
            short_log(&self.lines, SHOWN_LOG)
        }
    }

    pub(super) fn render(
        &self,
        id: DatabaseId,
        cx: &mut Context<Shell>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        let theme = cx.theme().clone();
        let shown_lines = self.shown_lines();
        let log_toggle = (self.full || shown_lines.len() < self.lines.len()).then(|| {
            let label = if self.full {
                "Show log tail"
            } else {
                "Show full log"
            };
            div().debug_selector(|| "serve-log-toggle".into()).child(
                Button::new("serve-log-toggle", label).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        if let Some(panel) = shell.serve.get_mut(id) {
                            panel.log.full = !panel.log.full;
                            cx.notify();
                        }
                    },
                )),
            )
        });
        let log = (!shown_lines.is_empty()).then(|| {
            MONO.apply(div())
                .debug_selector(|| "serve-log".into())
                .flex()
                .flex_col()
                .px(px(8.))
                .py(px(6.))
                .rounded(px(4.))
                .bg(theme.deep)
                .border_1()
                .border_color(theme.line)
                .text_color(theme.muted)
                .children(shown_lines.into_iter().map(|line| div().child(line)))
        });

        (
            log_toggle.map(IntoElement::into_any_element),
            log.map(IntoElement::into_any_element),
        )
    }
}
