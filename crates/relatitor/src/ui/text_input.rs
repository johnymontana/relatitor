//! A text input, built on GPUI's platform input handler so that input
//! methods, dead keys and the character palette work.
//!
//! ```ignore
//! let name = cx.new(|cx| TextInput::new(cx).placeholder("Property name"));
//! cx.subscribe(&name, |this, input, event: &InputEvent, cx| match event {
//!     InputEvent::Changed => this.name_changed(input.read(cx).text(), cx),
//!     InputEvent::Submitted => this.save(cx),
//! })
//! .detach();
//! // In render:
//! div().child(name.clone())
//! ```
//!
//! The input is an entity: it owns its text, selection and focus handle. It is a
//! tab stop. Its keys (arrows, Backspace, Delete, Home, End, Enter, Escape and the
//! clipboard shortcuts) are bound in the `TextInput` key context only (ADR-0010).
//! Enter emits [`InputEvent::Submitted`] or inserts a newline in multiline mode.
//! A clearable input (the search field) empties on Escape.

mod buffer;
mod multiline;

use std::ops::Range;

use gpui::{
    App, Bounds, Context, CursorStyle, ElementId, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, GlobalElementId, Hsla, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, ShapedLine,
    SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div, fill,
    point, prelude::*, px, relative, size,
};

pub use buffer::TextBuffer;

use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme, mix, with_alpha};
use crate::typography::{BODY, MONO};

use super::code_editor::{Change, Edit, UndoStack};
use super::interaction::{Interaction, Look, focus_ring};
use super::text_clipboard;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        Up,
        Down,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        Submit,
        Clear,
        Paste,
        Cut,
        Copy,
        Undo,
        Redo,
        ShowCharacterPalette,
    ]
);

/// The key context of a text input.
pub const CONTEXT: &str = "TextInput";

/// A clipboard or selection shortcut: Cmd with `key` on macOS, Ctrl elsewhere.
macro_rules! command {
    ($key:literal) => {
        if cfg!(target_os = "macos") {
            concat!("cmd-", $key)
        } else {
            concat!("ctrl-", $key)
        }
    };
}

/// The input's keys, bound in its own context (ADR-0010).
pub fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("enter", Submit, context),
        KeyBinding::new("escape", Clear, context),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, context),
    ];
    let multiline = Some("TextInput && multiline");
    bindings.extend([
        KeyBinding::new("up", Up, multiline),
        KeyBinding::new("down", Down, multiline),
        KeyBinding::new("shift-up", SelectUp, multiline),
        KeyBinding::new("shift-down", SelectDown, multiline),
        KeyBinding::new("shift-enter", Submit, multiline),
    ]);
    bindings.extend(editing_keys(CONTEXT));
    bindings
}

/// On macOS GraphPage uses the same six actions in its own key context.
pub(crate) fn editing_keys(context: &'static str) -> Vec<KeyBinding> {
    let context = Some(context);
    vec![
        KeyBinding::new(command!("a"), SelectAll, context),
        KeyBinding::new(command!("v"), Paste, context),
        KeyBinding::new(command!("c"), Copy, context),
        KeyBinding::new(command!("x"), Cut, context),
        KeyBinding::new(command!("z"), Undo, context),
        KeyBinding::new(command!("shift-z"), Redo, context),
    ]
}

/// What a text input tells its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    /// The text changed or a multiline input finished composing it.
    Changed,
    /// Enter was pressed in a single-line input.
    Submitted,
}

/// The height of an input, in logical pixels.
pub const HEIGHT: f32 = 28.;

/// The colours of the input's box in `state`.
pub fn field_look(state: Interaction, theme: &Theme) -> Look {
    let rest = Look::new(theme.deep, theme.text, theme.line_strong);
    match state {
        Interaction::Rest => rest,
        Interaction::Hover => Look {
            border: theme.muted,
            ..rest
        },
        Interaction::Pressed => Look {
            background: mix(theme.deep, theme.text, 0.04),
            border: theme.accent,
            ..rest
        },
        Interaction::Focused => Look {
            border: theme.accent,
            ..rest
        }
        .focused(),
        Interaction::Disabled => rest.disabled(),
    }
}

