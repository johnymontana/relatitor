//! macOS field shortcuts. A page can announce focus but cannot ask for the
//! clipboard. Only GPUI dispatching a field key can read it or authorize a
//! single write. Never put a clipboard payload into the pre-ready queue.

use std::time::{Duration, Instant};

use gpui::{Context, Window};
use relatitor_core::graph::bridge::FieldEdit;
use serde_json::Value;

use super::{FromPage, GraphSurface, ToPage};
use crate::ui::text_clipboard;

#[derive(Default)]
pub(super) struct Field {
    active: Option<u32>,
    copy: Option<(u64, Instant)>,
}

impl Field {
    fn focus(&mut self, field: Option<u32>) {
        self.active = field;
        self.copy = None;
    }

    /// Consume the one reply that belongs to the most recent Copy or Cut.
    fn take<'a>(&mut self, request: Option<u64>, ok: bool, detail: &'a Value) -> Option<&'a str> {
        let (expected, at) = self.copy?;
        if request != Some(expected) {
            return None;
        }
        self.copy = None;
        if !ok || at.elapsed() > Duration::from_secs(2) {
            return None;
        }
        detail.as_str().filter(|s| !s.is_empty())
    }
}

impl GraphSurface {
    fn host_focused(&self) -> bool {
        self.host()
            .is_some_and(|h| h.window_is_key() && h.page_is_first_responder())
    }

    pub(super) fn edit_field(
        &mut self,
        edit: FieldEdit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.field.active else {
            cx.propagate();
            return;
        };
        if !self.link.is_ready() || !self.page_has_focus(window, cx) || !self.host_focused() {
            return;
        }
        let text = if edit == FieldEdit::Paste {
            let Some(text) = text_clipboard::read(cx) else {
                return;
            };
            Some(text)
        } else {
            None
        };
        let request = self.send(ToPage::EditField { field, edit, text });
        if matches!(edit, FieldEdit::Copy | FieldEdit::Cut) {
            self.field.copy = Some((request, Instant::now()));
        }
    }

    /// Keep edit acknowledgements private, out of general events and logs.
    pub(super) fn field_message(&mut self, message: &FromPage, cx: &mut Context<Self>) -> bool {
        match message {
            FromPage::Ready { .. } => {
                self.field.focus(None);
                false
            }
            FromPage::FieldFocus { field } => {
                self.field.focus(*field);
                true
            }
            FromPage::Ack {
                cmd,
                req_id,
                ok,
                detail,
            } if cmd == "editField" => {
                if let Some(text) = self.field.take(*req_id, *ok, detail)
                    && self.host_focused()
                {
                    text_clipboard::write(text.to_owned(), cx);
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_accepts_one_matching_nonempty_selection_before_blur_or_expiry() {
        let mut field = Field::default();
        let value = Value::String("sample".into());
        field.focus(Some(1));
        assert_eq!(field.take(Some(10), true, &value), None);
        field.copy = Some((10, Instant::now()));
        assert_eq!(field.take(Some(9), true, &value), None);
        assert_eq!(field.take(Some(10), true, &value), Some("sample"));
        assert_eq!(field.take(Some(10), true, &value), None);
        field.copy = Some((11, Instant::now()));
        field.focus(None);
        assert_eq!(field.take(Some(11), true, &value), None);
        field.focus(Some(2));
        field.copy = Some((12, Instant::now() - Duration::from_secs(3)));
        assert_eq!(field.take(Some(12), true, &value), None);
        field.copy = Some((13, Instant::now()));
        assert_eq!(field.take(Some(13), false, &value), None);
        assert_eq!(field.take(Some(13), true, &value), None);
        field.copy = Some((14, Instant::now()));
        assert_eq!(field.take(Some(14), true, &Value::Null), None);
    }
}
