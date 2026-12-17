//! The Raw view of a result: its JSON, pretty-printed, with folding, search
//! and Copy all (issue #28, ADR-0031).
//!
//! The JSON is the result's envelope (`relatitor_core::query::raw::envelope`):
//! for rows, `ResultSet::to_json` with the columns and their types, the rows,
//! truncation, timings and notifications; for an Explain, the plan and its
//! notifications. It is indexed into lines by `JsonDoc` on a background
//! thread when a result arrives, and each line is formatted only when the
//! virtual list draws it, so a result of several megabytes opens and scrolls
//! without the whole text being made. Copy all is the one place the whole
//! text is built.
//!
//! The bar above the lines has the search field (Enter goes to the next
//! match), the match count, previous and next, Fold all, Unfold all and Copy
//! all. A line that opens an object or array has a chevron that folds it.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Subscription, Task, Window, div,
    prelude::*, px,
};
use relatitor_core::query::QueryResult;
use relatitor_core::query::raw::{self, Fold, JsonDoc, LineKind};
use relatitor_core::result::group_thousands;
use relatitor_core::shell::{DatabaseId, ResultSlot};

use crate::icons::{Icon, icon};
use crate::shell::{Shell, StatusMessage};
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{MONO, SMALL};
use crate::ui::button::Button;
use crate::ui::empty_state::EmptyState;
use crate::ui::pill::PillTone;
use crate::ui::search_field::SearchField;
use crate::ui::text_input::{InputEvent, TextInput};
use crate::ui::virtual_list::{VirtualList, VirtualListState};

/// The height of one line, the mono style's line height.
pub const LINE_HEIGHT: f32 = 20.;

/// How far each level of nesting is indented.
const INDENT: f32 = 16.;

/// The width of the fold chevron's column.
const CHEVRON: f32 = 16.;

/// How many lines above a match stay in view when the list moves to it.
const MATCH_CONTEXT: usize = 3;

/// What the Raw view keeps between frames.
#[derive(Default)]
pub struct RawView {
    /// The lines of the last result, once indexed. Shared with the list's
    /// row closure, which reads it while drawing.
    doc: Option<Rc<RefCell<JsonDoc>>>,
    list: Option<VirtualListState>,
    /// Indexing the last result, on a background thread. Dropping it, when a
    /// newer result arrives, stops it.
    building: Option<Task<()>>,
    search: Option<Entity<TextInput>>,
    /// The source lines that hold the search text, in order.
    matches: Rc<Vec<usize>>,
    /// The match the list was moved to last, as an index into `matches`.
    current: usize,
    _subscriptions: Vec<Subscription>,
}

impl RawView {
    /// Whether the last result is indexed and ready to draw.
    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        self.doc.is_some()
    }

    /// The search matches as source lines, and the current one.
    #[cfg(test)]
    pub fn matches(&self) -> (&[usize], usize) {
        (&self.matches, self.current)
    }

    /// The number of lines the list shows.
    #[cfg(test)]
    pub fn line_count(&self) -> usize {
        self.list.as_ref().map_or(0, VirtualListState::count)
    }

    fn search_text(&self, cx: &gpui::App) -> String {
        self.search
            .as_ref()
            .map(|search| search.read(cx).text().to_owned())
            .unwrap_or_default()
    }
}

fn raw_view(shell: &mut Shell, id: DatabaseId) -> Option<&mut RawView> {
    shell.query.get_mut(id).map(|tab| &mut tab.views.raw)
}

/// Database `id` has a new result in `db.result()`: index its JSON on a
/// background thread. A failure or no result clears the view.
pub fn on_result(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let output = match shell.route().workspace().get(id).map(|db| db.result()) {
        Some(ResultSlot::Ready(result)) => Some(result.output.clone()),
        _ => None,
    };
    let Some(view) = raw_view(shell, id) else {
        return;
    };
    if view.search.is_none() {
        let field = SearchField::build("Search keys and values", None, cx);
        let subscription =
            cx.subscribe(
                &field,
                move |shell, input, event: &InputEvent, cx| match event {
                    InputEvent::Changed => {
                        let text = input.read(cx).text().to_owned();
                        search(shell, id, &text, cx);
                    }
                    InputEvent::Submitted => step(shell, id, 1, cx),
                },
            );
        view.search = Some(field);
        view._subscriptions.push(subscription);
    }
    view.doc = None;
    view.list = None;
    view.matches = Rc::default();
    view.current = 0;
    view.building = output.map(|output| {
        let indexing = cx.background_spawn(async move { JsonDoc::new(raw::envelope(&output)) });
        cx.spawn(async move |shell, cx| {
            let doc = indexing.await;
            shell
                .update(cx, |shell, cx| install(shell, id, doc, cx))
                .ok();
        })
    });
}

