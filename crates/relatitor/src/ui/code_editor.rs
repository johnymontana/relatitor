//! The Cypher editor: multi-line text with highlighting, line numbers, bracket
//! matching, auto-indent, comment toggling, find, undo and redo, and the
//! engine's syntax errors underlined where it reports them (issue #21).
//!
//! ```ignore
//! let editor = cx.new(|cx| CodeEditor::new(cx).with_text("MATCH (n) RETURN n LIMIT 25"));
//! cx.subscribe(&editor, |this, editor, event: &EditorEvent, cx| match event {
//!     EditorEvent::Changed => this.statement_changed(cx),
//!     EditorEvent::Run => this.run(editor.read(cx).text(), cx),
//! })
//! .detach();
//! // In render:
//! div().child(editor.clone())
//! ```
//!
//! It is a GPUI element, not a field in a web page, so copy, paste, undo and
//! input methods go through GPUI and the platform's input handler, as in
//! [`text_input`](super::text_input). Every key it binds is in its own key
//! context, [`CONTEXT`] (ADR-0010). Tab indents while the editor has the focus;
//! Escape then Tab moves the focus on. Run (Cmd-Enter, Ctrl-Enter off macOS) is
//! a global command shortcut in the action registry; only the editor handles it,
//! so it acts only while an editor has the focus. It emits [`EditorEvent::Run`]
//! and runs nothing itself.
//!
//! Query wraps long lines by default using GPUI’s font metrics. The source
//! stays unchanged. With wrapping off, a long line scrolls sideways under
//! a fixed gutter. Moving the caret keeps it in view, a mainly sideways
//! wheel or trackpad scroll moves the text, and up and down stay with the
//! editor's vertical scroll (issue #170).
//!
//! The highlighting comes from `relatitor_core::cypher::tokenize`, which is for
//! display only. The editor never builds Cypher; it holds the text.
//!
//! Completion (issue #22) is in [`complete`]: a list under the word being
//! typed, from a source the owner pushes in with
//! [`CodeEditor::set_completion_source`].

mod actions;
mod buffer;
mod comment;
mod complete;
mod element;
mod find;
mod history;
mod indent;

use std::ops::Range;
use std::time::Instant;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, Point, ScrollEvent, ScrollHandle, ShapedLine, Subscription, UTF16Selection, Window,
    actions, div, point, prelude::*, px, size,
};
use relatitor_core::cypher::{DisplayRows, ErrorPosition, Token, tokenize};

pub use actions::{register_actions, registered_key_bindings};
pub use complete::{
    AcceptCompletion, COMPLETING_CONTEXT, CloseCompletion, CompletionNext, CompletionPrevious,
    ShowCompletions, preview_list,
};
pub use element::token_colour;

use crate::icons::{Icon, icon};
use crate::theme::ActiveTheme;
use crate::typography::{MONO, SMALL};

use super::text_input::{InputEvent, TextInput};
pub(super) use buffer::Change;
use buffer::EditorBuffer;
pub(super) use history::{Edit, UndoStack};
use indent::LineEdit;

actions!(
    code_editor,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Newline,
        Indent,
        Outdent,
        Undo,
        Redo,
        Copy,
        Cut,
        Paste,
        ToggleComment,
        Find,
        FindNext,
        FindPrevious,
        CloseFind,
        /// Run the statement in the editor: emits [`EditorEvent::Run`].
        RunStatement,
        ShowCharacterPalette,
    ]
);

/// The key context of the editor's text.
pub const CONTEXT: &str = "CodeEditor";

/// The key context of the editor's find row.
pub const FIND_CONTEXT: &str = "CodeEditorFind";

/// Space above the first line and below the last, in logical pixels.
const PADDING_Y: f32 = 8.;

/// How many characters of room the caret keeps from the text area's left and
/// right edges when it moves, and past the end of the longest line.
const REVEAL_MARGIN_CHARS: f32 = 2.;

/// `keys` with the platform's command modifier: Cmd on macOS, Ctrl elsewhere.
macro_rules! command {
    ($keys:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $keys)
        } else {
            concat!("ctrl-", $keys)
        }
    };
}

