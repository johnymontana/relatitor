//! The gallery's vector pictures section (issue #32): stripes compact and
//! expanded, the quilt on click, profiles overlaid, every badge and the note
//! for identical properties.

use std::rc::Rc;

use gpui::{AnyElement, Context, ElementId, Window, div, prelude::*, px};
use relatitor_core::result::{Value, Vector};
use relatitor_core::vectors::{VectorBadge, VectorData};

use crate::theme::ActiveTheme;
use crate::typography::{CAPTION, MONO, SMALL};
use crate::ui::value_view::vector::{Picture, VectorProfile, badge_pill, identical_note};
use crate::ui::value_view::{ValueView, Variant};

use super::Gallery;

/// The width of the column that names each row.
const NAME_COLUMN: f32 = 200.;
/// A table cell's width.
const COMPACT_COLUMN: f32 = 240.;
/// An inspector row's width.
const EXPANDED_COLUMN: f32 = 460.;

/// A unit-length vector of `n` values of both signs, from `seed`.
fn dense(n: usize, seed: usize) -> Vec<f32> {
    let raw: Vec<f32> = (0..n)
        .map(|i| {
            let x = ((i * 7919 + seed * 104_729) % 2003) as f32 / 1001.5 - 1.;
            // Some dimensions carry more weight, as in real embeddings.
            if (i + seed).is_multiple_of(97) {
                x * 6.
            } else {
                x
            }
        })
        .collect();
    let norm = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
    raw.into_iter().map(|x| x / norm).collect()
}

/// 16 of 1,536 values set, as in the sample data ADR-0019 describes.
fn sparse() -> Vec<f32> {
    let mut values = vec![0.; 1536];
    for k in 0..16 {
        values[k * 96 + 7] = if k % 3 == 0 { -0.25 } else { 0.25 };
    }
    values
}

/// The vectors shown, built once.
pub struct VectorsDemo {
    rows: Vec<(&'static str, Rc<Value>)>,
    a: Rc<Picture>,
    b: Rc<Picture>,
    sparse: Rc<Picture>,
}

impl Default for VectorsDemo {
    fn default() -> Self {
        let a = dense(1536, 1);
        // b leans toward a: half a, half another direction.
        let other = dense(1536, 2);
        let b: Vec<f32> = a
            .iter()
            .zip(&other)
            .map(|(x, y)| x * 0.6 + y * 0.4)
            .collect();
        let list: Vec<Value> = [0.6, -0.2, 0.0, 0.9, -0.8, 0.4, 0.2, -0.6]
            .into_iter()
            .map(Value::Float)
            .collect();
        let rows = vec![
            (
                "VECTOR<FLOAT32>(1536), dense",
                Rc::new(Value::Vector(Vector::float32(&a))),
            ),
            (
                "VECTOR<FLOAT32>(1536), sparse",
                Rc::new(Value::Vector(Vector::float32(&sparse()))),
            ),
            (
                "VECTOR<FLOAT32>(1536), all zero",
                Rc::new(Value::Vector(Vector::float32(&[0.; 1536]))),
            ),
            (
                "VECTOR<FLOAT32>(384)",
                Rc::new(Value::Vector(Vector::float32(&dense(384, 4)))),
            ),
            ("LIST<FLOAT>(8)", Rc::new(Value::List(list))),
        ];
        let picture =
            |values: &[f32]| Picture::new(VectorData::from_vector(&Vector::float32(values)));
        Self {
            rows,
            a: picture(&a),
            b: picture(&b),
            sparse: picture(&sparse()),
        }
    }
}

/// Vector pictures: one row per vector, then profiles, badges and the note.
pub fn vectors(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let demo = &gallery.vectors;
    let heading = |text: &'static str, width: f32| {
        div()
            .w(px(width))
            .flex_none()
            .text_color(theme.muted)
            .child(CAPTION.text(text))
    };
    let name = |text: &'static str| {
        SMALL
            .apply(div())
            .font_family(MONO.face.family())
            .w(px(NAME_COLUMN))
            .flex_none()
            .text_color(theme.muted)
            .child(text)
    };
    let row = || {
        div()
            .flex()
            .items_start()
            .gap_4()
            .py(px(6.))
            .border_t_1()
            .border_color(theme.line)
    };
    let header = div()
        .flex()
        .gap_4()
        .child(heading("Vector", NAME_COLUMN))
        .child(heading("Compact · table cell", COMPACT_COLUMN))
        .child(heading("Expanded · inspector", EXPANDED_COLUMN));
    let rows = demo.rows.iter().enumerate().map(|(i, (label, value))| {
        row()
            .child(name(label))
            .child(
                div()
                    .w(px(COMPACT_COLUMN))
                    .flex_none()
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .bg(theme.ground)
                    .border_1()
                    .border_color(theme.line)
                    .child(ValueView::new(
                        ElementId::named_usize("vector-compact", i),
                        value.clone(),
                    )),
            )
            .child(
                div().w(px(EXPANDED_COLUMN)).flex_none().child(
                    ValueView::new(ElementId::named_usize("vector-expanded", i), value.clone())
                        .variant(Variant::Expanded),
                ),
            )
    });
    let wide = COMPACT_COLUMN + EXPANDED_COLUMN + 16.;
    let profiles = [
        ("Profile, two near vectors", demo.a.clone(), demo.b.clone()),
        (
            "Profile, dense and sparse",
            demo.a.clone(),
            demo.sparse.clone(),
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (label, a, b))| {
        row().child(name(label)).child(
            div().w(px(wide)).flex_none().child(
                VectorProfile::new(ElementId::named_usize("vector-profile", i), a).overlay(b),
            ),
        )
    });
    let badges = [
        VectorBadge::Sparse,
        VectorBadge::AllZero,
        VectorBadge::NotNormalized,
        VectorBadge::WrongDimension {
            expected: 1536,
            found: 384,
        },
    ];
    let badge_row = row().child(name("Badges")).child(
        div().flex().flex_wrap().gap(px(6.)).children(
            badges
                .iter()
                .enumerate()
                .map(|(i, badge)| badge_pill(ElementId::named_usize("vector-badge", i), badge)),
        ),
    );
    let note_row = row()
        .child(name("Identical properties"))
        .children(identical_note(&[("embedding", "embeddingList")], &theme));
    div()
        .flex()
        .flex_col()
        .child(header)
        .children(rows)
        .children(profiles)
        .child(badge_row)
        .child(note_row)
        .child(
            SMALL
                .apply(div())
                .pt(px(8.))
                .text_color(theme.muted)
                .child("Hover a stripe to read a value; click it for the quilt."),
        )
        .into_any_element()
}
