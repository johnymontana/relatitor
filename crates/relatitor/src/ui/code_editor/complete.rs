//! Completion in the editor (issue #22): a list under the caret of what the
//! word being typed can become, from a [`CompletionSource`] its owner pushes
//! in. What to offer is the core's ([`relatitor_core::cypher::complete`]);
//! this keeps the list, its keys and its drawing.
//!
//! It opens on typing only, never on [`CodeEditor::set_text`] or
//! [`CodeEditor::insert_at_cursor`]: after `:`, `.` or `$`, once the word has
//! two characters, and on [`ShowCompletions`]: Ctrl-Space, and Option-Escape
//! on macOS, registered as `editor.show_completions` in the action registry
//! (`actions.rs`). Each edit refreshes it; it closes when
//! nothing matches, when the caret leaves the word, on any other edit, and on
//! Escape. While it is open the editor's key context has `completing`, and
//! Up, Down, Tab, Enter and Escape act on the list ([`COMPLETING_CONTEXT`]);
//! every other key edits as usual. The list never takes the focus.
//!
//! The list is drawn by the editor's element, after the lines are shaped, as
//! a deferred layer placed by [`place_panel`]: under the word, or above it
//! when there is no room below. It may cover the graph page, which a GPUI
//! element can on macOS (ADR-0011).

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Context, Entity, MouseButton, Pixels, Window, actions,
    div, prelude::*, px, size,
};
use relatitor_core::cypher::{CompletionItem, CompletionSource, ItemKind, complete};

use crate::icons::{Icon, icon};
use crate::theme::Theme;
use crate::typography::{MONO, SMALL};
use crate::ui::interaction::overlay_shadow;
use crate::ui::popover::{MARGIN, place_panel};

use super::CodeEditor;

actions!(
    code_editor,
    [
        /// Open the completion list at the cursor.
        ShowCompletions,
        /// The next item in the completion list.
        CompletionNext,
        /// The previous item in the completion list.
        CompletionPrevious,
        /// Put the chosen item in place of the word.
        AcceptCompletion,
        /// Close the completion list.
        CloseCompletion,
    ]
);

/// The key context while the list is open: the editor's, with `completing`.
pub const COMPLETING_CONTEXT: &str = "CodeEditor && completing";

/// The editor's key context while the list is open: [`CONTEXT`](super::CONTEXT)
/// and `completing`.
pub(super) const KEY_CONTEXT_COMPLETING: &str = "CodeEditor completing";

/// How many rows the list shows at once.
pub const VISIBLE_ROWS: usize = 8;

/// The height of one row.
pub const ROW_HEIGHT: f32 = 24.;

/// The list's width.
pub const LIST_WIDTH: f32 = 360.;

/// The space between the word and the list.
const GAP: f32 = 2.;

/// The list's state: the source pushed in, and what is open.
#[derive(Default)]
pub(super) struct CompletionState {
    source: Option<Arc<CompletionSource>>,
    fingerprint: Option<u64>,
    /// The items shown; empty when closed.
    items: Vec<CompletionItem>,
    /// The bytes an accepted item replaces.
    replace: Range<usize>,
    selected: usize,
}

impl CompletionState {
    pub(super) fn is_open(&self) -> bool {
        !self.items.is_empty()
    }

    fn open_word(&self) -> Option<usize> {
        self.is_open().then_some(self.replace.start)
    }

    pub(super) fn close(&mut self) {
        self.items.clear();
        self.selected = 0;
    }
}

/// Whether `typed`, just typed, opens the list on a word `word` long.
fn opens(typed: &str, word: &str) -> bool {
    let trigger = typed.ends_with([':', '.', '$']);
    let name = !typed.is_empty() && typed.chars().all(|c| c.is_alphanumeric() || c == '_');
    let length = word.trim_start_matches('`').chars().count();
    trigger || (name && length >= 2)
}

/// Whether the only item is the word as typed, so there is nothing to add.
fn only_itself(items: &[CompletionItem], word: &str) -> bool {
    matches!(items, [only] if only.insert == word || only.label.eq_ignore_ascii_case(word))
}

impl CodeEditor {
    /// What completion offers, pushed in by the editor's owner; `None` turns
    /// completion off. An open list refreshes.
    pub fn set_completion_source(
        &mut self,
        source: Option<Arc<CompletionSource>>,
        cx: &mut Context<Self>,
    ) {
        self.completion.fingerprint = source.as_ref().map(|s| s.fingerprint());
        self.completion.source = source;
        let word = self.completion.open_word();
        if word.is_some() {
            self.refresh_completion(word, false, cx);
        }
    }