/// The editor's keys, each in its own key context (ADR-0010). Run and Show
/// completions are not here: they are in the action registry
/// ([`register_actions`]).
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    let find = Some(FIND_CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("shift-backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("shift-up", SelectUp, context),
        KeyBinding::new("shift-down", SelectDown, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("enter", Newline, context),
        KeyBinding::new("shift-enter", Newline, context),
        KeyBinding::new("tab", Indent, context),
        KeyBinding::new("shift-tab", Outdent, context),
        KeyBinding::new("escape", CloseFind, context),
        KeyBinding::new(command!("a"), SelectAll, context),
        KeyBinding::new(command!("z"), Undo, context),
        KeyBinding::new(command!("c"), Copy, context),
        KeyBinding::new(command!("x"), Cut, context),
        KeyBinding::new(command!("v"), Paste, context),
        KeyBinding::new(command!("/"), ToggleComment, context),
        KeyBinding::new(command!("f"), Find, context),
        KeyBinding::new(command!("g"), FindNext, context),
        KeyBinding::new(command!("shift-g"), FindPrevious, context),
        KeyBinding::new("shift-enter", FindPrevious, find),
        KeyBinding::new("escape", CloseFind, find),
        KeyBinding::new(command!("g"), FindNext, find),
        KeyBinding::new(command!("shift-g"), FindPrevious, find),
    ];
    if cfg!(target_os = "macos") {
        bindings.extend([
            KeyBinding::new("cmd-shift-z", Redo, context),
            KeyBinding::new("cmd-left", Home, context),
            KeyBinding::new("cmd-right", End, context),
            KeyBinding::new("cmd-shift-left", SelectHome, context),
            KeyBinding::new("cmd-shift-right", SelectEnd, context),
            KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
        ]);
    } else {
        bindings.extend([
            KeyBinding::new("ctrl-shift-z", Redo, context),
            KeyBinding::new("ctrl-y", Redo, context),
            KeyBinding::new("f3", FindNext, context),
            KeyBinding::new("shift-f3", FindPrevious, context),
            KeyBinding::new("f3", FindNext, find),
            KeyBinding::new("shift-f3", FindPrevious, find),
        ]);
    }
    // Completion. The list's keys come last, so they win over the editor's
    // own for the same keys while the list is open (`completing`). The keys
    // that open it are in the action registry ([`register_actions`]).
    let completing = Some(COMPLETING_CONTEXT);
    bindings.extend([
        KeyBinding::new("down", CompletionNext, completing),
        KeyBinding::new("up", CompletionPrevious, completing),
        KeyBinding::new("tab", AcceptCompletion, completing),
        KeyBinding::new("enter", AcceptCompletion, completing),
        KeyBinding::new("escape", CloseCompletion, completing),
    ]);
    bindings
}

/// What the editor tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed.
    Changed,
    /// Run was asked for (Cmd-Enter while the editor has the focus).
    Run,
}

/// An error the engine reported in the statement, shown underlined at its
/// position with the message beside the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError {
    pub position: ErrorPosition,
    pub message: String,
}

/// What the last paint laid out, for the pointer and the input method.
#[derive(Clone)]
struct Layout {
    /// The element's bounds in the window.
    bounds: Bounds<Pixels>,
    /// Where the text area starts, after the gutter. The text is drawn from
    /// `text_left - scroll_x`.
    text_left: Pixels,
    /// How far the text was scrolled sideways.
    scroll_x: Pixels,
    /// The width the text needs: the longest line, with room for the caret.
    content_width: Pixels,
    line_height: Pixels,
    /// Each visual row and its original source range.
    rows: DisplayRows,
    lines: Vec<ShapedLine>,
}

impl Layout {
    /// Where the text starts in the window, after the sideways scroll.
    fn text_origin_x(&self) -> Pixels {
        self.text_left - self.scroll_x
    }

    /// The furthest the text can scroll sideways.
    fn max_scroll_x(&self) -> Pixels {
        max_scroll_x(self.content_width, self.bounds.right() - self.text_left)
    }
}

/// The furthest text `content_width` wide can scroll in a text area
/// `visible_width` wide.
fn max_scroll_x(content_width: Pixels, visible_width: Pixels) -> Pixels {
    (content_width - visible_width.max(px(0.))).max(px(0.))
}

/// The sideways scroll that keeps a caret at `caret_x` (from the start of the
/// text) in a text area `visible_width` wide, at least `margin` from either
/// edge, moving as little as it can from `scroll_x`. The caller clamps it.
fn reveal_x(scroll_x: Pixels, caret_x: Pixels, visible_width: Pixels, margin: Pixels) -> Pixels {
    if caret_x < scroll_x + margin {
        caret_x - margin
    } else if caret_x > scroll_x + visible_width - margin {
        caret_x - visible_width + margin
    } else {
        scroll_x
    }
}

