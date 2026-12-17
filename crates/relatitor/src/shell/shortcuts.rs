//! The keyboard shortcuts reference (issue #36): the last section of Settings,
//! drawn from the action registry and nothing else, so a shortcut registered
//! later is listed with no change here.
//!
//! Each action has one row per context with all of its bindings.
//! Rows are grouped by key context, those that work everywhere first, then each
//! component's context by name; in a group they are sorted by title. Each group
//! is headed in words, such as "In the Cypher editor", never by the context's
//! code name (issue #265). The
//! registry refuses two actions with the same keys in one context, so no group
//! lists the same keys twice.

use gpui::{App, div, prelude::*, px};

use super::palette;
use super::registry::{ActionRegistry, registry};
use super::tabs::query::sidebar::row_menu;
use super::tabs::query::views::table;
use crate::graph::keys as graph_keys;
use crate::theme::ActiveTheme;
use crate::typography::{BODY, HEADING, MONO, SMALL};
use crate::ui::section_caption::SectionCaption;
use crate::ui::{code_editor, context_menu, popover, split_panel, text_input, virtual_list};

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
    // Preserve registry order within one command, so the primary shortcut
    // shown in the palette is also the first one shown here.
    rows.sort_by_key(|r| (r.context, r.title, r.id));
    rows
}

/// Where shortcuts of key `context` work, in words, such as "In the Cypher
/// editor"; None for a context with no words yet. A test fails when the
/// registry binds a shortcut in a context missing here.
pub fn context_words(context: &str) -> Option<&'static str> {
    let words = match context {
        code_editor::CONTEXT => "In the Cypher editor",
        code_editor::FIND_CONTEXT => "In the editor's find row",
        code_editor::COMPLETING_CONTEXT => "While completion is open",
        table::KEY_CONTEXT => "In the result table",
        row_menu::CONTEXT => "On a saved or library row",
        palette::CONTEXT => "In the command palette",
        popover::CONTEXT => "In a popover",
        context_menu::CONTEXT => "In a menu",
        text_input::CONTEXT => "In a text field",
        virtual_list::CONTEXT => "In a list",
        super::home::table::CONTEXT => "In the Fleet table",
        "AskComposer > TextInput" => "In the Ask question field",
        "StagedReview" => "In staged review",
        "StagedReview > VirtualList" => "In the staged changes list",
        split_panel::CONTEXT => "On a panel divider",
        graph_keys::PAGE_CONTEXT => "In the graph",
        crate::ui::map::CONTEXT => "On the map",
        _ => return None,
    };
    Some(words)
}

/// What a group of rows is headed: where its shortcuts work, in words. A
/// context with no words yet is headed "In other places", never by its name.
pub fn group_title(context: Option<&str>) -> String {
    match context {
        None => "Everywhere".to_string(),
        Some(context) => context_words(context)
            .unwrap_or("In other places")
            .to_string(),
    }
}

fn commands(rows: &[ShortcutRow]) -> impl Iterator<Item = &[ShortcutRow]> {
    rows.chunk_by(|a, b| a.context == b.context && a.id == b.id)
}

/// The section at the end of Settings.
pub fn section(cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme().clone();
    let rows = rows(registry());
    div()
        .id("shortcuts")
        .max_w(px(640.))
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
        .children(rows.chunk_by(|a, b| a.context == b.context).map(|group| {
            div()
                .flex()
                .flex_col()
                .child(SectionCaption::new(group_title(group[0].context)))
                .children(commands(group).map(|command| {
                    BODY.apply(div())
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .py(px(3.))
                        .child(div().flex_1().min_w_0().child(command[0].title))
                        .child(
                            div()
                                .flex()
                                .flex_1()
                                .min_w_0()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(command.iter().map(|row| {
                                    MONO.apply(div())
                                        .flex_none()
                                        .border_1()
                                        .border_color(theme.line)
                                        .rounded(px(4.))
                                        .px(px(6.))
                                        .py(px(2.))
                                        .child(row.label)
                                })),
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
    fn alternatives_share_one_row_only_within_the_same_scope() {
        let rows = rows(registry());
        let groups = commands(&rows).collect::<Vec<_>>();
        let mut seen = HashSet::new();
        for command in &groups {
            let first = command[0];
            assert!(seen.insert((first.context, first.id)));
            assert!(
                command
                    .iter()
                    .all(|r| (r.context, r.id) == (first.context, first.id))
            );
        }
        let next = groups.iter().find(|g| g[0].id == "shell.next_tab").unwrap();
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].keys, "ctrl-tab");
        let scoped = [
            next[0],
            ShortcutRow {
                context: Some("CodeEditor"),
                ..next[0]
            },
        ];
        assert_eq!(commands(&scoped).count(), 2);
        assert_eq!(groups.iter().map(|g| g.len()).sum::<usize>(), rows.len());
    }

    #[test]
    fn groups_say_where_they_work() {
        assert_eq!(group_title(None), "Everywhere");
        assert_eq!(group_title(Some("CodeEditor")), "In the Cypher editor");
        assert_eq!(group_title(Some("ResultTable")), "In the result table");
    }

    #[test]
    fn shift_f10_is_listed_for_saved_and_library_rows() {
        let row = rows(registry())
            .into_iter()
            .find(|row| row.id == "sidebar.open_row_menu")
            .expect("the row menu shortcut");
        assert_eq!(row.keys, "shift-f10");
        assert_eq!(row.label, "Shift+F10");
        assert_eq!(row.title, "Open the More menu");
        assert_eq!(group_title(row.context), "On a saved or library row");
    }

    /// Issue #265: every key context the registry binds a shortcut in has
    /// words. This fails when a later issue registers a shortcut in a new
    /// context without adding its words to `context_words`.
    #[test]
    fn every_registered_context_has_words() {
        let rows = rows(registry());
        assert!(rows.iter().any(|row| row.context.is_some()));
        for row in rows {
            if let Some(context) = row.context {
                assert!(
                    context_words(context).is_some(),
                    "key context {context:?} of {} has no words in context_words",
                    row.id
                );
            }
        }
    }

    /// A word with a capital after its first letter, such as `ResultTable`.
    fn is_camel_case(word: &str) -> bool {
        word.chars().skip(1).any(|c| c.is_ascii_uppercase())
    }

    /// Issue #265: no group title shows a context's code name.
    #[test]
    fn no_group_title_has_a_camel_case_name() {
        assert!(is_camel_case("ResultTable"));
        assert!(!is_camel_case("Cypher"));
        let mut titles: Vec<String> = rows(registry())
            .iter()
            .map(|row| group_title(row.context))
            .collect();
        titles.push(group_title(Some("SomeFutureContext")));
        for title in titles {
            assert!(
                !title.split_whitespace().any(is_camel_case),
                "group title {title:?} has a code name"
            );
        }
    }

    #[test]
    fn an_unknown_context_is_headed_in_words() {
        assert_eq!(context_words("SomeFutureContext"), None);
        assert_eq!(group_title(Some("SomeFutureContext")), "In other places");
    }
}