    /// The fingerprint of the source pushed in last, so an owner pushes only
    /// when it changed.
    pub fn completion_fingerprint(&self) -> Option<u64> {
        self.completion.fingerprint
    }

    /// The items shown, while the list is open. For tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn completion_items(&self) -> Option<&[CompletionItem]> {
        self.completion
            .is_open()
            .then_some(self.completion.items.as_slice())
    }

    /// Whether the completion list is open. For tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_completing(&self) -> bool {
        self.completion.is_open()
    }

    /// The item chosen in the open list. For tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn completion_selected(&self) -> Option<usize> {
        self.completion
            .is_open()
            .then_some(self.completion.selected)
    }

    /// The start of the word the list is open on, or `None` when it is
    /// closed. Taken before an edit, which closes the list, and handed to
    /// the `completion_after_*` calls after it.
    pub(super) fn open_completion_word(&self) -> Option<usize> {
        self.completion.open_word()
    }

    /// Works out the list again at the cursor. It is open afterwards when
    /// something other than the word itself matches and either the word
    /// starts at `kept` (the list was open on it) or `opening` is set;
    /// otherwise it is closed.
    fn refresh_completion(&mut self, kept: Option<usize>, opening: bool, cx: &mut Context<Self>) {
        self.completion.close();
        cx.notify();
        let Some(source) = self.completion.source.clone() else {
            return;
        };
        let selection = self.buffer.selection();
        if !selection.is_empty() || self.buffer.marked().is_some() {
            return;
        }
        let text = self.buffer.text();
        let found = complete(&source, text, selection.start);
        let word = &text[found.replace.clone()];
        let same_word = kept == Some(found.replace.start);
        if (same_word || opening) && !only_itself(&found.items, word) {
            self.completion.items = found.items;
            self.completion.replace = found.replace;
        }
    }

    /// After `typed` was typed: refreshes the list that was open on the word
    /// starting at `kept`, or opens it.
    pub(super) fn completion_after_typing(
        &mut self,
        kept: Option<usize>,
        typed: &str,
        cx: &mut Context<Self>,
    ) {
        if self.completion.source.is_none() {
            return;
        }
        let text = self.buffer.text();
        let word = relatitor_core::cypher::context_at(text, self.buffer.cursor())
            .map(|(_, range)| text[range].to_owned())
            .unwrap_or_default();
        let opening = opens(typed, &word);
        self.refresh_completion(kept, opening, cx);
    }

    /// After a backspace, a delete or a move of the caret: a list that was
    /// open follows the word, and closes once the caret leaves it.
    pub(super) fn completion_follow(&mut self, kept: Option<usize>, cx: &mut Context<Self>) {
        if kept.is_some() {
            self.refresh_completion(kept, false, cx);
        }
    }

    pub(super) fn show_completions(
        &mut self,
        _: &ShowCompletions,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.completion.source.is_none() {
            cx.propagate();
            return;
        }
        self.refresh_completion(None, true, cx);
    }

    pub(super) fn completion_next(
        &mut self,
        _: &CompletionNext,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.completion.items.len();
        if count > 0 {
            self.completion.selected = (self.completion.selected + 1) % count;
            cx.notify();
        }
    }

    pub(super) fn completion_previous(
        &mut self,
        _: &CompletionPrevious,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = self.completion.items.len();
        if count > 0 {
            self.completion.selected = (self.completion.selected + count - 1) % count;
            cx.notify();
        }
    }

    pub(super) fn accept_completion(
        &mut self,
        _: &AcceptCompletion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.accept_completion_at(self.completion.selected, window, cx);
    }

    /// Puts item `at` in place of the word, as one edit that can be undone.
    pub(super) fn accept_completion_at(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.completion.items.get(at) else {
            return;
        };
        let insert = item.insert.clone();
        let range = self.completion.replace.clone();
        self.completion.close();
        self.history.seal();
        self.tab_mode.clear_once();
        self.replace(Some(range), &insert, false, cx);
        self.history.seal();
        self.edited(window);
    }

    pub(super) fn close_completion(
        &mut self,
        _: &CloseCompletion,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.completion.close();
        cx.notify();
    }

    /// The list as an element and the bytes it is placed under, when it is
    /// open.
    pub(super) fn completion_popup(
        &self,
        theme: &Theme,
        editor: Entity<CodeEditor>,
    ) -> Option<(AnyElement, usize)> {
        if !self.completion.is_open() {
            return None;
        }
        let list = popup(
            &self.completion.items,
            self.completion.selected,
            theme,
            Some(editor),
        );
        Some((list, self.completion.replace.start))
    }
}