/// The find row's state.
#[derive(Default)]
struct FindState {
    open: bool,
    matches: Vec<Range<usize>>,
    current: Option<usize>,
}

/// The Cypher editor. See the module documentation.
pub struct CodeEditor {
    focus_handle: FocusHandle,
    buffer: EditorBuffer,
    history: UndoStack,
    tokens: Vec<Token>,
    syntax_errors: Vec<SyntaxError>,
    yaml: bool,
    json_properties: bool,
    find: FindState,
    find_input: Entity<TextInput>,
    layout: Option<Layout>,
    /// Vertical scrolling.
    scroll: ScrollHandle,
    /// How far the text is scrolled sideways, 0 or more. Kept in range when
    /// the editor is drawn.
    scroll_x: Pixels,
    /// The caret moved: the next paint scrolls sideways to show it, once the
    /// lines are shaped.
    pending_reveal: bool,
    max_lines: Option<usize>,
    wrap: bool,
    expanded: bool,
    is_selecting: bool,
    /// Escape was the last key: the next Tab moves the focus on.
    tab_leaves: bool,
    /// The completion list and its source (issue #22).
    completion: complete::CompletionState,
    _find_events: Subscription,
}

impl EventEmitter<EditorEvent> for CodeEditor {}

impl Focusable for CodeEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl CodeEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (find_input, find_events) = Self::find_field("", cx);
        Self {
            focus_handle: cx.focus_handle().tab_index(0).tab_stop(true),
            buffer: EditorBuffer::default(),
            history: UndoStack::default(),
            tokens: Vec::new(),
            syntax_errors: Vec::new(),
            yaml: false,
            json_properties: false,
            find: FindState::default(),
            find_input,
            layout: None,
            scroll: ScrollHandle::new(),
            scroll_x: px(0.),
            pending_reveal: false,
            max_lines: None,
            wrap: false,
            expanded: false,
            is_selecting: false,
            tab_leaves: false,
            completion: complete::CompletionState::default(),
            _find_events: find_events,
        }
    }

    /// Use YAML highlighting and line comments for the ontology document.
    pub fn yaml(mut self) -> Self {
        self.yaml = true;
        self.retokenize();
        self
    }

    /// A form field. Tab and Shift-Tab reach the adjacent controls.
    pub fn json_properties(mut self) -> Self {
        self.json_properties = true;
        self
    }

    fn retokenize(&mut self) {
        self.tokens = if self.yaml {
            relatitor_core::ontology::yaml::tokenize(self.text())
        } else {
            tokenize(self.text())
        };
    }

    /// Select and scroll to a byte range in the current text.
    pub fn reveal(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.buffer.set_selection(range);
        self.history.seal();
        self.scroll_to_cursor();
        cx.notify();
    }

    /// Navigate to a definition without leaving only its heading visible.
    /// Keep the viewport still if the first few lines already fit.
    pub fn reveal_definition(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        self.reveal(range, cx);
        let height = self.scroll.bounds().size.height;
        if height <= px(0.) {
            return;
        }
        let line_height = px(MONO.line_height_px());
        let line = self.buffer.line_of(self.buffer.cursor());
        let top = px(PADDING_Y) + line_height * line as f32;
        let body = (line_height * (self.buffer.line_count() - line).min(5) as f32).min(height);
        let offset = self.scroll.offset();
        if top + body > height - offset.y {
            let above = (height * 0.25).min(height - body);
            self.scroll
                .set_offset(point(offset.x, (above - top).min(px(0.))));
        }
    }

    /// Starting text, with nothing to undo.
    pub fn with_text(mut self, text: &str) -> Self {
        self.buffer = EditorBuffer::new(text);
        self.retokenize();
        self
    }

    /// Shows at most `lines` lines and scrolls the rest.
    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = Some(lines.max(1));
        self
    }

    /// Start with long lines wrapped to the available width.
    pub fn soft_wrap(mut self) -> Self {
        self.wrap = true;
        self
    }

    pub fn wraps(&self) -> bool {
        self.wrap
    }

    pub fn toggle_wrap(&mut self, cx: &mut Context<Self>) {
        self.wrap = !self.wrap;
        self.scroll_to_cursor();
        cx.notify();
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn toggle_expanded(&mut self, cx: &mut Context<Self>) {
        self.expanded = !self.expanded;
        self.scroll_to_cursor();
        cx.notify();
    }

    /// The text. Line breaks are `\n`.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }
}

