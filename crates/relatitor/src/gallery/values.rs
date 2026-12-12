//! The gallery's typed values section: every `Value` type, compact as a table
//! cell draws it and expanded as the inspector does (issue #26).

use std::collections::HashSet;
use std::rc::Rc;

use gpui::{AnyElement, Context, ElementId, Window, div, prelude::*, px};

use crate::theme::ActiveTheme;
use crate::typography::{CAPTION, MONO, SMALL};
use crate::ui::value_view::{ValueView, Variant, samples};

use super::Gallery;

/// The width of the column that names each row.
const TYPE_COLUMN: f32 = 200.;
/// A table cell's width, narrow enough to show cutting and alignment.
const COMPACT_COLUMN: f32 = 240.;
/// An inspector row's width.
const EXPANDED_COLUMN: f32 = 420.;

/// Which samples are expanded.
#[derive(Debug, Default)]
pub struct ValuesDemo {
    expanded: HashSet<usize>,
}

impl ValuesDemo {
    fn toggle(&mut self, index: usize) {
        if !self.expanded.remove(&index) {
            self.expanded.insert(index);
        }
    }
}

/// One row per sample: its type, its compact form and its expanded form.
pub fn values(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let heading = |text: &'static str, width: f32| {
        div()
            .w(px(width))
            .flex_none()
            .text_color(theme.muted)
            .child(CAPTION.text(text))
    };
    let header = div()
        .flex()
        .gap_4()
        .child(heading("Type", TYPE_COLUMN))
        .child(heading("Compact · table cell", COMPACT_COLUMN))
        .child(heading("Expanded · inspector", EXPANDED_COLUMN));
    let entity = cx.entity().downgrade();
    let rows = samples()
        .into_iter()
        .enumerate()
        .map(|(index, (name, value))| {
            let value = Rc::new(value);
            let entity = entity.clone();
            let expanded = gallery.values.expanded.contains(&index);
            div()
                .flex()
                .items_start()
                .gap_4()
                .py(px(4.))
                .border_t_1()
                .border_color(theme.line)
                .child(
                    SMALL
                        .apply(div())
                        .font_family(MONO.face.family())
                        .w(px(TYPE_COLUMN))
                        .flex_none()
                        .text_color(theme.muted)
                        .child(name),
                )
                .child(
                    div()
                        .w(px(COMPACT_COLUMN))
                        .flex_none()
                        .px(px(6.))
                        .rounded(px(4.))
                        .bg(theme.ground)
                        .border_1()
                        .border_color(theme.line)
                        .child(ValueView::new(
                            ElementId::named_usize("compact", index),
                            value.clone(),
                        )),
                )
                .child(
                    div().w(px(EXPANDED_COLUMN)).flex_none().child(
                        ValueView::new(ElementId::named_usize("expanded", index), value)
                            .variant(Variant::Expanded)
                            .expanded(expanded)
                            .on_toggle(move |_, cx| {
                                entity
                                    .update(cx, |gallery, cx| {
                                        gallery.values.toggle(index);
                                        gallery.demo.activated(format!("value {name}"));
                                        cx.notify();
                                    })
                                    .ok();
                            }),
                    ),
                )
        });
    div()
        .flex()
        .flex_col()
        .child(header)
        .children(rows)
        .child(
            SMALL
                .apply(div())
                .pt(px(8.))
                .text_color(theme.muted)
                .child("World outline: Made with Natural Earth."),
        )
        .into_any_element()
}
