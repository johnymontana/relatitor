//! Sources of an element of a composed graph (docs/design/graph-composition):
//! the stores it came from, its status, and each conflicting value with the
//! store that holds it. Provenance that cannot be read says why.

use gpui::{Div, div, prelude::*, px};
use relatitor_core::graph::provenance::{Status, provenance};
use relatitor_core::result::Map;
use relatitor_core::shell::DatabaseId;

use crate::shell::Shell;
use crate::theme::Theme;
use crate::typography::SMALL;
use crate::ui::key_value::KeyValueRow;
use crate::ui::section_caption::SectionCaption;

/// None when the element carries no provenance.
pub(super) fn render(
    shell: &Shell,
    id: DatabaseId,
    properties: &Map,
    theme: &Theme,
) -> Option<Div> {
    let section = div()
        .debug_selector(|| "inspector-sources".into())
        .flex()
        .flex_col()
        .gap(px(2.));
    let warning = |text: String| {
        SMALL
            .apply(div())
            .px(px(12.))
            .text_color(theme.warn)
            .child(text)
    };
    let found = match provenance(properties)? {
        Ok(found) => found,
        Err(error) => {
            return Some(
                section
                    .child(SectionCaption::new("Sources"))
                    .child(warning(format!("Provenance cannot be read: {error}."))),
            );
        }
    };
    let opened = shell.composed.get(&id);
    let store = |letter: &str| match opened.and_then(|o| o.store_name(letter)) {
        Some(name) => format!("{letter} · {name}"),
        None => letter.to_owned(),
    };
    let stores: Vec<String> = found.sources.iter().map(|l| store(l)).collect();
    Some(
        section
            .child(SectionCaption::new("Sources").count(found.sources.len() as u64))
            .child(KeyValueRow::new("stores", stores.join(", ")))
            .when_some(found.status.map(Status::word), |d, status| {
                d.child(KeyValueRow::new("status", status))
            })
            .children(
                found
                    .conflicts
                    .into_iter()
                    .enumerate()
                    .map(|(i, (property, values))| {
                        div()
                            .debug_selector(move || format!("inspector-conflict-{i}"))
                            .flex()
                            .flex_col()
                            .child(warning(format!("{property} differs")))
                            .children(
                                values
                                    .into_iter()
                                    .map(|(letter, value)| KeyValueRow::new(store(&letter), value)),
                            )
                    }),
            ),
    )
}