// The API for completion (#22), the sidebar (#34) and running (#131, #23); until
// they land, the tests and the gallery are its only users.
#[cfg_attr(not(test), allow(dead_code))]
impl CodeEditor {
    /// Replaces all the text, as one edit that can be undone.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let all = 0..self.buffer.len();
        self.replace(Some(all), text, false, cx);
    }

    /// Replaces all the text, as one edit that can be undone, and shows it from
    /// its first character: the cursor goes to the start and the editor
    /// scrolls back to the top and the left edge. For a statement loaded from
    /// the history, a finding or a saved query (issue #268).
    pub fn set_text_at_start(&mut self, text: &str, cx: &mut Context<Self>) {
        self.set_text(text, cx);
        self.buffer.move_to(0);
        self.history.seal();
        self.scroll_x = px(0.);
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.scroll_to_cursor();
        cx.notify();
    }

    /// The cursor, as a byte offset into [`Self::text`].
    pub fn cursor(&self) -> usize {
        self.buffer.cursor()
    }

    /// The selection, as byte offsets into [`Self::text`]; empty when it is
    /// just the cursor.
    pub fn selection(&self) -> Range<usize> {
        self.buffer.selection()
    }

    /// Inserts `text` at the cursor, in place of the selection, as one edit
    /// that can be undone (completion, the sidebar).
    pub fn insert_at_cursor(&mut self, text: &str, cx: &mut Context<Self>) {
        self.replace(None, text, false, cx);
    }

    /// Shows `error` underlined at its position, or clears it. Any edit clears
    /// it too, since the position no longer holds.
    pub fn set_syntax_error(&mut self, error: Option<SyntaxError>, cx: &mut Context<Self>) {
        self.set_syntax_errors(error.into_iter().collect(), cx);
    }

    /// Underline all located problems in a document. The ontology studio
    /// supplies its own list, while Query shows the first error here.
    pub fn set_syntax_errors(&mut self, errors: Vec<SyntaxError>, cx: &mut Context<Self>) {
        self.syntax_errors = errors;
        cx.notify();
    }

    /// The syntax error shown, if any.
    pub fn syntax_error(&self) -> Option<&SyntaxError> {
        self.syntax_errors.first()
    }

    /// The caret's bounds in the window as last drawn, for a popup placed at
    /// the cursor (completion).
    pub fn cursor_bounds(&self) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let cursor = self.buffer.cursor();
        let line = layout.rows.row_of(cursor);
        let shaped = layout.lines.get(line)?;
        let x = shaped.x_for_index(cursor - layout.rows.ranges()[line].start);
        Some(Bounds::new(
            point(layout.text_origin_x() + x, line_top(layout, line)),
            size(px(1.5), layout.line_height),
        ))
    }

    /// Whether the find row is open.
    pub fn is_finding(&self) -> bool {
        self.find.open
    }

    /// The find matches, and which one is current.
    pub fn find_matches(&self) -> (&[Range<usize>], Option<usize>) {
        (&self.find.matches, self.find.current)
    }

    /// The number of edits that can be undone.
    pub fn undo_depth(&self) -> usize {
        self.history.len()
    }
}

#[cfg(test)]
impl CodeEditor {
    /// How far the text is scrolled sideways, as last drawn.
    pub(crate) fn scroll_x(&self) -> Pixels {
        self.scroll_x
    }

    /// The text area as last drawn, from the gutter's edge to the editor's
    /// right, and the width of the first line.
    pub(crate) fn drawn_text_area(&self) -> Option<(Pixels, Pixels, Pixels)> {
        let layout = self.layout.as_ref()?;
        let first = layout.lines.first()?;
        Some((layout.text_left, layout.bounds.right(), first.width))
    }
}