/// Puts an indexed result in the view, and finds the search text in it.
fn install(shell: &mut Shell, id: DatabaseId, doc: JsonDoc, cx: &mut Context<Shell>) {
    let Some(view) = raw_view(shell, id) else {
        return;
    };
    view.list = Some(VirtualListState::fixed(doc.line_count(), px(LINE_HEIGHT)));
    view.doc = Some(Rc::new(RefCell::new(doc)));
    view.building = None;
    let text = view.search_text(cx);
    search(shell, id, &text, cx);
    cx.notify();
}

/// Finds `text` and moves to the first match.
fn search(shell: &mut Shell, id: DatabaseId, text: &str, cx: &mut Context<Shell>) {
    let Some(view) = raw_view(shell, id) else {
        return;
    };
    let Some(doc) = &view.doc else {
        return;
    };
    view.matches = Rc::new(doc.borrow().find(text.trim()));
    view.current = 0;
    show_current(view);
    cx.notify();
}

/// Moves `by` matches on, wrapping round at either end.
fn step(shell: &mut Shell, id: DatabaseId, by: isize, cx: &mut Context<Shell>) {
    let Some(view) = raw_view(shell, id) else {
        return;
    };
    let count = view.matches.len();
    if count == 0 {
        return;
    }
    view.current = (view.current as isize + by).rem_euclid(count as isize) as usize;
    show_current(view);
    cx.notify();
}

/// Unfolds what hides the current match and scrolls it into view.
fn show_current(view: &mut RawView) {
    let (Some(doc), Some(list)) = (&view.doc, &mut view.list) else {
        return;
    };
    let Some(&source) = view.matches.get(view.current) else {
        return;
    };
    let mut doc = doc.borrow_mut();
    let visible = doc.reveal(source);
    list.set_count(doc.line_count());
    list.scroll_to(visible.saturating_sub(MATCH_CONTEXT));
}

/// Changes the folds with `change`, and the list's length with them.
fn refold(
    shell: &mut Shell,
    id: DatabaseId,
    cx: &mut Context<Shell>,
    change: impl FnOnce(&mut JsonDoc),
) {
    let Some(view) = raw_view(shell, id) else {
        return;
    };
    let (Some(doc), Some(list)) = (&view.doc, &mut view.list) else {
        return;
    };
    let mut doc = doc.borrow_mut();
    change(&mut doc);
    list.set_count(doc.line_count());
    cx.notify();
}

/// Folds or unfolds the container visible line `visible` opens.
pub(super) fn toggle_fold(
    shell: &mut Shell,
    id: DatabaseId,
    visible: usize,
    cx: &mut Context<Shell>,
) {
    refold(shell, id, cx, |doc| {
        doc.toggle_fold(visible);
    });
}

/// Puts the whole JSON on the clipboard and says so on the status bar.
pub(super) fn copy_all(shell: &mut Shell, id: DatabaseId, cx: &mut Context<Shell>) {
    let Some(text) = shell
        .query
        .get(id)
        .and_then(|tab| tab.views.raw.doc.as_ref())
        .map(|doc| doc.borrow().to_pretty_string())
    else {
        return;
    };
    let message = StatusMessage {
        text: format!("Copied the result's JSON, {}", size_text(text.len())).into(),
        icon: Icon::Copy,
        tone: PillTone::Neutral,
    };
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    shell.update_status_bar(cx, |bar| bar.set_global_message(Some(message)));
}

/// A size in bytes, in words: `812 bytes`, `14 KB`, `5.2 MB`.
fn size_text(bytes: usize) -> String {
    const KB: f64 = 1_000.;
    const MB: f64 = 1_000_000.;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{} KB", (b / KB).round())
    } else if bytes == 1 {
        "1 byte".into()
    } else {
        format!("{bytes} bytes")
    }
}

/// The match count beside the search field: `3 of 17`, `No matches`, or
/// nothing while the field is empty.
fn match_text(searching: bool, matches: usize, current: usize) -> String {
    match (searching, matches) {
        (false, _) => String::new(),
        (true, 0) => "No matches".into(),
        (true, n) => format!("{} of {}", group_thousands(current + 1), group_thousands(n)),
    }
}

/// The colour of a line's value part (ADR-0016: role tokens only).
fn value_colour(kind: LineKind, theme: &Theme) -> gpui::Rgba {
    match kind {
        LineKind::String | LineKind::Number | LineKind::Literal => theme.note,
        LineKind::Summary => theme.muted,
        LineKind::Bracket => theme.text,
    }
}

/// `element` with a debug selector, for the tests.
fn tagged(selector: &'static str, element: impl IntoElement) -> gpui::Div {
    div().debug_selector(move || selector.into()).child(element)
}