/// The icon of an item's kind, from the existing set.
fn kind_icon(kind: ItemKind) -> Option<Icon> {
    match kind {
        ItemKind::Label => Some(Icon::Tag),
        ItemKind::RelationshipType => Some(Icon::Route),
        ItemKind::Property => Some(Icon::Columns),
        ItemKind::Parameter => Some(Icon::Link),
        ItemKind::Function | ItemKind::Procedure => Some(Icon::Code),
        ItemKind::Keyword => None,
    }
}

/// The first row shown, so the selected one is in view.
pub(super) fn first_visible(selected: usize, count: usize) -> usize {
    let last_start = count.saturating_sub(VISIBLE_ROWS);
    selected.saturating_sub(VISIBLE_ROWS - 1).min(last_start)
}

/// The list drawn in place, for the gallery: the same look, and a click
/// does nothing.
pub fn preview_list(items: &[CompletionItem], selected: usize, theme: &Theme) -> AnyElement {
    popup(items, selected, theme, None)
}

/// The list: up to [`VISIBLE_ROWS`] rows around the selected one. A click
/// on a row accepts it in `editor`; the list itself takes no focus.
fn popup(
    items: &[CompletionItem],
    selected: usize,
    theme: &Theme,
    editor: Option<Entity<CodeEditor>>,
) -> AnyElement {
    let first = first_visible(selected, items.len());
    let rows = items
        .iter()
        .enumerate()
        .skip(first)
        .take(VISIBLE_ROWS)
        .map(|(index, item)| {
            let chosen = index == selected;
            let editor = editor.clone();
            div()
                .id(("completion-item", index))
                .flex()
                .items_center()
                .gap(px(8.))
                .h(px(ROW_HEIGHT))
                .px(px(8.))
                .rounded(px(4.))
                .when(chosen, |this| this.bg(theme.raised_2))
                .when_some(editor, |this, editor| {
                    this.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        move |_, window, cx: &mut App| {
                            cx.stop_propagation();
                            editor.update(cx, |editor, cx| {
                                editor.accept_completion_at(index, window, cx)
                            });
                        },
                    )
                })
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .text_color(theme.muted)
                        .when_some(kind_icon(item.kind), |this, each| {
                            this.child(icon(each).size(px(14.)))
                        }),
                )
                .child(
                    MONO.apply(div())
                        .flex_none()
                        .text_color(theme.text)
                        .child(item.label.clone()),
                )
                .child(
                    SMALL
                        .apply(div())
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(theme.muted)
                        .children(item.detail.clone()),
                )
        })
        .collect::<Vec<_>>();
    let more = items.len().saturating_sub(VISIBLE_ROWS);
    div()
        .id("completion-list")
        .debug_selector(|| "completion-list".into())
        .occlude()
        .flex()
        .flex_col()
        .w(px(LIST_WIDTH))
        .p(px(4.))
        .rounded(px(6.))
        .bg(theme.ground)
        .border_1()
        .border_color(theme.line_strong)
        .shadow(overlay_shadow(theme))
        .children(rows)
        .when(more > 0, |this| {
            this.child(
                SMALL
                    .apply(div())
                    .px(px(8.))
                    .pt(px(2.))
                    .text_color(theme.muted)
                    .child(format!("{} items · ↑↓ to move", items.len())),
            )
        })
        .into_any_element()
}

/// Lays `list` out and draws it in a deferred layer beside `word` (window
/// coordinates), below it or above when there is no room. Called from the
/// editor element's prepaint.
pub(super) fn draw_popup(
    mut list: AnyElement,
    word: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let measured = list.layout_as_root(
        size(AvailableSpace::MinContent, AvailableSpace::MinContent),
        window,
        cx,
    );
    let placement = place_panel(word, measured, window.viewport_size(), px(GAP), px(MARGIN));
    window.defer_draw(list, placement.origin, 2, None);
}