/// A text input. See the module documentation.
pub struct TextInput {
    focus_handle: FocusHandle,
    buffer: TextBuffer,
    history: UndoStack,
    placeholder: SharedString,
    leading_icon: Option<Icon>,
    /// A shortcut shown at the end while the input is empty, such as `⌘K`.
    hint: Option<SharedString>,
    /// Shows a clear button when there is text, and Escape empties the input.
    clearable: bool,
    /// ASCII credential input. Never shape, copy or return the key to the platform.
    masked: bool,
    mono: bool,
    disabled: bool,
    read_only: bool,
    preview: Option<Interaction>,
    wrapped: Option<multiline::Wrapped>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_index(0).tab_stop(true),
            buffer: TextBuffer::default(),
            history: UndoStack::default(),
            placeholder: SharedString::default(),
            leading_icon: None,
            hint: None,
            clearable: false,
            masked: false,
            mono: false,
            disabled: false,
            read_only: false,
            preview: None,
            wrapped: None,
            last_layout: None,
            last_bounds: None,
            is_selecting: false,
        }
    }

    /// Grow to six visual lines, then scroll vertically. Enter inserts a newline.
    pub fn multiline(mut self) -> Self {
        self.buffer.multiline = true;
        self.wrapped = Some(multiline::Wrapped::default());
        self
    }

    pub fn composing(&self) -> bool {
        self.buffer.marked().is_some()
    }

    /// Allow focus, navigation, selection and copying without edits.
    pub fn read_only(mut self) -> Self {
        self.read_only = true;
        self
    }

    pub fn selection(&self) -> Range<usize> {
        self.buffer.selection()
    }

    /// Load original text into a wrapping field without normalising CRLF.
    /// The selection uses byte offsets into the original string.
    pub fn set_verbatim(&mut self, text: &str, selection: Range<usize>, cx: &mut Context<Self>) {
        assert!(self.buffer.multiline);
        self.buffer = TextBuffer::verbatim(text.into(), true);
        self.buffer.set_selection(selection);
        self.history = UndoStack::default();
        self.invalidate_wrap();
        cx.notify();
    }

    /// Text shown in the muted colour while the input is empty.
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Changes the placeholder after the input is made, as when what the
    /// input is for changes.
    pub fn set_placeholder(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.placeholder != text {
            self.placeholder = text;
            cx.notify();
        }
    }

    /// The placeholder.
    #[cfg(test)]
    pub fn placeholder_text(&self) -> &SharedString {
        &self.placeholder
    }

    /// Starting text.
    pub fn text_value(mut self, text: &str) -> Self {
        self.buffer = TextBuffer::with_lines(text, self.buffer.multiline);
        self.history = UndoStack::default();
        self
    }

    /// An icon at the start of the box.
    pub fn leading_icon(mut self, icon: Icon) -> Self {
        self.leading_icon = Some(icon);
        self
    }

    /// A keyboard shortcut shown at the end while the input is empty.
    pub fn hint(mut self, keys: impl Into<SharedString>) -> Self {
        self.hint = Some(keys.into());
        self
    }

    /// A clear button while there is text; Escape empties the input.
    pub fn clearable(mut self, clearable: bool) -> Self {
        self.clearable = clearable;
        self
    }

    /// For ASCII API keys. One mask byte per input byte keeps hit testing,
    /// selection, and the platform's UTF-16 offsets in sync.
    pub fn api_key(mut self) -> Self {
        self.masked = true;
        self.history = UndoStack::default();
        self
    }

    fn display_text(&self) -> String {
        if self.masked {
            "*".repeat(self.buffer.text().len())
        } else {
            self.buffer.text().to_owned()
        }
    }

    /// Text in the mono face, for code, keys and values.
    pub fn mono(mut self, mono: bool) -> Self {
        self.mono = mono;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.focus_handle = self.focus_handle.clone().tab_stop(!disabled);
        self
    }

    /// Draws the input held in one state, taking no input (the gallery).
    pub fn preview(mut self, state: Interaction) -> Self {
        self.preview = Some(state);
        self.focus_handle = self.focus_handle.clone().tab_stop(false);
        self
    }

    /// The text.
    pub fn text(&self) -> &str {
        self.buffer.text()
    }

    /// Replaces the text with `text`, the caret at its end, as a program
    /// change: the owner sets its own state, so no [`InputEvent::Changed`] is
    /// emitted. It takes no `Window`, so it does not tell the platform's input
    /// method that the text changed.
    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.buffer = TextBuffer::with_lines(text, self.buffer.multiline);
        self.history = UndoStack::default();
        self.invalidate_wrap();
        cx.notify();
    }

    fn is_live(&self) -> bool {
        !self.disabled && self.preview.is_none()
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.notify_text_input_changed(&self.focus_handle);
        self.invalidate_wrap();
        cx.emit(InputEvent::Changed);
        cx.notify();
    }

    fn moved(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(wrapped) = &mut self.wrapped {
            wrapped.reveal = true;
        }
        self.history.seal();
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.left();
        self.moved(window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.right();
        self.moved(window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_left();
        self.moved(window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_right();
        self.moved(window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.select_all();
        self.moved(window, cx);
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.home();
        self.moved(window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.buffer.end();
        self.moved(window, cx);
    }

    /// Share the code editor’s bounded undo stack and typing coalescence.
    /// Credentials never enter the stack, including through paste or clear.
    fn edit(
        &mut self,
        typed: bool,
        apply: impl FnOnce(&mut TextBuffer) -> Option<Change>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        let before = self.buffer.selection();
        let Some(change) = apply(&mut self.buffer) else {
            return;
        };
        if !self.masked && change.removed != change.inserted {
            self.history.push(Edit::new(
                change,
                before,
                self.buffer.selection(),
                typed,
                std::time::Instant::now(),
            ));
        }
        self.changed(window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.history.undo() {
            self.buffer
                .replace(Some(edit.inserted_range()), &edit.removed);
            self.buffer.set_selection(edit.selection_before);
            self.changed(window, cx);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.history.redo() {
            self.buffer
                .replace(Some(edit.removed_range()), &edit.inserted);
            self.buffer.set_selection(edit.selection_after);
            self.changed(window, cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(true, TextBuffer::backspace, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.edit(true, TextBuffer::delete, window, cx);
    }

    fn submit(&mut self, _: &Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.buffer.multiline {
            if !self.composing() {
                self.edit(false, |b| Some(b.replace(None, "\n")), window, cx);
            }
        } else {
            cx.emit(InputEvent::Submitted);
        }
    }

    fn clear(&mut self, _: &Clear, window: &mut Window, cx: &mut Context<Self>) {
        if self.clearable && !self.buffer.is_empty() {
            self.edit(false, |b| Some(b.clear()), window, cx);
        } else {
            // Let Escape reach an enclosing popover or dialog.
            cx.propagate();
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.read_only
            && let Some(text) = text_clipboard::read(cx)
        {
            if self.masked && !text.is_ascii() {
                return;
            }
            self.edit(false, |b| Some(b.replace(None, &text)), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if self.masked {
            return;
        }
        let selected = self.buffer.selected_text();
        if !selected.is_empty() {
            text_clipboard::write(selected.to_owned(), cx);
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.masked || self.read_only {
            return;
        }
        let selected = self.buffer.selected_text();
        if !selected.is_empty() {
            text_clipboard::write(selected.to_owned(), cx);
            self.edit(false, |b| Some(b.replace(None, "")), window, cx);
        }
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        let offset = self.index_for_position(event.position);
        if event.modifiers.shift {
            self.buffer.select_to(offset);
        } else {
            self.buffer.move_to(offset);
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
                .select_to(self.index_for_position(event.position));
            self.moved(window, cx);
        }
    }

    fn index_for_position(&self, position: Point<Pixels>) -> usize {
        if self.buffer.is_empty() {
            return 0;
        }
        if let Some(wrapped) = &self.wrapped {
            return wrapped.index(position).unwrap_or(self.buffer.cursor());
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.buffer.text().len();
        }
        line.closest_index_for_x(position.x - bounds.left())
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.buffer.range_from_utf16(&range_utf16);
        actual_range.replace(self.buffer.range_to_utf16(&range));
        Some(if self.masked {
            "*".repeat(range.len())
        } else {
            self.buffer.text()[range].to_owned()
        })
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
        if self.buffer.multiline && self.composing() {
            // Some input methods finish a composition without a replacement.
            cx.emit(InputEvent::Changed);
        }
        self.buffer.unmark();
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.is_live() && !self.read_only
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_live() || (self.masked && !new_text.is_ascii()) {
            return;
        }
        let range = range_utf16.map(|range| self.buffer.range_from_utf16(&range));
        self.edit(true, |b| Some(b.replace(range, new_text)), window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_live() || (self.masked && !new_text.is_ascii()) {
            return;
        }
        let range = range_utf16.map(|range| self.buffer.range_from_utf16(&range));
        // The selection is given in UTF-16 relative to the new text.
        let selected = new_selected_range_utf16.map(|selected| {
            let inserted = TextBuffer::new(new_text);
            inserted.range_from_utf16(&selected)
        });
        self.edit(
            true,
            |b| Some(b.replace_and_mark(range, new_text, selected)),
            window,
            cx,
        );
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(wrapped) = &self.wrapped {
            return wrapped.bounds(self.buffer.range_from_utf16(&range_utf16));
        }
        let layout = self.last_layout.as_ref()?;
        let matches = if self.masked {
            layout.text.len() == self.buffer.text().len()
        } else {
            layout.text.as_ref() == self.buffer.text()
        };
        if !matches {
            return None;
        }
        let range = self.buffer.range_from_utf16(&range_utf16);
        Some(Bounds::from_corners(
            point(
                bounds.left() + layout.x_for_index(range.start),
                bounds.top(),
            ),
            point(
                bounds.left() + layout.x_for_index(range.end),
                bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        if let Some(wrapped) = &self.wrapped {
            return Some(self.buffer.offset_to_utf16(wrapped.index(point)?));
        }
        let local = self.last_bounds?.localize(&point)?;
        let layout = self.last_layout.as_ref()?;
        let matches = if self.masked {
            layout.text.len() == self.buffer.text().len()
        } else {
            layout.text.as_ref() == self.buffer.text()
        };
        if !matches {
            return None;
        }
        let index = layout.closest_index_for_x(local.x);
        Some(self.buffer.offset_to_utf16(index))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let live = self.is_live();
        let state = if self.disabled {
            Interaction::Disabled
        } else {
            self.preview.unwrap_or(Interaction::Rest)
        };
        let focused = live && self.focus_handle.is_focused(window);
        let style = if self.mono { MONO } else { BODY };
        let show_clear = self.clearable && !self.buffer.is_empty();
        let show_hint = self.hint.is_some() && self.buffer.is_empty() && !focused;

        let field = style
            .apply(div().id(ElementId::Name("text-input".into())))
            .role(if self.masked {
                gpui::Role::PasswordInput
            } else if self.buffer.multiline {
                gpui::Role::MultilineTextInput
            } else {
                gpui::Role::TextInput
            })
            .aria_label(self.placeholder.clone())
            .aria_placeholder(self.placeholder.clone())
            // Never put the buffer of a credential field in the accessibility tree.
            .when(window.is_a11y_active() && !self.masked, |el| {
                el.aria_value(self.text().to_owned())
            })
            .when(self.disabled, |el| {
                el.a11y_synthetic_children(|tree| tree.parent_node().set_disabled())
            })
            .when(self.read_only, |el| {
                el.a11y_synthetic_children(|tree| tree.parent_node().set_read_only())
            })
            .flex()
            .items_center()
            .gap(px(6.))
            .map(|el| {
                if self.buffer.multiline {
                    el.py(px(4.)).flex_none()
                } else {
                    el.h(px(HEIGHT))
                }
            })
            .px(px(8.))
            .min_w(px(120.))
            .border_1()
            .rounded(px(6.))
            .cursor(if live {
                CursorStyle::IBeam
            } else {
                CursorStyle::Arrow
            });
        let field = field_look(state, &theme).paint(field, &theme);
        let field = if live {
            let hover = field_look(Interaction::Hover, &theme);
            let accent = theme.accent;
            let ring = focus_ring(&theme);
            field
                .key_context(if self.buffer.multiline {
                    "TextInput multiline"
                } else {
                    CONTEXT
                })
                .track_focus(&self.focus_handle)
                .hover(move |s| s.border_color(hover.border))
                .focus(move |s| s.border_color(accent))
                .focus_visible(move |s| s.shadow(ring))
                .on_action(cx.listener(Self::backspace))
                .on_action(cx.listener(Self::delete))
                .on_action(cx.listener(Self::left))
                .on_action(cx.listener(Self::right))
                .on_action(cx.listener(Self::select_left))
                .on_action(cx.listener(Self::select_right))
                .when(self.buffer.multiline, |el| {
                    el.on_action(cx.listener(|s, _: &Up, w, cx| s.vertical(-1., false, w, cx)))
                        .on_action(cx.listener(|s, _: &Down, w, cx| s.vertical(1., false, w, cx)))
                        .on_action(
                            cx.listener(|s, _: &SelectUp, w, cx| s.vertical(-1., true, w, cx)),
                        )
                        .on_action(
                            cx.listener(|s, _: &SelectDown, w, cx| s.vertical(1., true, w, cx)),
                        )
                })
                .on_action(cx.listener(Self::select_all))
                .on_action(cx.listener(Self::undo))
                .on_action(cx.listener(Self::redo))
                .on_action(cx.listener(Self::home))
                .on_action(cx.listener(Self::end))
                .on_action(cx.listener(Self::submit))
                .on_action(cx.listener(Self::clear))
                .on_action(cx.listener(Self::paste))
                .on_action(cx.listener(Self::cut))
                .on_action(cx.listener(Self::copy))
                .on_action(cx.listener(Self::show_character_palette))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
                .on_mouse_move(cx.listener(Self::on_mouse_move))
        } else {
            field
        };
        field
            .when_some(self.leading_icon, |this, each| {
                this.child(
                    div()
                        .flex_none()
                        .text_color(theme.muted)
                        .child(icon(each).size(px(14.))),
                )
            })
            .map(|el| {
                if let Some(wrapped) = &self.wrapped {
                    el.child(wrapped.render(self, style.line_height_px(), focused, cx))
                } else {
                    el.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(TextElement {
                                input: cx.entity(),
                                show_caret: focused || state == Interaction::Focused,
                            }),
                    )
                }
            })
            .when(show_hint, |this| {
                let hint = self.hint.clone().unwrap_or_default();
                this.child(
                    MONO.apply(div())
                        .flex_none()
                        .text_color(theme.muted)
                        .child(hint),
                )
            })
            .when(show_clear, |this| {
                this.child(
                    div()
                        .id("clear")
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(18.))
                        .rounded(px(4.))
                        .text_color(theme.muted)
                        .when(live, |this| {
                            let hover = with_alpha(theme.text, 0.08);
                            let text = theme.text;
                            this.cursor_pointer()
                                .hover(move |s| s.bg(hover).text_color(text))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.edit(false, |b| Some(b.clear()), window, cx);
                                    window.focus(&this.focus_handle, cx);
                                }))
                        })
                        .child(icon(Icon::Close).size(px(12.))),
                )
            })
    }
}

/// Draws the line of text, the selection and the caret, and registers the input
/// handler while the input has the focus.
struct TextElement {
    input: gpui::Entity<TextInput>,
    show_caret: bool,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    caret: Option<PaintQuad>,
    selection: Option<PaintQuad>,
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let theme = cx.theme().clone();
        let input = self.input.read(cx);
        let buffer = &input.buffer;
        let style = window.text_style();
        let (display, colour) = if buffer.is_empty() {
            (input.placeholder.clone(), theme.muted.into())
        } else {
            (SharedString::from(input.display_text()), style.color)
        };
        let run = TextRun {
            len: display.len(),
            font: style.font(),
            color: colour,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match buffer.marked().filter(|_| !buffer.is_empty()) {
            Some(marked) => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            None => vec![run],
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display, font_size, &runs, None);
        let selected = buffer.selection();
        let (selection, caret) = if selected.is_empty() || buffer.is_empty() {
            let x = if buffer.is_empty() {
                px(0.)
            } else {
                line.x_for_index(buffer.cursor())
            };
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + x, bounds.top()),
                        size(px(1.5), bounds.bottom() - bounds.top()),
                    ),
                    Hsla::from(theme.accent),
                )),
            )
        } else {
            (
                Some(fill(
                    Bounds::from_corners(
                        point(
                            bounds.left() + line.x_for_index(selected.start),
                            bounds.top(),
                        ),
                        point(
                            bounds.left() + line.x_for_index(selected.end),
                            bounds.bottom(),
                        ),
                    ),
                    Hsla::from(with_alpha(theme.accent, 0.3)),
                )),
                None,
            )
        };
        PrepaintState {
            line: Some(line),
            caret,
            selection,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, live) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.is_live())
        };
        if live {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.input.clone()),
                cx,
            );
        }
        if let Some(selection) = prepaint.selection.take() {
            window.paint_quad(selection);
        }
        let Some(line) = prepaint.line.take() else {
            return;
        };
        if let Err(err) = line.paint(
            bounds.origin,
            window.line_height(),
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        ) {
            log::warn!("text input: could not paint the text: {err}");
        }
        if self.show_caret
            && let Some(caret) = prepaint.caret.take()
        {
            window.paint_quad(caret);
        }
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::interaction::assert_states_differ;

    #[test]
    fn the_field_shows_every_state_in_both_themes() {
        for theme in [Theme::dark(), Theme::light()] {
            assert_states_differ("text input", |state| field_look(state, &theme));
            assert_eq!(
                field_look(Interaction::Focused, &theme).border,
                theme.accent
            );
        }
    }

    #[gpui::test]
    fn set_text_replaces_the_text_without_a_changed_event(cx: &mut gpui::TestAppContext) {
        let input = cx.new(|cx| TextInput::new(cx).text_value("old"));
        let events = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = events.clone();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&input, move |_, _: &InputEvent, _| seen.set(seen.get() + 1))
        });
        input.update(cx, |input, cx| input.set_text("Person 1", cx));
        assert_eq!(
            input.read_with(cx, |input, _| input.text().to_owned()),
            "Person 1"
        );
        input.update(cx, |input, cx| input.set_text("", cx));
        assert_eq!(input.read_with(cx, |input, _| input.text().to_owned()), "");
        cx.run_until_parked();
        assert_eq!(events.get(), 0, "a program change emits no Changed");
    }

    #[gpui::test]
    fn an_api_key_is_masked_for_the_platform_and_cannot_be_copied(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::theme::init_for_tests(relatitor_core::settings::ThemeChoice::Light, cx);
            crate::ui::init(cx);
        });
        let (view, cx) =
            cx.add_window_view(|_, cx| TextInput::new(cx).api_key().text_value("sk-fake"));
        view.update_in(cx, |field, window, cx| {
            assert_eq!(field.display_text(), "*******");
            assert_eq!(
                field.text_for_range(1..5, &mut None, window, cx).as_deref(),
                Some("****")
            );
            cx.write_to_clipboard(gpui::ClipboardItem::new_string("previous".into()));
            field.select_all(&SelectAll, window, cx);
            field.copy(&Copy, window, cx);
            field.cut(&Cut, window, cx);
            assert_eq!(field.text(), "sk-fake");
            field.replace_text_in_range(None, "masked", window, cx);
            field.undo(&Undo, window, cx);
            assert_eq!(field.text(), "masked");
            assert_eq!(field.history.len(), 0);
            assert_eq!(
                cx.read_from_clipboard().unwrap().text().as_deref(),
                Some("previous")
            );
        });
    }

    #[gpui::test]
    fn editing_keys_restore_selection_and_reset_on_external_changes(cx: &mut gpui::TestAppContext) {
        use relatitor_core::settings::ThemeChoice;

        for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
            cx.update(|cx| {
                crate::theme::init_for_tests(choice, cx);
                crate::ui::init(cx);
            });
            let (input, cx) = cx.add_window_view(|window, cx| {
                let input = TextInput::new(cx).clearable(true);
                window.focus(&input.focus_handle(cx), cx);
                input
            });
            cx.run_until_parked();
            cx.simulate_input("Åb");
            cx.simulate_keystrokes(command!("a"));
            cx.simulate_keystrokes(command!("c"));
            assert_eq!(
                cx.update(|_, cx| text_clipboard::read(cx)).as_deref(),
                Some("Åb")
            );
            cx.simulate_keystrokes(command!("x"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), ""));
            cx.simulate_keystrokes(command!("v"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), "Åb"));
            cx.simulate_keystrokes(command!("z"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), ""));
            cx.simulate_keystrokes(command!("shift-z"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), "Åb"));
            cx.simulate_keystrokes(command!("z"));
            cx.simulate_keystrokes(command!("z"));
            input.read_with(cx, |i, _| assert_eq!(i.buffer.selected_text(), "Åb"));
            cx.simulate_input("X");
            cx.simulate_keystrokes(command!("shift-z"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), "X"));
            cx.simulate_keystrokes("escape");
            cx.simulate_keystrokes(command!("z"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), "X"));
            input.update(cx, |i, cx| i.set_text("new", cx));
            cx.simulate_keystrokes(command!("z"));
            input.read_with(cx, |i, _| assert_eq!(i.text(), "new"));
        }
    }

    #[test]
    fn every_key_is_bound_in_the_input_context() {
        for binding in key_bindings() {
            let predicate = binding.predicate().expect("a context");
            assert!(matches!(
                predicate.to_string().as_str(),
                CONTEXT | "TextInput && multiline"
            ));
        }
    }
}