impl CodeEditor {
    fn find_field(query: &str, cx: &mut Context<Self>) -> (Entity<TextInput>, Subscription) {
        let input = cx.new(|cx| {
            TextInput::new(cx)
                .placeholder("Find")
                .leading_icon(Icon::Search)
                .text_value(query)
        });
        let events = cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
            InputEvent::Changed => {
                let query = input.read(cx).text().to_owned();
                this.search(&query, cx);
            }
            InputEvent::Submitted => this.step_find(true, cx),
        });
        (input, events)
    }

    // ----- Editing -------------------------------------------------------------

    /// Replaces `range`, or the composing text, or the selection, with `text`,
    /// records it for undo, and tells the owner.
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        typed: bool,
        cx: &mut Context<Self>,
    ) {
        let before = self.buffer.selection();
        let change = self.buffer.replace(range, text);
        self.record(before, change, typed, cx);
    }

    fn record(
        &mut self,
        before: Range<usize>,
        change: buffer::Change,
        typed: bool,
        cx: &mut Context<Self>,
    ) {
        if change.removed == change.inserted {
            cx.notify();
            return;
        }
        let after = self.buffer.selection();
        self.history
            .push(Edit::new(change, before, after, typed, Instant::now()));
        self.text_changed(cx);
    }

    fn apply_line_edit(&mut self, edit: LineEdit, cx: &mut Context<Self>) {
        let before = self.buffer.selection();
        let change = self.buffer.replace(Some(edit.range), &edit.text);
        self.buffer.set_selection(edit.selection);
        if edit.reversed {
            let (start, end) = (self.buffer.selection().start, self.buffer.selection().end);
            self.buffer.move_to(end);
            self.buffer.select_to(start);
        }
        self.record(before, change, false, cx);
    }

    /// After any edit. The completion list closes; typing opens it again
    /// ([`Self::completion_after_typing`]).
    fn text_changed(&mut self, cx: &mut Context<Self>) {
        self.completion.close();
        self.layout = None;
        self.retokenize();
        self.syntax_errors.clear();
        if self.find.open {
            let query = self.find_input.read(cx).text().to_owned();
            self.find.matches = find::find_all(self.buffer.text(), &query, false);
            self.find.current = None;
        }
        self.scroll_to_cursor();
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    fn edited(&mut self, window: &mut Window) {
        window.notify_text_input_changed(&self.focus_handle);
    }

    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.seal();
        self.tab_leaves = false;
        window.notify_text_selection_changed(&self.focus_handle);
        self.scroll_to_cursor();
        let kept = self.open_completion_word();
        self.completion_follow(kept, cx);
        cx.notify();
    }

    fn movement(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        step: impl FnOnce(&mut EditorBuffer),
    ) {
        step(&mut self.buffer);
        self.moved(window, cx);
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::left);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::right);
    }

    /// Prefer the next row's first column at a soft break. When moving
    /// vertically onto a short wrapped row, stop before that break so the
    /// caret cannot jump straight over the row.
    fn vertical(
        &mut self,
        direction: isize,
        select: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.wrap
            && let Some(layout) = &self.layout
            && layout.lines.len() > self.buffer.line_count()
        {
            let cursor = self.buffer.cursor();
            let row = layout.rows.row_of(cursor);
            let ranges = layout.rows.ranges();
            let x = layout.lines[row].x_for_index(cursor - ranges[row].start);
            let target = match row.checked_add_signed(direction) {
                Some(next) if next < ranges.len() => {
                    let range = &ranges[next];
                    let at = range.start + layout.lines[next].closest_index_for_x(x);
                    if at == range.end && ranges.get(next + 1).is_some_and(|r| r.start == at) {
                        self.buffer.previous_boundary(at)
                    } else {
                        at
                    }
                }
                _ if direction < 0 => 0,
                _ => self.buffer.len(),
            };
            if select {
                self.buffer.select_to(target);
            } else {
                self.buffer.move_to(target);
            }
            self.moved(window, cx);
        } else {
            self.movement(
                window,
                cx,
                match (direction < 0, select) {
                    (true, false) => EditorBuffer::up,
                    (false, false) => EditorBuffer::down,
                    (true, true) => EditorBuffer::select_up,
                    (false, true) => EditorBuffer::select_down,
                },
            );
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, false, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, false, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::select_left);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::select_right);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1, true, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1, true, window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::home);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::end);
    }

    fn select_home(&mut self, _: &SelectHome, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::select_home);
    }

    fn select_end(&mut self, _: &SelectEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::select_end);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.movement(window, cx, EditorBuffer::select_all);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_leaves = false;
        let kept = self.open_completion_word();
        let before = self.buffer.selection();
        if let Some(change) = self.buffer.backspace() {
            self.record(before, change, true, cx);
            self.edited(window);
            self.completion_follow(kept, cx);
        }
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_leaves = false;
        let kept = self.open_completion_word();
        let before = self.buffer.selection();
        if let Some(change) = self.buffer.delete() {
            self.record(before, change, true, cx);
            self.edited(window);
            self.completion_follow(kept, cx);
        }
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_leaves = false;
        let text = indent::newline(&self.buffer);
        self.replace(None, &text, false, cx);
        self.edited(window);
    }

    fn indent(&mut self, _: &Indent, window: &mut Window, cx: &mut Context<Self>) {
        if self.json_properties || std::mem::take(&mut self.tab_leaves) {
            // Escape, then Tab: let the focus scope move the focus on.
            cx.propagate();
            return;
        }
        if self.buffer.selection().is_empty() {
            let spaces = indent::tab_spaces(&self.buffer);
            self.replace(None, spaces, false, cx);
        } else {
            self.apply_line_edit(indent::indent(&self.buffer), cx);
        }
        self.edited(window);
    }

    fn outdent(&mut self, _: &Outdent, window: &mut Window, cx: &mut Context<Self>) {
        if self.json_properties || std::mem::take(&mut self.tab_leaves) {
            cx.propagate();
            return;
        }
        if let Some(edit) = indent::outdent(&self.buffer) {
            self.apply_line_edit(edit, cx);
            self.edited(window);
        }
    }

    fn toggle_comment(&mut self, _: &ToggleComment, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) =
            comment::toggle_comment(&self.buffer, if self.yaml { "# " } else { "// " })
        {
            self.apply_line_edit(edit, cx);
            self.edited(window);
        }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.undo_one(cx) {
            self.edited(window);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.redo_one(cx) {
            self.edited(window);
        }
    }

    /// Undoes the last edit; false when there is none.
    fn undo_one(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self.history.undo() else {
            return false;
        };
        self.buffer
            .replace(Some(edit.inserted_range()), &edit.removed);
        self.buffer.set_selection(edit.selection_before);
        self.text_changed(cx);
        true
    }

    /// Redoes the last undone edit; false when there is none.
    fn redo_one(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(edit) = self.history.redo() else {
            return false;
        };
        self.buffer
            .replace(Some(edit.removed_range()), &edit.inserted);
        self.buffer.set_selection(edit.selection_after);
        self.text_changed(cx);
        true
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let selected = self.buffer.selected_text();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected.to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.buffer.selected_text().to_owned();
        if !selected.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            self.replace(None, "", false, cx);
            self.edited(window);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.history.seal();
            self.replace(None, &text, false, cx);
            self.edited(window);
        }
    }

    fn run(&mut self, _: &RunStatement, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EditorEvent::Run);
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    // ----- Find ----------------------------------------------------------------

    fn open_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.buffer.selected_text();
        if !selected.is_empty() && !selected.contains('\n') {
            // Start from the selected text.
            let query = selected.to_owned();
            let (input, events) = Self::find_field(&query, cx);
            self.find_input = input;
            self._find_events = events;
            self.find.open = true;
            self.search(&query, cx);
        } else {
            self.find.open = true;
            let query = self.find_input.read(cx).text().to_owned();
            self.search(&query, cx);
        }
        window.focus(&self.find_input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Finds `query`, and makes the first match from the selection current.
    fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        self.find.matches = find::find_all(self.buffer.text(), query, false);
        self.find.current = find::next_from(&self.find.matches, self.buffer.selection().start);
        self.show_current_match();
        cx.notify();
    }

    /// Moves to the next match, or the previous one.
    fn step_find(&mut self, forward: bool, cx: &mut Context<Self>) {
        let selection = self.buffer.selection();
        self.find.current = if forward {
            find::next_from(&self.find.matches, selection.end)
        } else {
            find::previous_from(&self.find.matches, selection.start)
        };
        self.show_current_match();
        cx.notify();
    }

    fn show_current_match(&mut self) {
        if let Some(found) = self.find.current.and_then(|i| self.find.matches.get(i)) {
            self.buffer.set_selection(found.clone());
            self.history.seal();
            self.scroll_to_cursor();
        }
    }

    fn find_next(&mut self, _: &FindNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.find.open {
            self.step_find(true, cx);
        }
    }

    fn find_previous(&mut self, _: &FindPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.find.open {
            self.step_find(false, cx);
        }
    }

    fn close_find(&mut self, _: &CloseFind, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.open {
            self.find = FindState::default();
            window.focus(&self.focus_handle, cx);
            cx.notify();
        } else {
            // Escape with nothing to close: the next Tab leaves the editor, and
            // Escape goes on to an enclosing popover or dialog.
            self.tab_leaves = true;
            cx.propagate();
        }
    }

    // ----- Pointer -------------------------------------------------------------

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let offset = self.offset_for_position(event.position);
        if event.click_count == 2 {
            let word = self.buffer.word_at(offset);
            self.buffer.set_selection(word);
        } else if event.click_count >= 3 {
            let line = self.buffer.line_range(self.buffer.line_of(offset));
            self.buffer.set_selection(line);
        } else if event.modifiers.shift {
            self.buffer.select_to(offset);
            self.is_selecting = true;
        } else {
            self.buffer.move_to(offset);
            self.is_selecting = true;
        }
        self.moved(window, cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.buffer
                .select_to(self.offset_for_position(event.position));
            self.moved(window, cx);
        }
    }

    /// The text offset under `position` (window coordinates), as last drawn.
    fn offset_for_position(&self, position: Point<Pixels>) -> usize {
        let Some(layout) = self.layout.as_ref() else {
            return self.buffer.cursor();
        };
        let line = line_at(layout, position.y, layout.lines.len());
        let range = &layout.rows.ranges()[line];
        // Over the gutter counts as the first column in view.
        let x = position.x.max(layout.text_left) - layout.text_origin_x();
        if x <= px(0.) {
            return range.start;
        }
        let index = layout
            .lines
            .get(line)
            .map_or(0, |shaped| shaped.closest_index_for_x(x));
        (range.start + index).min(range.end)
    }

    /// A mainly sideways scroll moves the text sideways and goes no further, so
    /// a vertical scroller around the editor does not move too. A mainly
    /// vertical one is left to the text area's vertical scroll.
    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(MONO.line_height_px()));
        if delta.x.abs() <= delta.y.abs() {
            return;
        }
        let max = self.layout.as_ref().map_or(px(0.), Layout::max_scroll_x);
        let next = (self.scroll_x - delta.x).max(px(0.)).min(max);
        if next != self.scroll_x {
            self.scroll_x = next;
            cx.notify();
        }
        cx.stop_propagation();
    }

    /// Scrolls so the cursor's line shows, when the editor scrolls at all, and
    /// asks the next paint to bring the caret into view sideways.
    fn scroll_to_cursor(&mut self) {
        self.pending_reveal = true;
        // The wrapped row is known only after measurement at the new width.
        if self.wrap {
            return;
        }
        let viewport = self.scroll.bounds();
        if viewport.size.height <= px(0.) {
            return;
        }
        let line_height = px(MONO.line_height_px());
        let line = self.buffer.line_of(self.buffer.cursor());
        let top = px(PADDING_Y) + line_height * line as f32;
        let bottom = top + line_height;
        let offset = self.scroll.offset();
        let scrolled = -offset.y;
        if top < scrolled {
            self.scroll.set_offset(point(offset.x, -top));
        } else if bottom > scrolled + viewport.size.height {
            self.scroll
                .set_offset(point(offset.x, -(bottom - viewport.size.height)));
        }
    }
}

