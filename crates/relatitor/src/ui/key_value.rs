//! Key and value rows: a property key in the mono face and muted colour, then its
//! value, as the inspector lists a node's properties.
//!
//! ```ignore
//! div()
//!     .child(KeyValueRow::new("name", "Ada Lovelace"))
//!     .child(KeyValueRow::new("born", "1815-12-10").mono().note("DATE"))
//!     .child(KeyValueRow::new("embedding", "VECTOR<FLOAT32>(1536)").mono())
//! ```
//!
//! Keys take a fixed column so that values line up; a long key is cut short. A
//! row is a label, not a control, so it has no interactive states.

use gpui::{App, SharedString, Window, div, prelude::*, px};

use crate::theme::ActiveTheme;
use crate::typography::{BODY, MONO, SMALL};

/// The width of the key column, as the design brief's `.kv` grid.
pub const KEY_WIDTH: f32 = 104.;

/// One key and its value.
#[derive(IntoElement)]
pub struct KeyValueRow {
    key: SharedString,
    value: SharedString,
    mono: bool,
    note: Option<SharedString>,
}

impl KeyValueRow {
    pub fn new(key: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
            mono: false,
            note: None,
        }
    }

    /// Draws the value in the mono face: numbers, dates, ids, raw values.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// A muted line under the value, such as its type.
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }
}

impl RenderOnce for KeyValueRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let value_style = if self.mono { MONO } else { BODY };
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(2.))
            .child(
                SMALL
                    .apply(div())
                    .font_family(MONO.face.family())
                    .font_features(MONO.face.features())
                    .w(px(KEY_WIDTH))
                    .flex_none()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme.muted)
                    .child(self.key),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        value_style
                            .apply(div())
                            .text_color(theme.text)
                            .child(self.value),
                    )
                    .when_some(self.note, |this, note| {
                        this.child(
                            SMALL
                                .apply(div())
                                .font_family(MONO.face.family())
                                .text_color(theme.muted)
                                .child(note),
                        )
                    }),
            )
    }
}
