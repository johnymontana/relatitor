//! The keyboard shortcuts reference (issue #36): the last section of Settings,
//! drawn from the action registry and nothing else, so a shortcut registered
//! later is listed with no change here.
//!
//! Every shortcut of every action is one row: the action's title and the keys.
//! Rows are grouped by key context, those that work everywhere first, then each
//! component's context by name; in a group they are sorted by title. The
//! registry refuses two actions with the same keys in one context, so no group
//! lists the same keys twice.

use gpui::{App, div, prelude::*, px};

use super::registry::{ActionRegistry, registry};
use crate::theme::ActiveTheme;
use crate::typography::{BODY, HEADING, MONO, SMALL};
use crate::ui::section_caption::SectionCaption;

/// One shortcut of one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortcutRow {
    /// The key context it is bound in; None for everywhere.
    pub context: Option<&'static str>,
    /// The keys as shown, such as `⌘K`.
    pub label: &'static str,
    /// The keys as bound, such as `cmd-k`.
    pub keys: &'static str,
    /// The action's title.
    pub title: &'static str,
    /// The action's id.
    pub id: &'static str,
}

/// Every shortcut in `registry`, in the order the reference shows them.
pub fn rows(registry: &ActionRegistry) -> Vec<ShortcutRow> {
    let mut rows: Vec<ShortcutRow> = registry
        .all()
        .iter()
        .flat_map(|entry| {
            entry.shortcuts.iter().map(|shortcut| ShortcutRow {
                context: shortcut.context,
                label: shortcut.label,
                keys: shortcut.keys,
                title: entry.title,
                id: entry.id,
            })
        })
        .collect();
    // None sorts before Some: the shortcuts that work everywhere come first.
    rows.sort_by(|a, b| (a.context, a.title, a.label).cmp(&(b.context, b.title, b.label)));
    rows
}

/// What a group of rows is headed: where its shortcuts work.
pub fn group_title(context: Option<&str>) -> String {
    match context {
        None => "Everywhere".to_string(),
        Some(context) => format!("In {context}"),
    }
}

/// The section at the end of Settings.
pub fn section(cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let rows = rows(registry());
    let mut groups: Vec<(Option<&'static str>, Vec<ShortcutRow>)> = Vec::new();
    for row in rows {
        match groups.last_mut() {
            Some((context, group)) if *context == row.context => group.push(row),
            _ => groups.push((row.context, vec![row])),
        }
    }
    div()
        .id("shortcuts")
        .debug_selector(|| "shortcuts".into())
        .flex()
        .flex_col()
        .gap(px(8.))
        .pt(px(16.))
        .child(HEADING.text("Keyboard shortcuts"))
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Every action is also in the command palette."),
        )
        .children(groups.into_iter().map(|(context, group)| {
            div()
                .flex()
                .flex_col()
                .child(SectionCaption::new(group_title(context)))
                .children(group.into_iter().map(|row| {
                    BODY.apply(div())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .py(px(3.))
                        .child(div().min_w_0().child(row.title))
                        .child(
                            MONO.apply(div())
                                .flex_none()
                                .text_color(theme.muted)
                                .child(row.label),
                        )
                }))
        }))
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use gpui::Keystroke;

    use super::*;
    use crate::graph::keys as key_scoping;

    /// The keys in one spelling, so that the order modifiers are written in does
    /// not matter.
    fn normalized(keys: &'static str) -> String {
        keys.split_whitespace()
            .map(|k| key_scoping::name(&Keystroke::parse(k).unwrap()))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Issue #36: every registered shortcut is listed, and none twice in a context.
    #[test]
    fn every_shortcut_is_listed_once_per_context() {
        let registry = registry();
        let rows = rows(registry);
        let registered: usize = registry.all().iter().map(|e| e.shortcuts.len()).sum();
        assert_eq!(rows.len(), registered);
        let mut seen = HashSet::new();
        for row in &rows {
            assert!(
                seen.insert((row.context, normalized(row.keys))),
                "{} is listed twice in {:?}",
                row.keys,
                row.context
            );
            assert!(!row.label.is_empty(), "{}", row.id);
        }
        for entry in registry.all() {
            for shortcut in &entry.shortcuts {
                assert!(
                    rows.iter()
                        .any(|row| row.id == entry.id && row.keys == shortcut.keys),
                    "{} {} is missing",
                    entry.id,
                    shortcut.keys
                );
            }
        }
    }

    #[test]
    fn global_shortcuts_come_first_then_each_context_by_title() {
        let rows = rows(registry());
        let first_scoped = rows.iter().position(|row| row.context.is_some());
        if let Some(at) = first_scoped {
            assert!(rows[at..].iter().all(|row| row.context.is_some()));
        }
        for pair in rows.windows(2) {
            if pair[0].context == pair[1].context {
                assert!(pair[0].title <= pair[1].title, "{pair:?}");
            }
        }
        assert!(
            rows.iter()
                .any(|row| row.id == "palette.open" && row.context.is_none())
        );
    }

    #[test]
    fn groups_say_where_they_work() {
        assert_eq!(group_title(None), "Everywhere");
        assert_eq!(group_title(Some("CodeEditor")), "In CodeEditor");
    }
}