/// The top of `line` in the window.
fn line_top(layout: &Layout, line: usize) -> Pixels {
    layout.bounds.top() + px(PADDING_Y) + layout.line_height * line as f32
}

/// The line under window `y`, limited to the lines there are.
fn line_at(layout: &Layout, y: Pixels, line_count: usize) -> usize {
    let from_top = y - layout.bounds.top() - px(PADDING_Y);
    if from_top <= px(0.) {
        return 0;
    }
    ((from_top / layout.line_height).floor() as usize).min(line_count.saturating_sub(1))
}

impl EntityInputHandler for CodeEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.range_from_utf16(&range_utf16);
        actual_range.replace(self.buffer.range_to_utf16(&range));
        Some(self.buffer.text()[range].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.buffer.range_to_utf16(&self.buffer.selection()),
            reversed: self.buffer.is_reversed(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.buffer.range_from_utf16(&range_utf16);
        self.buffer.set_selection(range);
        self.moved(window, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.buffer.len_utf16())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.buffer
            .marked()
            .map(|range| self.buffer.range_to_utf16(&range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.unmark();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        true
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_leaves = false;
        let kept = self.open_completion_word();
        let range = range_utf16.map(|range| self.buffer.range_from_utf16(&range));
        self.replace(range, new_text, true, cx);
        self.edited(window);
        self.completion_after_typing(kept, new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_leaves = false;
        let range = range_utf16.map(|range| self.buffer.range_from_utf16(&range));
        // The selection is given in UTF-16 relative to the new text.
        let selected = new_selected_range_utf16.map(|selected| {
            buffer::offset_from_utf16(new_text, selected.start)
                ..buffer::offset_from_utf16(new_text, selected.end)
        });
        let before = self.buffer.selection();
        let change = self.buffer.replace_and_mark(range, new_text, selected);
        self.record(before, change, true, cx);
        self.edited(window);
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.buffer.range_from_utf16(&range_utf16);
        let line = layout.rows.row_of(range.start);
        let line_range = &layout.rows.ranges()[line];
        let shaped = layout.lines.get(line)?;
        let start = shaped.x_for_index(range.start - line_range.start);
        let end = shaped.x_for_index(range.end.min(line_range.end) - line_range.start);
        let top = line_top(layout, line);
        let left = layout.text_origin_x();
        Some(Bounds::from_corners(
            point(left + start, top),
            point(left + end.max(start), top + layout.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        let offset = self.offset_for_position(point);
        Some(self.buffer.offset_to_utf16(offset))
    }
}

impl Render for CodeEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let focused = self.focus_handle.is_focused(window);
        if !focused {
            // The list belongs to typing in the editor: it closes when the
            // focus goes elsewhere.
            self.completion.close();
        }
        let line_height = MONO.line_height_px();
        let key_context = if self.completion.is_open() {
            complete::KEY_CONTEXT_COMPLETING
        } else {
            CONTEXT
        };
        let text_area = div()
            .id("code-editor-text")
            .role(gpui::Role::MultilineTextInput)
            .aria_label(if self.json_properties {
                "Properties (JSON object)"
            } else if self.yaml {
                "Ontology YAML"
            } else {
                "Cypher editor"
            })
            .when(window.is_a11y_active(), |el| {
                el.aria_value(self.text().to_owned())
            })
            .when(self.yaml, |area| area.flex_1().min_h_0())
            .key_context(key_context)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .w_full()
            .when_some(self.max_lines, |this, lines| {
                if self.expanded {
                    // Leave the lower part of the Query tab for Params and results.
                    this.h((window.viewport_size().height * 0.21)
                        .max(px(lines as f32 * line_height + 2. * PADDING_Y)))
                } else {
                    this.max_h(px(lines as f32 * line_height + 2. * PADDING_Y))
                }
            })
            .overflow_y_scroll()
            // A sideways delta is the editor's own (`on_scroll`); without this,
            // the vertical scroll would turn it into an up or down move.
            .restrict_scroll_to_axis()
            .track_scroll(&self.scroll)
            .on_scroll(cx.listener(Self::on_scroll))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::toggle_comment))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::open_find))
            .on_action(cx.listener(Self::run))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::show_completions))
            .on_action(cx.listener(Self::completion_next))
            .on_action(cx.listener(Self::completion_previous))
            .on_action(cx.listener(Self::accept_completion))
            .on_action(cx.listener(Self::close_completion))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(element::EditorElement {
                editor: cx.entity(),
                focused,
            });

        let find_row = self.find.open.then(|| {
            let count = match (self.find.matches.len(), self.find.current) {
                (0, _) => "No matches".to_owned(),
                (total, Some(current)) => format!("{} of {total}", current + 1),
                (total, None) => format!("{total} matches"),
            };
            div()
                .key_context(FIND_CONTEXT)
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .py_1()
                .border_b_1()
                .border_color(theme.line)
                .bg(theme.raised)
                .child(div().w(px(240.)).child(self.find_input.clone()))
                .child(SMALL.apply(div()).text_color(theme.text).child(count))
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child("Enter next · Shift-Enter previous · Esc closes"),
                )
        });

        let error_row = self
            .syntax_errors
            .first()
            .filter(|_| !self.yaml)
            .map(|error| {
                let first = error.message.lines().next().unwrap_or_default();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .border_t_1()
                    .border_color(theme.line)
                    .text_color(theme.danger)
                    .child(icon(Icon::Warning).size(px(14.)))
                    .child(SMALL.apply(div()).child(format!(
                        "Line {}, column {}: {first}",
                        error.position.line, error.position.column
                    )))
            });

        MONO.apply(div())
            .flex()
            .flex_col()
            .when(self.yaml, |area| area.flex_1().min_h_0())
            .w_full()
            .bg(theme.ground)
            .text_color(theme.text)
            .border_1()
            .border_color(if focused {
                theme.accent
            } else {
                theme.line_strong
            })
            .rounded(px(6.))
            .overflow_hidden()
            .on_action(cx.listener(Self::find_next))
            .on_action(cx.listener(Self::find_previous))
            .on_action(cx.listener(Self::close_find))
            .children(find_row)
            .child(text_area)
            .children(error_row)
    }
}

#[cfg(test)]
mod tests;