pub fn render(
    shell: &Shell,
    id: DatabaseId,
    _result: &QueryResult,
    _window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let Some(view) = shell.query.get(id).map(|tab| &tab.views.raw) else {
        return div().into_any_element();
    };
    let (Some(doc), Some(list)) = (&view.doc, &view.list) else {
        return crate::shell::pages::placeholder(
            EmptyState::new(Icon::Code, "Preparing the JSON…")
                .message("The result is being indexed line by line."),
        );
    };
    let theme = cx.theme().clone();
    let searching = !view.search_text(cx).trim().is_empty();
    let count = view.matches.len();

    // Shrink the field first. If the buttons would squeeze it past a
    // usable width, wrap the document actions together onto another row.
    let find = div()
        .flex()
        .flex_1()
        .min_w(px(270.))
        .items_center()
        .gap(px(6.))
        .when_some(view.search.clone(), |this, search| {
            this.child(
                tagged("raw-search", search)
                    .flex_1()
                    .min_w_0()
                    .max_w(px(260.)),
            )
        })
        .child(
            SMALL
                .apply(div())
                .debug_selector(|| "raw-match-count".into())
                .min_w(px(72.))
                .text_color(theme.muted)
                .child(match_text(searching, count, view.current)),
        )
        .child(tagged(
            "raw-previous",
            Button::icon_only("raw-previous", Icon::ChevronLeft, "Previous match")
                .disabled(count == 0)
                .on_click(cx.listener(move |shell, _, _, cx| step(shell, id, -1, cx))),
        ))
        .child(tagged(
            "raw-next",
            Button::icon_only("raw-next", Icon::ChevronRight, "Next match")
                .disabled(count == 0)
                .on_click(cx.listener(move |shell, _, _, cx| step(shell, id, 1, cx))),
        ));
    let actions = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(tagged(
            "raw-fold-all",
            Button::new("raw-fold-all", "Fold all").on_click(
                cx.listener(move |shell, _, _, cx| refold(shell, id, cx, JsonDoc::fold_all)),
            ),
        ))
        .child(tagged(
            "raw-unfold-all",
            Button::new("raw-unfold-all", "Unfold all").on_click(
                cx.listener(move |shell, _, _, cx| refold(shell, id, cx, JsonDoc::unfold_all)),
            ),
        ))
        .child(tagged(
            "raw-copy-all",
            Button::new("raw-copy-all", "Copy all")
                .icon(Icon::Copy)
                .on_click(cx.listener(move |shell, _, _, cx| copy_all(shell, id, cx))),
        ));
    let bar = div()
        .debug_selector(|| "raw-bar".into())
        .flex_none()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .border_b_1()
        .border_color(theme.line)
        .child(find)
        .child(actions);

    let doc = doc.clone();
    let matches = view.matches.clone();
    let current = matches.get(view.current).copied();
    let shell_entity = cx.entity().downgrade();
    let lines = VirtualList::new("raw-lines", list, move |ix, _window, cx| {
        let doc = doc.borrow();
        if ix >= doc.line_count() {
            return div().into_any_element();
        }
        let line = doc.line(ix);
        let theme = cx.theme();
        let found = matches.binary_search(&line.source).is_ok();
        let chevron = match line.fold {
            Some(fold) => {
                let shell_entity = shell_entity.clone();
                div()
                    .id(("raw-fold", line.source))
                    .debug_selector(move || format!("raw-fold-{}", line.source))
                    .size(px(CHEVRON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(theme.muted)
                    .hover(|this| this.text_color(theme.text))
                    .child(
                        icon(if fold == Fold::Open {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        })
                        .size(px(12.)),
                    )
                    .on_click(move |_, _, cx| {
                        shell_entity
                            .update(cx, |shell, cx| toggle_fold(shell, id, ix, cx))
                            .ok();
                    })
                    .into_any_element()
            }
            None => div().w(px(CHEVRON)).flex_none().into_any_element(),
        };
        MONO.apply(div())
            .h(px(LINE_HEIGHT))
            .w_full()
            .flex()
            .items_center()
            .pl(px(8. + INDENT * line.depth as f32))
            .pr(px(12.))
            .whitespace_nowrap()
            .when(found, |this| this.bg(theme.select_wash))
            .when(current == Some(line.source), |this| {
                this.border_1().border_color(theme.select)
            })
            .child(chevron)
            .when_some(line.key, |this, key| {
                this.child(div().flex_none().text_color(theme.accent).child(key))
            })
            .child(
                div()
                    .flex_none()
                    .text_color(value_colour(line.kind, theme))
                    .child(line.value),
            )
            .into_any_element()
    });

    div()
        .debug_selector(|| "raw-view".into())
        .size_full()
        .flex()
        .flex_col()
        .bg(theme.ground)
        .child(bar)
        .child(
            div()
                .debug_selector(|| "raw-lines".into())
                .flex_1()
                .min_h_0()
                .child(lines),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests;
