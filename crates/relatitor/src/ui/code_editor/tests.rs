//! The editor's tests: the editing rules on their own, then the editor driven
//! through GPUI's headless test platform, which runs on every platform in CI.

use std::time::{Duration, Instant};

use gpui::{
    ClipboardItem, Entity, FocusHandle, Modifiers, ScrollDelta, ScrollEvent, Subscription,
    TestAppContext, VisualTestContext, font, size,
};
use relatitor_core::cypher::{ErrorPosition, TokenKind};
use relatitor_core::settings::ThemeChoice;

use super::buffer::{Change, EditorBuffer};
use super::element::{build_gutter, error_range, line_runs, token_colour};
use super::find::{find_all, next_from, previous_from};
use super::history::{CAPACITY, COALESCE, Edit, UndoStack};
use super::layout::{max_scroll_x, reveal_x};
use super::*;
use crate::theme::{self, Theme};
use crate::typography::MONO_FAMILY;

/// The design brief's statement (`docs/design/screens.md`, section C).
const BRIEF: &str = "MATCH (m:Message)-[:MENTIONS]->(e:Entity)\n\
                     OPTIONAL MATCH (s:Statement)-[:ABOUT]->(e)\n\
                     RETURN m, e, s LIMIT 25";

/// A line with a string and a parameter.
const WITH_STRING: &str = "WHERE e.name = 'Ada' AND m.id = $id";

// ----- Buffer --------------------------------------------------------------------

#[test]
fn up_and_down_keep_the_goal_column() {
    let step = |buffer: &mut EditorBuffer, direction, select| {
        let (target, goal) = buffer.logical_vertical_target(direction);
        buffer.apply_vertical_target(target, Some(goal), select);
    };
    let mut buffer = EditorBuffer::new("MATCH (n)\nRETURN\nWITH n LIMIT 1");
    buffer.move_to(8); // MATCH (n|)
    step(&mut buffer, 1, false);
    assert_eq!(
        buffer.cursor(),
        buffer.line_range(1).end,
        "short line: its end"
    );
    step(&mut buffer, 1, false);
    assert_eq!(
        buffer.column_of(buffer.cursor()),
        8,
        "the goal column is kept"
    );
    step(&mut buffer, -1, false);
    step(&mut buffer, -1, false);
    assert_eq!(buffer.cursor(), 8);
    step(&mut buffer, -1, false);
    assert_eq!(
        buffer.cursor(),
        0,
        "up from the first line goes to the start"
    );
    buffer.end();
    step(&mut buffer, 1, false);
    step(&mut buffer, 1, false);
    step(&mut buffer, 1, false);
    assert_eq!(buffer.cursor(), buffer.text().len());
    buffer.move_to(2);
    step(&mut buffer, 1, true);
    assert_eq!(buffer.selected_text(), "TCH (n)\nRE");
}

#[test]
fn arrows_move_by_grapheme_across_lines() {
    let mut buffer = EditorBuffer::new("ae\u{301}\n🙂");
    buffer.move_to(0);
    buffer.right();
    buffer.right();
    assert_eq!(buffer.cursor(), 4, "past the combining accent");
    buffer.right();
    assert_eq!(buffer.line_of(buffer.cursor()), 1, "over the line break");
    buffer.right();
    assert_eq!(buffer.cursor(), buffer.text().len());
    buffer.left();
    buffer.left();
    assert_eq!(buffer.cursor(), 4);
}

#[test]
fn home_goes_to_the_indent_then_the_line_start() {
    let mut buffer = EditorBuffer::new("MATCH (n)\n    RETURN n");
    buffer.end();
    buffer.home();
    assert_eq!(&buffer.text()[buffer.cursor()..], "RETURN n");
    buffer.home();
    assert_eq!(buffer.column_of(buffer.cursor()), 0);
    buffer.select_end();
    assert_eq!(buffer.selected_text(), "    RETURN n");
}

#[test]
fn pasted_line_breaks_become_newlines() {
    let mut buffer = EditorBuffer::new("a\r\nb");
    assert_eq!(buffer.text(), "a\nb");
    buffer.replace(None, "\r\nc\rd");
    assert_eq!(buffer.text(), "a\nb\nc\nd");
    assert_eq!(buffer.line_count(), 4);
    assert_eq!(buffer.line_text(3), "d");
}

#[test]
fn composition_marks_then_commits() {
    let mut buffer = EditorBuffer::new("AZ");
    buffer.move_to(1);
    buffer.replace_and_mark(None, "´", None);
    assert_eq!(buffer.marked(), Some(1..3));
    buffer.replace(None, "é");
    assert_eq!(buffer.text(), "AéZ");
    assert_eq!(buffer.marked(), None);
    assert_eq!(buffer.cursor(), 3);
}

#[test]
fn utf16_offsets_round_trip_on_several_lines() {
    let buffer = EditorBuffer::new("e🙂\n漢");
    assert_eq!(buffer.len_utf16(), 5);
    assert_eq!(buffer.range_from_utf16(&(1..4)), 1..6);
    assert_eq!(buffer.range_to_utf16(&(1..6)), 1..4);
}

#[test]
fn a_double_click_selects_a_word() {
    let buffer = EditorBuffer::new("MATCH (person)");
    assert_eq!(buffer.word_at(9), 7..13);
}

// ----- History -------------------------------------------------------------------

/// Applies `change` through `buffer` and records it.
fn edit(
    buffer: &mut EditorBuffer,
    history: &mut UndoStack,
    range: Option<std::ops::Range<usize>>,
    text: &str,
    typed: bool,
    at: Instant,
) {
    let before = buffer.selection();
    let change = buffer.replace(range, text);
    history.push(Edit::new(change, before, buffer.selection(), typed, at));
}

fn undo(buffer: &mut EditorBuffer, history: &mut UndoStack) -> bool {
    let Some(edit) = history.undo() else {
        return false;
    };
    buffer.replace(Some(edit.inserted_range()), &edit.removed);
    buffer.set_selection(edit.selection_before);
    true
}

fn redo(buffer: &mut EditorBuffer, history: &mut UndoStack) -> bool {
    let Some(edit) = history.redo() else {
        return false;
    };
    buffer.replace(Some(edit.removed_range()), &edit.inserted);
    buffer.set_selection(edit.selection_after);
    true
}

#[test]
fn two_hundred_edits_undo_and_redo() {
    let start = "MATCH (n)\nRETURN n LIMIT 1";
    let mut buffer = EditorBuffer::new(start);
    let mut history = UndoStack::default();
    let now = Instant::now();
    for i in 0..200 {
        // Inserts, replacements and deletions at different places.
        let len = buffer.text().len();
        let at = (i * 7) % (len + 1);
        let at = (0..=at)
            .rev()
            .find(|&a| buffer.text().is_char_boundary(a))
            .unwrap();
        match i % 3 {
            0 => edit(&mut buffer, &mut history, Some(at..at), "é", false, now),
            1 => edit(&mut buffer, &mut history, Some(0..1), "x\n", false, now),
            _ => {
                let end = buffer.text()[at..]
                    .chars()
                    .next()
                    .map_or(at, |c| at + c.len_utf8());
                edit(&mut buffer, &mut history, Some(at..end), "", false, now)
            }
        }
    }
    let end = buffer.text().to_owned();
    assert_ne!(end, start);
    assert_eq!(history.len(), 200);
    for _ in 0..200 {
        assert!(undo(&mut buffer, &mut history));
    }
    assert!(!undo(&mut buffer, &mut history));
    assert_eq!(buffer.text(), start);
    for _ in 0..200 {
        assert!(redo(&mut buffer, &mut history));
    }
    assert!(!redo(&mut buffer, &mut history));
    assert_eq!(buffer.text(), end);
}

#[test]
fn typing_coalesces_within_a_second() {
    let mut buffer = EditorBuffer::new("");
    let mut history = UndoStack::default();
    let now = Instant::now();
    for (i, c) in "RETURN".chars().enumerate() {
        let at = now + Duration::from_millis(100 * i as u64);
        edit(&mut buffer, &mut history, None, &c.to_string(), true, at);
    }
    assert_eq!(history.len(), 1, "one burst of typing is one entry");
    // A Backspace of what was just typed joins it too.
    let before = buffer.selection();
    let change = buffer.backspace().unwrap();
    history.push(Edit::new(change, before, buffer.selection(), true, now));
    assert_eq!(history.len(), 1);
    // A pause starts a new entry.
    let later = now + COALESCE * 3;
    edit(&mut buffer, &mut history, None, " 1", true, later);
    assert_eq!(history.len(), 2);
    // So does a moved cursor.
    history.seal();
    edit(&mut buffer, &mut history, None, "2", true, later);
    assert_eq!(history.len(), 3);
    // And an edit that was not typed.
    edit(&mut buffer, &mut history, None, "3", false, later);
    edit(&mut buffer, &mut history, None, "4", true, later);
    assert_eq!(history.len(), 5);
    assert_eq!(buffer.text(), "RETUR 1234");
    while undo(&mut buffer, &mut history) {}
    assert_eq!(buffer.text(), "");
}

#[test]
fn backspaces_coalesce_and_a_new_edit_clears_redo() {
    let mut buffer = EditorBuffer::new("RETURN 12345");
    let mut history = UndoStack::default();
    let now = Instant::now();
    for _ in 0..3 {
        let before = buffer.selection();
        let change = buffer.backspace().unwrap();
        history.push(Edit::new(change, before, buffer.selection(), true, now));
    }
    assert_eq!(history.len(), 1);
    assert!(undo(&mut buffer, &mut history));
    assert_eq!(buffer.text(), "RETURN 12345");
    edit(&mut buffer, &mut history, None, "!", false, now);
    assert!(
        !redo(&mut buffer, &mut history),
        "redo is gone after a new edit"
    );
}

#[test]
fn the_history_keeps_the_newest_edits() {
    let mut buffer = EditorBuffer::new("");
    let mut history = UndoStack::default();
    for _ in 0..CAPACITY + 10 {
        edit(&mut buffer, &mut history, None, "x", false, Instant::now());
    }
    assert_eq!(history.len(), CAPACITY);
}

#[test]
fn changes_report_what_they_replaced() {
    let mut buffer = EditorBuffer::new("RETURN 1");
    let change = buffer.replace(Some(7..8), "42");
    assert_eq!(
        change,
        Change {
            start: 7,
            removed: "1".into(),
            inserted: "42".into()
        }
    );
}

// ----- Find, indent, comments -----------------------------------------------------

#[test]
fn find_ignores_case_and_wraps() {
    let text = "MATCH (n) WHERE n.name = 'Émile' RETURN n.NAME, 'émile'";
    assert_eq!(find_all(text, "name", false).len(), 2);
    assert_eq!(find_all(text, "name", true).len(), 1);
    let accents = find_all(text, "ÉMILE", false);
    assert_eq!(accents.len(), 2);
    assert_eq!(&text[accents[1].clone()], "émile");
    assert!(find_all(text, "", false).is_empty());
    let matches = find_all(text, "n", true);
    assert_eq!(next_from(&matches, 0), Some(0));
    assert_eq!(
        next_from(&matches, text.len()),
        Some(0),
        "wraps to the first"
    );
    assert_eq!(
        previous_from(&matches, 0),
        Some(matches.len() - 1),
        "wraps to the last"
    );
    assert_eq!(next_from(&[], 0), None);
}

#[test]
fn enter_keeps_the_indent_and_adds_one_after_an_open_bracket() {
    let mut buffer = EditorBuffer::new("  MATCH (n");
    assert_eq!(indent::newline(&buffer), "\n    ");
    buffer = EditorBuffer::new("  RETURN n");
    assert_eq!(indent::newline(&buffer), "\n  ");
    // A bracket in a string or a comment does not count; a closed one neither.
    buffer = EditorBuffer::new("WHERE n.x = '(' // [");
    assert_eq!(indent::newline(&buffer), "\n");
    buffer = EditorBuffer::new("RETURN [1, {a: (2)}]");
    assert_eq!(indent::newline(&buffer), "\n");
    buffer = EditorBuffer::new("CALL {");
    assert_eq!(indent::newline(&buffer), "\n  ");
}

#[test]
fn tab_indents_selected_lines_and_shift_tab_outdents() {
    let mut buffer = EditorBuffer::new("MATCH (n)\nWHERE n.x = 1\n\nRETURN n");
    buffer.move_to(2);
    buffer.select_to(buffer.text().len());
    let edit = indent::indent(&buffer);
    buffer.replace(Some(edit.range.clone()), &edit.text);
    assert_eq!(buffer.text(), "  MATCH (n)\n  WHERE n.x = 1\n\n  RETURN n");
    assert_eq!(edit.selection, 4..buffer.text().len());
    buffer.set_selection(edit.selection);
    let edit = indent::outdent(&buffer).unwrap();
    buffer.replace(Some(edit.range), &edit.text);
    assert_eq!(buffer.text(), "MATCH (n)\nWHERE n.x = 1\n\nRETURN n");
    // Nothing to take off.
    buffer.move_to(0);
    assert_eq!(indent::outdent(&buffer), None);
    // With no selection, Tab inserts spaces to the next unit.
    buffer.move_to(1);
    assert_eq!(indent::tab_spaces(&buffer), " ");
    buffer.move_to(2);
    assert_eq!(indent::tab_spaces(&buffer), "  ");
}

#[test]
fn a_selection_ending_at_a_line_start_leaves_that_line() {
    let mut buffer = EditorBuffer::new("a\nb\nc");
    buffer.move_to(0);
    buffer.select_to(4); // "a\nb\n"
    assert_eq!(indent::selected_lines(&buffer), 0..2);
}

#[test]
fn comments_toggle_on_every_selected_line() {
    let mut buffer = EditorBuffer::new("  MATCH (n)\n\n    RETURN n");
    buffer.select_all();
    let edit = comment::toggle_comment(&buffer, "// ").unwrap();
    buffer.replace(Some(edit.range), &edit.text);
    assert_eq!(buffer.text(), "  // MATCH (n)\n\n  //   RETURN n");
    buffer.select_all();
    let edit = comment::toggle_comment(&buffer, "// ").unwrap();
    buffer.replace(Some(edit.range), &edit.text);
    assert_eq!(buffer.text(), "  MATCH (n)\n\n    RETURN n");
    // A line commented without a space loses just the marker.
    let mut buffer = EditorBuffer::new("//RETURN 1");
    let edit = comment::toggle_comment(&buffer, "// ").unwrap();
    buffer.replace(Some(edit.range), &edit.text);
    assert_eq!(buffer.text(), "RETURN 1");
    // The cursor moves with its text.
    let mut buffer = EditorBuffer::new("RETURN 1");
    buffer.move_to(3);
    let edit = comment::toggle_comment(&buffer, "// ").unwrap();
    assert_eq!(edit.selection, 6..6);
    assert_eq!(
        comment::toggle_comment(&EditorBuffer::new("\n  \n"), "// "),
        None
    );
}

// ----- Highlighting ---------------------------------------------------------------

/// The colour of each run of `text`'s first line, with the run's text.
fn coloured(text: &str, theme: &Theme) -> Vec<(String, gpui::Hsla)> {
    let tokens = relatitor_core::cypher::tokenize(text);
    let buffer = EditorBuffer::new(text);
    let mut out = Vec::new();
    for line in 0..buffer.line_count() {
        let range = buffer.line_range(line);
        let mut at = range.start;
        for run in line_runs(text, &tokens, range, None, &[], &font(MONO_FAMILY), theme) {
            out.push((text[at..at + run.len].to_owned(), run.color));
            at += run.len;
        }
    }
    out
}

fn colour_of(runs: &[(String, gpui::Hsla)], text: &str) -> gpui::Hsla {
    runs.iter()
        .find(|(t, _)| t == text)
        .unwrap_or_else(|| panic!("no run {text:?}"))
        .1
}

/// The acceptance criterion: the example highlights with distinct colours for
/// keywords, labels, strings and parameters, in both themes. Strings and
/// parameters share the note colour, as the issue and the brief set them.
#[test]
fn the_example_highlights_with_distinct_colours_in_both_themes() {
    for theme in [Theme::dark(), Theme::light()] {
        let runs = coloured(&format!("{BRIEF}\n{WITH_STRING}"), &theme);
        let keyword = colour_of(&runs, "MATCH");
        let label = colour_of(&runs, "Message");
        let relationship = colour_of(&runs, "MENTIONS");
        let string = colour_of(&runs, "'Ada'");
        let parameter = colour_of(&runs, "$id");
        let plain = colour_of(&runs, "m");
        assert_eq!(keyword, colour_of(&runs, "OPTIONAL"));
        assert_eq!(keyword, colour_of(&runs, "LIMIT"));
        assert_eq!(label, relationship);
        assert_eq!(string, parameter);
        let distinct = [keyword, label, string, plain];
        for (i, a) in distinct.iter().enumerate() {
            for b in &distinct[i + 1..] {
                assert_ne!(a, b, "{:?}: {distinct:?}", theme.appearance);
            }
        }
        assert_eq!(keyword, theme.accent.into());
        assert_eq!(label, theme.ok.into());
        assert_eq!(string, theme.note.into());
        assert_eq!(plain, theme.text.into());
    }
}

#[test]
fn every_kind_has_a_role_colour() {
    let theme = Theme::dark();
    assert_eq!(token_colour(TokenKind::Comment, &theme), theme.muted);
    assert_eq!(token_colour(TokenKind::Number, &theme), theme.note);
    assert_eq!(token_colour(TokenKind::Property, &theme), theme.text);
}

#[test]
fn the_error_is_underlined_under_its_token() {
    let theme = Theme::light();
    let text = "MATCH (n RETURN n";
    let tokens = relatitor_core::cypher::tokenize(text);
    let at = text.find("RETURN").unwrap();
    let error = error_range(text, &tokens, at);
    assert_eq!(&text[error.clone()], "RETURN");
    let runs = line_runs(
        text,
        &tokens,
        0..text.len(),
        None,
        &[error],
        &font(MONO_FAMILY),
        &theme,
    );
    let mut offset = 0;
    let mut underlined = String::new();
    for run in &runs {
        if let Some(underline) = &run.underline {
            assert!(underline.wavy);
            assert_eq!(underline.color, Some(theme.danger.into()));
            underlined.push_str(&text[offset..offset + run.len]);
        }
        offset += run.len;
    }
    assert_eq!(underlined, "RETURN");
    // At the end of the input, the last token; on an empty text, nothing.
    let text = "RETURN 1 +";
    let tokens = relatitor_core::cypher::tokenize(text);
    assert_eq!(error_range(text, &tokens, text.len()), 9..10);
    assert_eq!(error_range("", &[], 0), 0..0);
}

#[test]
fn runs_cut_at_the_composing_text() {
    let theme = Theme::dark();
    let text = "RETURN abc";
    let tokens = relatitor_core::cypher::tokenize(text);
    let runs = line_runs(
        text,
        &tokens,
        0..text.len(),
        Some(8..9),
        &[],
        &font(MONO_FAMILY),
        &theme,
    );
    let lens: Vec<usize> = runs.iter().map(|run| run.len).collect();
    assert_eq!(lens, [6, 1, 1, 1, 1]);
    assert!(runs[3].underline.is_some_and(|u| !u.wavy));
}

// ----- Keys and registry ------------------------------------------------------------

#[test]
fn every_key_is_bound_in_an_editor_context() {
    for binding in key_bindings() {
        let context = binding.predicate().expect("a context").to_string();
        assert!(
            context == CONTEXT || context == FIND_CONTEXT || context == COMPLETING_CONTEXT,
            "{context}"
        );
    }
}

#[test]
fn run_is_registered_as_a_global_command_shortcut() {
    let mut registry = crate::shell::ActionRegistry::new();
    register_actions(&mut registry).unwrap();
    let run = registry.get("query.run").expect("query.run");
    let shortcut = run.primary_shortcut().unwrap();
    assert_eq!(shortcut.context, None);
    assert!(shortcut.keys.ends_with("-enter"));
    assert!(matches!(
        run.maps_to,
        crate::shell::MapsTo::Relate("relate query")
    ));
    assert!(crate::shell::registry().get("query.run").is_some());
    // Run, then Show completions: Ctrl-Space, and Option-Escape on macOS.
    let expected = if cfg!(target_os = "macos") { 3 } else { 2 };
    assert_eq!(registered_key_bindings().len(), expected);
}

/// Issue #275: the keys that open completion are registered, in the editor's
/// key context (ADR-0010), so the shortcut map lists them.
#[test]
fn completion_shortcuts_are_registered_in_the_editor_context() {
    let entry = crate::shell::registry()
        .get("editor.show_completions")
        .expect("editor.show_completions");
    assert_eq!(entry.maps_to, crate::shell::MapsTo::AppOnly);
    assert_eq!(entry.action().name(), gpui::Action::name(&ShowCompletions));
    let primary = entry.primary_shortcut().expect("a shortcut");
    assert_eq!(primary.keys, "ctrl-space", "Ctrl-Space stays the primary");
    assert_eq!(primary.context, Some(CONTEXT));
    let option_escape = entry
        .shortcuts
        .iter()
        .find(|shortcut| shortcut.keys == "alt-escape");
    if cfg!(target_os = "macos") {
        let option_escape = option_escape.expect("Option-Escape on macOS");
        assert_eq!(option_escape.context, Some(CONTEXT));
        assert_eq!(option_escape.label, "⌥⎋");
        assert_eq!(entry.shortcuts.len(), 2);
    } else {
        assert!(option_escape.is_none(), "Option-Escape is macOS only");
        assert_eq!(entry.shortcuts.len(), 1);
    }
    // Every binding the registry makes for it is in the editor's context.
    for binding in crate::shell::registry().bindings_for("editor.show_completions") {
        assert_eq!(binding.predicate().expect("a context").to_string(), CONTEXT);
    }
    // Neither key is still bound by hand.
    for binding in key_bindings() {
        assert_ne!(
            binding.action().name(),
            gpui::Action::name(&ShowCompletions)
        );
    }
}

// ----- The editor, headless ---------------------------------------------------------

/// A window with the editor, inside a focus scope, and a tab stop after it.
struct Host {
    focus_handle: FocusHandle,
    after: FocusHandle,
    editor: Entity<CodeEditor>,
    events: Vec<EditorEvent>,
    _events: Subscription,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::ui::focus_scope(div().track_focus(&self.focus_handle))
            .size_full()
            .child(self.editor.clone())
            .child(div().id("after").track_focus(&self.after).child("after"))
    }
}

/// The command key on this platform, with `key`.
fn command(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("cmd-{key}")
    } else {
        format!("ctrl-{key}")
    }
}

fn open<'a>(text: &str, cx: &'a mut TestAppContext) -> (Entity<Host>, &'a mut VisualTestContext) {
    open_with(cx, |editor| editor.with_text(text))
}

fn open_with(
    cx: &mut TestAppContext,
    configure: impl FnOnce(CodeEditor) -> CodeEditor,
) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        crate::ui::init(cx);
        cx.bind_keys(registered_key_bindings());
    });
    let (host, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| configure(CodeEditor::new(cx)));
        let subscription = cx.subscribe(&editor, |host: &mut Host, _, event: &EditorEvent, _| {
            host.events.push(*event)
        });
        let focus_handle = cx.focus_handle();
        window.focus(&editor.focus_handle(cx), cx);
        Host {
            focus_handle,
            after: cx.focus_handle().tab_index(0).tab_stop(true),
            editor,
            events: Vec::new(),
            _events: subscription,
        }
    });
    cx.run_until_parked();
    (host, cx)
}

fn editor(host: &Entity<Host>, cx: &mut VisualTestContext) -> Entity<CodeEditor> {
    host.read_with(cx, |host, _| host.editor.clone())
}

fn text(host: &Entity<Host>, cx: &mut VisualTestContext) -> String {
    let editor = editor(host, cx);
    editor.read_with(cx, |editor, _| editor.text().to_owned())
}

fn runs(host: &Entity<Host>, cx: &mut VisualTestContext) -> usize {
    host.read_with(cx, |host, _| {
        host.events
            .iter()
            .filter(|event| **event == EditorEvent::Run)
            .count()
    })
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))
}

#[gpui::test]
fn typing_goes_through_the_input_handler(cx: &mut TestAppContext) {
    let (host, cx) = open("", cx);
    cx.simulate_input("RETURN");
    cx.simulate_keystrokes("space");
    cx.simulate_input("$n");
    assert_eq!(text(&host, cx), "RETURN $n");
    cx.simulate_keystrokes("left backspace");
    assert_eq!(text(&host, cx), "RETURN n");
    cx.simulate_keystrokes("home");
    cx.simulate_input("WITH");
    cx.simulate_keystrokes("enter");
    assert_eq!(text(&host, cx), "WITH\nRETURN n");
    let changed = host.read_with(cx, |host, _| host.events.contains(&EditorEvent::Changed));
    assert!(changed);
}

#[gpui::test]
fn copy_cut_and_paste_use_the_clipboard(cx: &mut TestAppContext) {
    let (host, cx) = open("MATCH (n)\nRETURN n", cx);
    cx.simulate_keystrokes(&command("a"));
    cx.simulate_keystrokes(&command("c"));
    assert_eq!(clipboard(cx).as_deref(), Some("MATCH (n)\nRETURN n"));
    cx.simulate_keystrokes("home shift-end");
    cx.simulate_keystrokes(&command("x"));
    assert_eq!(clipboard(cx).as_deref(), Some("RETURN n"));
    assert_eq!(text(&host, cx), "MATCH (n)\n");
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string("WITH n\r\n".into())));
    cx.simulate_keystrokes(&command("v"));
    assert_eq!(text(&host, cx), "MATCH (n)\nWITH n\n", "CRLF becomes LF");
    cx.simulate_keystrokes(&command("z"));
    assert_eq!(text(&host, cx), "MATCH (n)\n");
    cx.simulate_keystrokes(&command("z"));
    assert_eq!(
        text(&host, cx),
        "MATCH (n)\nRETURN n",
        "the cut is undone too"
    );
}

#[gpui::test]
fn undo_and_redo_cover_more_than_a_hundred_edits(cx: &mut TestAppContext) {
    let (host, cx) = open("RETURN ", cx);
    for _ in 0..120 {
        cx.simulate_input("x");
        // Moving the cursor ends the burst, so each character is its own edit.
        cx.simulate_keystrokes("left right");
    }
    let typed = format!("RETURN {}", "x".repeat(120));
    assert_eq!(text(&host, cx), typed);
    let editor = editor(&host, cx);
    assert_eq!(editor.read_with(cx, |e, _| e.undo_depth()), 120);
    let redo = if cfg!(target_os = "macos") {
        "cmd-shift-z"
    } else {
        "ctrl-y"
    };
    for _ in 0..120 {
        cx.simulate_keystrokes(&command("z"));
    }
    assert_eq!(text(&host, cx), "RETURN ");
    for _ in 0..120 {
        cx.simulate_keystrokes(redo);
    }
    assert_eq!(text(&host, cx), typed);
}

#[gpui::test]
fn run_fires_only_while_the_editor_has_the_focus(cx: &mut TestAppContext) {
    let (host, cx) = open("RETURN 1", cx);
    cx.simulate_keystrokes(&command("enter"));
    assert_eq!(runs(&host, cx), 1);
    host.update_in(cx, |host, window, cx| window.focus(&host.focus_handle, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes(&command("enter"));
    assert_eq!(runs(&host, cx), 1, "not focused: no run");
    assert_eq!(text(&host, cx), "RETURN 1");
}

/// ADR-0010: the editor's plain keys do nothing while it does not have the
/// focus.
#[gpui::test]
fn plain_keys_do_nothing_without_the_focus(cx: &mut TestAppContext) {
    let (host, cx) = open("RETURN 1", cx);
    host.update_in(cx, |host, window, cx| window.focus(&host.focus_handle, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("backspace delete left right up down home end enter");
    cx.simulate_input("x");
    assert_eq!(text(&host, cx), "RETURN 1");
    let editor = editor(&host, cx);
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 8);
}

#[gpui::test]
fn tab_indents_and_escape_then_tab_leaves(cx: &mut TestAppContext) {
    let (host, cx) = open("RETURN 1", cx);
    cx.simulate_keystrokes("home tab");
    assert_eq!(text(&host, cx), "  RETURN 1");
    cx.simulate_keystrokes("escape tab");
    assert_eq!(
        text(&host, cx),
        "  RETURN 1",
        "the second Tab did not indent"
    );
    let after = host.read_with(cx, |host, _| host.after.clone());
    assert!(cx.update(|window, _| after.is_focused(window)));
}

#[gpui::test]
fn tab_escape_traverses_in_either_direction_once(cx: &mut TestAppContext) {
    let (host, cx) = open("RETURN 1", cx);
    let after = host.read_with(cx, |host, _| host.after.clone());
    cx.simulate_keystrokes("home tab escape shift-tab");
    assert!(cx.update(|window, _| after.is_focused(window)));
    assert_eq!(text(&host, cx), "  RETURN 1");
    cx.simulate_keystrokes("tab shift-tab");
    assert_eq!(
        text(&host, cx),
        "RETURN 1",
        "Shift-Tab outdents after the one-shot traversal"
    );
    cx.simulate_keystrokes("escape left tab");
    assert_eq!(
        text(&host, cx),
        "  RETURN 1",
        "moving the caret clears the one-shot traversal"
    );
}

#[gpui::test]
fn typed_create_json_editor_wraps_caps_height_and_traverses(cx: &mut TestAppContext) {
    let source = format!(r#"{{"name":"{}"}}"#, "café🙂".repeat(160));
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (host, cx) = open_with(&mut app, |e| {
            e.language(Language::Json)
                .aria_label("Properties (JSON object)")
                .tab_traversal()
                .soft_wrap()
                .max_lines(12)
                .with_text(&source)
        });
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.simulate_resize(size(px(320.), px(800.)));
        cx.simulate_accessibility_activation();
        assert!(cx.update(|w, _| {
            w.debug_a11y_tree_json()
                .unwrap()
                .contains("Properties (JSON object)")
        }));
        let editor = editor(&host, cx);
        editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().expect("drawn");
            assert!(layout.lines.len() > 12);
            assert_eq!(e.scroll.bounds().size.height, height_for_lines(12));
            assert_eq!(e.scroll_x, px(0.));
        });
        let after = host.read_with(cx, |host, _| host.after.clone());
        for keys in ["escape tab", "tab shift-tab", "tab tab"] {
            cx.simulate_keystrokes(keys);
            assert!(cx.update(|window, _| after.is_focused(window)));
            assert_eq!(text(&host, cx), source);
        }
        assert_eq!(editor.read_with(cx, |e, _| e.undo_depth()), 0);
    }
}

#[gpui::test]
fn diagnostic_presentation_is_independent_of_language_and_preserves_undo(cx: &mut TestAppContext) {
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        for (language, source) in [
            (Language::Cypher, "RETURN 1"),
            (Language::OntologyYaml, "nodes: []"),
            (Language::Json, r#"{"name":"Ada"}"#),
        ] {
            let mut app = cx.new_app();
            let (host, cx) = open_with(&mut app, |e| e.language(language).with_text(source));
            cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
            cx.simulate_input("!");
            let editor = editor(&host, cx);
            let problem = "Diagnostic presentation test";
            for (presentation, inline) in [
                (DiagnosticPresentation::InlineSummary, true),
                (DiagnosticPresentation::UnderlinesOnly, false),
            ] {
                editor.update(cx, |e, cx| {
                    e.set_syntax_errors(
                        vec![
                            SyntaxError {
                                position: ErrorPosition::at_offset(e.text(), 0),
                                message: problem.into(),
                            },
                            SyntaxError {
                                position: ErrorPosition::at_offset(e.text(), 1),
                                message: "Second diagnostic".into(),
                            },
                        ],
                        presentation,
                        cx,
                    )
                });
                cx.run_until_parked();
                assert_eq!(cx.debug_bounds("code-editor-diagnostic").is_some(), inline);
                assert_eq!(
                    editor.read_with(cx, |e, _| (e.syntax_errors.len(), e.undo_depth())),
                    (2, 1)
                );
            }
            cx.simulate_keystrokes(&command("z"));
            assert_eq!(text(&host, cx), source);
            assert!(editor.read_with(cx, |e, _| e.syntax_error().is_none()));
        }
    }
}

#[gpui::test]
fn language_highlights_source_independently_of_label_and_tab_traversal(cx: &mut TestAppContext) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for (language, label, source, first, comment) in [
            (
                Language::Cypher,
                "Cypher editor",
                "MATCH (p)",
                TokenKind::Keyword,
                "// ",
            ),
            (
                Language::OntologyYaml,
                "Ontology YAML",
                "nodes: []",
                TokenKind::Keyword,
                "# ",
            ),
            (
                Language::Json,
                "Request body",
                r#""café🙂""#,
                TokenKind::String,
                "",
            ),
        ] {
            let mut app = cx.new_app();
            let (host, cx) = open_with(&mut app, |e| {
                let e = e.with_text(source).language(language);
                if language == Language::Cypher {
                    e
                } else {
                    e.aria_label(label)
                }
            });
            cx.update(|_, cx| theme::set_choice_unsaved(theme, cx));
            cx.simulate_accessibility_activation();
            assert!(cx.update(|w, _| w.debug_a11y_tree_json().unwrap().contains(label)));
            editor(&host, cx).read_with(cx, |e, _| assert_eq!(e.tokens[0].kind, first));
            cx.simulate_keystrokes("home tab");
            assert_eq!(text(&host, cx), format!("  {source}"));
            cx.simulate_keystrokes("shift-tab");
            assert_eq!(text(&host, cx), source);
            cx.simulate_keystrokes(&command("/"));
            assert_eq!(text(&host, cx), format!("{comment}{source}"));
        }
    }
}

#[gpui::test]
fn the_comment_shortcut_toggles_and_undoes_in_one_step(cx: &mut TestAppContext) {
    let (host, cx) = open("MATCH (n)\nRETURN n", cx);
    cx.simulate_keystrokes(&command("a"));
    cx.simulate_keystrokes(&command("/"));
    assert_eq!(text(&host, cx), "// MATCH (n)\n// RETURN n");
    cx.simulate_keystrokes(&command("z"));
    assert_eq!(text(&host, cx), "MATCH (n)\nRETURN n");
}

#[gpui::test]
fn find_selects_matches_and_escape_returns(cx: &mut TestAppContext) {
    let (host, cx) = open("MATCH (n)\nRETURN n.name, n.age", cx);
    let editor = editor(&host, cx);
    cx.simulate_keystrokes(&command("f"));
    assert!(editor.read_with(cx, |e, _| e.is_finding()));
    cx.simulate_input("n.");
    let (count, current) = editor.read_with(cx, |e, _| {
        let (matches, current) = e.find_matches();
        (matches.len(), current)
    });
    assert_eq!((count, current), (2, Some(0)));
    cx.simulate_keystrokes("enter");
    assert_eq!(editor.read_with(cx, |e, _| e.find_matches().1), Some(1));
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(editor.read_with(cx, |e, _| e.find_matches().1), Some(0));
    let selected = editor.read_with(cx, |e, _| e.selection());
    assert_eq!(&text(&host, cx)[selected], "n.");
    cx.simulate_keystrokes("escape");
    assert!(!editor.read_with(cx, |e, _| e.is_finding()));
    let focus = editor.read_with(cx, |e, cx| e.focus_handle(cx));
    assert!(cx.update(|window, _| focus.is_focused(window)));
    // Typing replaces the found text: the find put the selection there.
    cx.simulate_input("m.");
    assert_eq!(text(&host, cx), "MATCH (n)\nRETURN m.name, n.age");
}

#[gpui::test]
fn an_edit_clears_the_syntax_error(cx: &mut TestAppContext) {
    let (host, cx) = open("MATCH (n RETURN n", cx);
    let editor = editor(&host, cx);
    editor.update(cx, |editor, cx| {
        let text = editor.text().to_owned();
        editor.set_syntax_error(
            Some(SyntaxError {
                position: ErrorPosition::at_offset(&text, 9),
                message: "parse error".into(),
            }),
            DiagnosticPresentation::InlineSummary,
            cx,
        )
    });
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.syntax_error().is_some()));
    cx.simulate_input(")");
    assert!(editor.read_with(cx, |e, _| e.syntax_error().is_none()));
}

#[gpui::test]
fn the_api_for_completion_inserts_at_the_cursor(cx: &mut TestAppContext) {
    let (host, cx) = open("MATCH (n:)", cx);
    let editor = editor(&host, cx);
    cx.simulate_keystrokes("left");
    editor.update(cx, |editor, cx| {
        assert_eq!(editor.cursor(), 9);
        editor.insert_at_cursor("Person", cx);
    });
    cx.run_until_parked();
    assert_eq!(text(&host, cx), "MATCH (n:Person)");
    assert!(editor.read_with(cx, |e, _| e.cursor_bounds()).is_some());
    editor.update(cx, |editor, cx| editor.set_text("RETURN 1", cx));
    assert_eq!(text(&host, cx), "RETURN 1");
    cx.simulate_keystrokes(&command("z"));
    assert_eq!(text(&host, cx), "MATCH (n:Person)");
}

// ----- Long lines (issue #170) -------------------------------------------------------

#[test]
fn the_caret_is_revealed_with_a_margin_and_the_least_move() {
    let (visible, margin) = (px(400.), px(20.));
    // In view already: no move.
    assert_eq!(reveal_x(px(0.), px(100.), visible, margin), px(0.));
    // Past the right edge: just enough to show it, the margin from the edge.
    assert_eq!(reveal_x(px(0.), px(1000.), visible, margin), px(620.));
    // Before the left edge: the margin from the left.
    assert_eq!(reveal_x(px(620.), px(300.), visible, margin), px(280.));
    // At the start of the line: below 0, which the caller clamps.
    assert!(reveal_x(px(620.), px(0.), visible, margin) < px(0.));
}

#[test]
fn text_that_fits_does_not_scroll_sideways() {
    assert_eq!(max_scroll_x(px(300.), px(400.)), px(0.));
    assert_eq!(max_scroll_x(px(1000.), px(400.)), px(600.));
    assert_eq!(max_scroll_x(px(1000.), px(-5.)), px(1000.));
}

/// A panel 300 px tall that scrolls up and down, holding 100 px of space, an
/// editor 400 px wide, then 600 px more of space. The editor's text starts 100
/// px down the window.
struct Narrow {
    editor: Entity<CodeEditor>,
    panel: ScrollHandle,
}

impl Render for Narrow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            div()
                .id("panel")
                .w(px(400.))
                .h(px(300.))
                .overflow_y_scroll()
                .track_scroll(&self.panel)
                .child(div().h(px(100.)).flex_none())
                .child(self.editor.clone())
                .child(div().h(px(600.)).flex_none()),
        )
    }
}

/// A statement of 500 characters on one line.
fn long_line() -> String {
    let line = format!("RETURN {}", "n".repeat(493));
    assert_eq!(line.chars().count(), 500);
    line
}

fn open_narrow<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<Narrow>, &'a mut VisualTestContext) {
    cx.update(|cx| {
        theme::init_for_tests(ThemeChoice::Dark, cx);
        crate::ui::init(cx);
        cx.bind_keys(registered_key_bindings());
    });
    let text = text.to_owned();
    let (narrow, cx) = cx.add_window_view(move |window, cx| {
        let editor = cx.new(|cx| CodeEditor::new(cx).with_text(&text));
        window.focus(&editor.focus_handle(cx), cx);
        Narrow {
            editor,
            panel: ScrollHandle::new(),
        }
    });
    cx.run_until_parked();
    (narrow, cx)
}

fn narrow_editor(narrow: &Entity<Narrow>, cx: &mut VisualTestContext) -> Entity<CodeEditor> {
    narrow.read_with(cx, |narrow, _| narrow.editor.clone())
}

fn scroll_x(editor: &Entity<CodeEditor>, cx: &mut VisualTestContext) -> Pixels {
    editor.read_with(cx, |e, _| e.scroll_x)
}

/// The text area as last drawn: from the gutter's edge to the editor's right.
fn text_area(editor: &Entity<CodeEditor>, cx: &mut VisualTestContext) -> (Pixels, Pixels) {
    editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().expect("drawn");
        (layout.text_left, layout.bounds.right())
    })
}

/// Scrolls by `delta` pixels with the pointer at `at`, then lets the view redraw.
fn wheel(cx: &mut VisualTestContext, at: (f32, f32), delta: (f32, f32)) {
    cx.simulate_event(ScrollEvent {
        position: point(px(at.0), px(at.1)),
        delta: ScrollDelta::Pixels(point(px(delta.0), px(delta.1))),
        ..Default::default()
    });
    cx.run_until_parked();
}

/// Acceptance for #170: on a 500-character line, moving the caret to the end
/// shows it, and Home brings the line's start back.
#[gpui::test]
fn the_caret_at_the_end_of_a_long_line_is_in_view(cx: &mut TestAppContext) {
    let (narrow, cx) = open_narrow(&long_line(), cx);
    let editor = narrow_editor(&narrow, cx);
    cx.simulate_keystrokes("home");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 0);
    assert_eq!(scroll_x(&editor, cx), px(0.));
    let (left, right) = text_area(&editor, cx);
    let line_width = editor.read_with(cx, |e, _| e.layout.as_ref().unwrap().lines[0].width);
    assert!(
        left + line_width > right,
        "the line is wider than the editor: {line_width:?} in {left:?}..{right:?}"
    );

    cx.simulate_keystrokes("end");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 500);
    assert!(scroll_x(&editor, cx) > px(0.), "the text scrolled sideways");
    let caret = editor
        .read_with(cx, |e, _| e.cursor_bounds())
        .expect("drawn");
    assert!(
        caret.left() >= left && caret.right() <= right,
        "the caret {caret:?} is inside the text area {left:?}..{right:?}"
    );

    cx.simulate_keystrokes("home");
    assert_eq!(scroll_x(&editor, cx), px(0.), "back to the start");
    let caret = editor
        .read_with(cx, |e, _| e.cursor_bounds())
        .expect("drawn");
    assert_eq!(caret.left(), left);
}

#[gpui::test]
fn typing_at_the_end_of_a_long_line_keeps_the_caret_in_view(cx: &mut TestAppContext) {
    let (narrow, cx) = open_narrow("RETURN ", cx);
    let editor = narrow_editor(&narrow, cx);
    cx.simulate_keystrokes("end");
    cx.simulate_input(&"n".repeat(300));
    let (left, right) = text_area(&editor, cx);
    let caret = editor
        .read_with(cx, |e, _| e.cursor_bounds())
        .expect("drawn");
    assert!(caret.left() >= left && caret.right() <= right);
    assert!(scroll_x(&editor, cx) > px(0.));
    // Taking the text away brings the scroll back in range.
    editor.update(cx, |editor, cx| editor.set_text("RETURN 1", cx));
    cx.run_until_parked();
    assert_eq!(scroll_x(&editor, cx), px(0.));
}

#[gpui::test]
fn a_sideways_scroll_moves_the_text_and_not_the_panel(cx: &mut TestAppContext) {
    let (narrow, cx) = open_narrow(&long_line(), cx);
    let editor = narrow_editor(&narrow, cx);
    let panel = |narrow: &Entity<Narrow>, cx: &mut VisualTestContext| {
        narrow.read_with(cx, |n, _| n.panel.offset())
    };
    // The editor's first line is about 110 px down the window.
    wheel(cx, (200., 112.), (-120., 0.));
    assert_eq!(scroll_x(&editor, cx), px(120.));
    assert_eq!(panel(&narrow, cx), point(px(0.), px(0.)), "the panel stays");
    wheel(cx, (200., 112.), (-80., 10.));
    assert_eq!(scroll_x(&editor, cx), px(200.), "mainly sideways");
    assert_eq!(panel(&narrow, cx), point(px(0.), px(0.)));
    wheel(cx, (200., 112.), (500., 0.));
    assert_eq!(scroll_x(&editor, cx), px(0.), "not past the start");
    wheel(cx, (200., 112.), (-100_000., 0.));
    let max = editor.read_with(cx, |e, _| e.layout.as_ref().unwrap().max_scroll_x());
    assert!(max > px(0.));
    assert_eq!(scroll_x(&editor, cx), max, "not past the end");
    // A mainly vertical scroll is not the editor's: the panel takes it.
    wheel(cx, (200., 112.), (0., -50.));
    assert_eq!(scroll_x(&editor, cx), max);
    assert!(panel(&narrow, cx).y < px(0.), "the panel scrolled");
}

#[gpui::test]
fn a_click_after_a_sideways_scroll_lands_where_it_points(cx: &mut TestAppContext) {
    let (narrow, cx) = open_narrow(&long_line(), cx);
    let editor = narrow_editor(&narrow, cx);
    cx.simulate_keystrokes("home end");
    assert!(scroll_x(&editor, cx) > px(0.));
    let target = 480;
    let (at, top, left, right) = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        let x = layout.text_origin_x() + layout.lines[0].x_for_index(target);
        (
            x,
            layout.row_top(0),
            layout.text_left,
            layout.bounds.right(),
        )
    });
    assert!(left < at && at < right, "{at:?} is in view");
    cx.simulate_click(point(at + px(1.), top + px(4.)), Modifiers::none());
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), target);
    // A click on the gutter goes to the first column in view, not the line start.
    cx.simulate_click(point(left - px(4.), top + px(4.)), Modifiers::none());
    cx.run_until_parked();
    assert!(editor.read_with(cx, |e, _| e.cursor()) > 0);
}

// ----- Completion (issue #22) ---------------------------------------------------------

/// A small source: three labels, properties of two, one function.
fn completion_source() -> std::sync::Arc<relatitor_core::cypher::CompletionSource> {
    use relatitor_core::cypher::{CompletionSource, Routine};
    let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut source = CompletionSource {
        labels: names(&["City", "Company", "Person"]),
        relationship_types: names(&["WORKS_AT"]),
        functions: vec![Routine {
            name: "count".into(),
            description: "Counts rows.".into(),
        }],
        ..CompletionSource::default()
    };
    source
        .label_properties
        .insert("Person".into(), names(&["age", "name"]));
    source
        .label_properties
        .insert("City".into(), names(&["country", "name"]));
    std::sync::Arc::new(source)
}

/// An editor with `text` and the small source, focused, the cursor at the end.
fn completing<'a>(
    text: &str,
    cx: &'a mut TestAppContext,
) -> (Entity<Host>, &'a mut VisualTestContext) {
    let (host, cx) = open(text, cx);
    let editor = editor(&host, cx);
    editor.update(cx, |editor, cx| {
        editor.set_completion_source(Some(completion_source()), cx)
    });
    cx.simulate_keystrokes(&command("a"));
    cx.simulate_keystrokes("right");
    cx.run_until_parked();
    (host, cx)
}

fn items(host: &Entity<Host>, cx: &mut VisualTestContext) -> Option<Vec<String>> {
    let editor = editor(host, cx);
    editor.read_with(cx, |e, _| {
        e.completion_items()
            .map(|items| items.iter().map(|i| i.label.clone()).collect())
    })
}

fn is_completing(host: &Entity<Host>, cx: &mut VisualTestContext) -> bool {
    let editor = editor(host, cx);
    editor.read_with(cx, |e, _| e.is_completing())
}

/// Whether the list was drawn in the last frame.
fn list_drawn(cx: &mut VisualTestContext) -> bool {
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    cx.debug_bounds("completion-list").is_some()
}

#[gpui::test]
fn typing_a_label_colon_offers_the_labels(cx: &mut TestAppContext) {
    let (host, cx) = completing("", cx);
    cx.simulate_input("MATCH (m:");
    assert_eq!(
        items(&host, cx),
        Some(vec!["City".into(), "Company".into(), "Person".into()])
    );
    assert!(list_drawn(cx), "the list is drawn under the caret");
    cx.simulate_input("P");
    assert_eq!(items(&host, cx), Some(vec!["Person".into()]));
    // Any other key keeps editing: the list follows, or closes.
    cx.simulate_input("x");
    assert_eq!(text(&host, cx), "MATCH (m:Px");
    assert!(!is_completing(&host, cx), "nothing matches: closed");
    cx.simulate_keystrokes("backspace");
    assert_eq!(text(&host, cx), "MATCH (m:P");
    assert!(!is_completing(&host, cx), "a backspace does not open it");
}

#[gpui::test]
fn tab_and_enter_accept_and_escape_closes(cx: &mut TestAppContext) {
    let (host, cx) = completing("", cx);
    cx.simulate_input("MATCH (m:C");
    assert_eq!(
        items(&host, cx),
        Some(vec!["City".into(), "Company".into()])
    );
    cx.simulate_keystrokes("down");
    let editor = editor(&host, cx);
    assert_eq!(
        editor.read_with(cx, |e, _| e.completion_selected()),
        Some(1)
    );
    cx.simulate_keystrokes("up up");
    assert_eq!(
        editor.read_with(cx, |e, _| e.completion_selected()),
        Some(1),
        "up wraps"
    );
    cx.simulate_keystrokes("tab");
    assert_eq!(text(&host, cx), "MATCH (m:Company");
    assert!(!is_completing(&host, cx));
    // One undo takes the accepted name back out.
    cx.simulate_keystrokes(&command("z"));
    assert_eq!(text(&host, cx), "MATCH (m:C");

    cx.simulate_keystrokes("end");
    cx.simulate_input(") RETURN m.");
    assert!(is_completing(&host, cx));
    cx.simulate_keystrokes("escape");
    assert!(!is_completing(&host, cx), "Escape closes");
    assert_eq!(text(&host, cx), "MATCH (m:C) RETURN m.");
    cx.simulate_keystrokes("ctrl-space");
    assert!(is_completing(&host, cx), "Ctrl-Space opens it again");
    cx.simulate_keystrokes("enter");
    assert!(!is_completing(&host, cx));
    assert!(
        !text(&host, cx).contains('\n'),
        "Enter accepted rather than broke the line"
    );
}

#[gpui::test]
fn the_bound_labels_properties_come_first_as_typed(cx: &mut TestAppContext) {
    let (host, cx) = completing("", cx);
    cx.simulate_input("MATCH (c:City) RETURN c.");
    assert_eq!(
        items(&host, cx),
        Some(vec!["country".into(), "name".into(), "age".into()])
    );
}

#[gpui::test]
fn the_editors_keys_work_as_before_without_the_list(cx: &mut TestAppContext) {
    let (host, cx) = completing("RETURN 1", cx);
    assert!(!is_completing(&host, cx));
    cx.simulate_keystrokes("home tab");
    assert_eq!(text(&host, cx), "  RETURN 1", "Tab indents");
    cx.simulate_keystrokes("end enter");
    assert_eq!(text(&host, cx), "  RETURN 1\n  ", "Enter breaks the line");
    // Two letters open the list, and a space closes it.
    cx.simulate_input("co");
    assert_eq!(
        items(&host, cx),
        Some(vec!["CONSTRAINT".into(), "CONTAINS".into(), "count".into()])
    );
    cx.simulate_input(" ");
    assert!(!is_completing(&host, cx));
    // The arrows move the caret again.
    cx.simulate_keystrokes("up");
    let editor = editor(&host, cx);
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 5);
}

#[gpui::test]
fn only_typing_opens_the_list(cx: &mut TestAppContext) {
    let (host, cx) = completing("", cx);
    let editor = editor(&host, cx);
    editor.update(cx, |editor, cx| editor.set_text("MATCH (m:", cx));
    cx.run_until_parked();
    assert!(!is_completing(&host, cx), "set_text does not open it");
    editor.update(cx, |editor, cx| editor.insert_at_cursor("Ci", cx));
    cx.run_until_parked();
    assert!(
        !is_completing(&host, cx),
        "insert_at_cursor does not open it"
    );
    // Moving the caret out of the word closes an open list.
    cx.simulate_keystrokes("ctrl-space");
    assert!(is_completing(&host, cx));
    cx.simulate_keystrokes("home");
    assert!(!is_completing(&host, cx));
}

/// Issue #275: on macOS Option-Escape opens the list as Ctrl-Space does, from
/// the registry's bindings alone, and leaves the text as it was. Escape still
/// closes it.
#[cfg(target_os = "macos")]
#[gpui::test]
fn option_escape_opens_the_list_on_macos(cx: &mut TestAppContext) {
    let (host, cx) = completing("", cx);
    let editor = editor(&host, cx);
    editor.update(cx, |editor, cx| editor.set_text("MATCH (m:C", cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("end");
    assert!(!is_completing(&host, cx));
    cx.simulate_keystrokes("alt-escape");
    assert!(is_completing(&host, cx), "Option-Escape opens it");
    assert_eq!(
        items(&host, cx),
        Some(vec!["City".into(), "Company".into()])
    );
    assert_eq!(text(&host, cx), "MATCH (m:C");
    cx.simulate_keystrokes("alt-escape");
    assert!(is_completing(&host, cx), "a second press keeps it open");
    cx.simulate_keystrokes("escape");
    assert!(!is_completing(&host, cx), "Escape closes");
    assert_eq!(text(&host, cx), "MATCH (m:C");
}

#[gpui::test]
fn without_a_source_nothing_opens(cx: &mut TestAppContext) {
    let (host, cx) = open("", cx);
    cx.simulate_input("MATCH (m:");
    assert!(!is_completing(&host, cx));
    cx.simulate_keystrokes("ctrl-space");
    assert!(!is_completing(&host, cx));
    assert_eq!(text(&host, cx), "MATCH (m:");
}

#[gpui::test]
fn the_list_closes_when_the_focus_leaves(cx: &mut TestAppContext) {
    let (host, cx) = completing("", cx);
    cx.simulate_input("MATCH (m:");
    assert!(is_completing(&host, cx));
    host.update_in(cx, |host, window, cx| window.focus(&host.focus_handle, cx));
    cx.run_until_parked();
    assert!(!list_drawn(cx));
    assert!(!is_completing(&host, cx));
}

#[test]
fn the_selected_row_stays_in_view() {
    use super::complete::{VISIBLE_ROWS, first_visible};
    assert_eq!(first_visible(0, 3), 0);
    assert_eq!(first_visible(VISIBLE_ROWS - 1, 20), 0);
    assert_eq!(first_visible(VISIBLE_ROWS, 20), 1);
    assert_eq!(first_visible(19, 20), 20 - VISIBLE_ROWS);
}

// ----- Loading a statement (issue #268) -------------------------------------------

/// A long statement loaded into the editor shows from its first character,
/// even when the editor had scrolled to the end of an earlier line.
#[gpui::test]
fn a_statement_loaded_at_the_start_shows_its_first_character(cx: &mut TestAppContext) {
    let (narrow, cx) = open_narrow("RETURN 1", cx);
    let editor = narrow_editor(&narrow, cx);
    // Scroll sideways first: set_text leaves the cursor at the end.
    editor.update(cx, |e, cx| e.set_text(&long_line(), cx));
    cx.run_until_parked();
    assert!(scroll_x(&editor, cx) > px(0.), "set_text shows the end");

    let statement = format!("MATCH (n) RETURN {}", "n.name, ".repeat(60));
    editor.update(cx, |e, cx| e.set_text_at_start(&statement, cx));
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 0);
    assert_eq!(editor.read_with(cx, |e, _| e.selection()), 0..0);
    assert_eq!(scroll_x(&editor, cx), px(0.));
    let (left, right) = text_area(&editor, cx);
    let (origin, line_width) = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().expect("drawn");
        (layout.text_origin_x(), layout.lines[0].width)
    });
    assert!(
        left + line_width > right,
        "the statement is wider than the editor: {line_width:?} in {left:?}..{right:?}"
    );
    assert_eq!(origin, left, "'MATCH' starts at the text area's left edge");
    assert_eq!(editor.read_with(cx, |e, _| e.scroll.offset().y), px(0.));
}

/// Loading at the start is one edit: one undo brings the earlier text back.
#[gpui::test]
fn loading_at_the_start_undoes_in_one_step(cx: &mut TestAppContext) {
    let (host, cx) = open("", cx);
    let editor = editor(&host, cx);
    editor.update(cx, |e, cx| e.set_text("RETURN 1", cx));
    let depth = editor.read_with(cx, |e, _| e.undo_depth());
    editor.update(cx, |e, cx| e.set_text_at_start("MATCH (n) RETURN n", cx));
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.undo_depth()), depth + 1);
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 0);
    cx.simulate_keystrokes(&command("z"));
    assert_eq!(text(&host, cx), "RETURN 1");
}

#[gpui::test]
fn query_wrap_keeps_unicode_selection_hit_testing_and_underlines(cx: &mut TestAppContext) {
    let text = format!("MATCH (p:`{}`) RETURNN p", "café🙂".repeat(30));
    let (host, cx) = open(&text, cx);
    let editor = editor(&host, cx);
    cx.simulate_resize(size(px(340.), px(800.)));
    let error = text.find("RETURNN").unwrap();
    editor.update(cx, |e, cx| {
        e.toggle_wrap(cx);
        e.set_syntax_error(
            Some(SyntaxError {
                position: ErrorPosition::at_offset(&text, error),
                message: "parse error".into(),
            }),
            DiagnosticPresentation::InlineSummary,
            cx,
        );
    });
    cx.run_until_parked();
    let second = editor.read_with(cx, |e, _| {
        let layout = e.layout.as_ref().unwrap();
        assert!(layout.lines.len() > 3);
        assert!(
            layout
                .lines
                .iter()
                .all(|line| line.width + layout.text_left <= layout.bounds.right())
        );
        let range = error_range(&text, &e.tokens, e.syntax_error().unwrap().position.offset);
        let mut underlined = String::new();
        for source in layout.rows.rows() {
            let row = &source.range;
            let mut at = row.start;
            for run in line_runs(
                &text,
                &e.tokens,
                row.clone(),
                None,
                std::slice::from_ref(&range),
                &font(MONO_FAMILY),
                &Theme::dark(),
            ) {
                if run.underline.is_some_and(|u| u.wavy) {
                    underlined.push_str(&text[at..at + run.len]);
                }
                at += run.len;
            }
        }
        assert_eq!(underlined, "RETURNN");
        layout.rows.rows()[1].range.start
    });
    cx.simulate_keystrokes("home shift-down");
    assert_eq!(editor.read_with(cx, |e, _| e.selection()), 0..second);
    cx.simulate_keystrokes(&command("c"));
    assert_eq!(clipboard(cx).unwrap(), text[..second]);
    cx.simulate_keystrokes("up");
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), 0);
    let start = text[..error].encode_utf16().count();
    let target = cx.update(|window, cx| {
        editor.update(cx, |e, cx| {
            let rect = e
                .bounds_for_range(start..start, Bounds::default(), window, cx)
                .unwrap();
            assert_eq!(
                e.character_index_for_point(rect.center(), window, cx),
                Some(start)
            );
            rect.center()
        })
    });
    cx.simulate_click(target, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(editor.read_with(cx, |e, _| e.cursor()), error);
}

#[gpui::test]
fn query_wrap_pointer_and_vertical_movement_agree_at_unicode_endpoints(cx: &mut TestAppContext) {
    let statement = format!("{}\ncafé‐{}", "W".repeat(25), "é".repeat(90));
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (host, cx) = open_with(&mut app, |e| e.soft_wrap().with_text(&statement));
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        cx.simulate_resize(size(px(340.), px(800.)));
        cx.simulate_keystrokes("home up up up up up up end");
        let editor = editor(&host, cx);
        let (target, expected, boundary, next_start) = editor.read_with(cx, |e, _| {
            let layout = e.layout.as_ref().unwrap();
            let cursor = statement.find('\n').unwrap();
            assert_eq!(e.cursor(), cursor);
            let row = layout.rows.row_of(cursor) + 1;
            let boundary = layout.rows.rows()[row].range.end;
            assert!(layout.rows.ends_at_soft_break(row));
            assert!(
                layout.row_x(row - 1, cursor) > layout.lines[row].width,
                "target row: {:?}",
                layout.lines[row].text
            );
            let expected = e.buffer.previous_boundary(boundary);
            assert!(
                statement[expected..boundary].len() > 1 || statement[..expected].ends_with('é')
            );
            let point = point(
                layout.text_origin_x() + layout.row_x(row - 1, cursor),
                layout.row_top(row) + layout.line_height / 2.,
            );
            (
                point,
                expected,
                boundary,
                layout.caret_bounds(boundary).unwrap().center(),
            )
        });
        cx.simulate_keystrokes("shift-down");
        assert_eq!(
            editor.read_with(cx, |e, _| e.selection()),
            statement.find('\n').unwrap()..expected
        );
        cx.simulate_click(target, Modifiers::none());
        assert_eq!(editor.read_with(cx, |e, _| e.cursor()), expected);
        cx.simulate_click(next_start, Modifiers::none());
        assert_eq!(editor.read_with(cx, |e, _| e.cursor()), boundary);
    }
}

#[gpui::test]
fn query_wrap_reveals_the_caret_after_reflow_and_scrolls_back_on_load(cx: &mut TestAppContext) {
    let statement = format!("RETURN '{}'", "long name ".repeat(60));
    let (host, cx) = open(&statement, cx);
    let editor = editor(&host, cx);
    cx.simulate_resize(size(px(400.), px(800.)));
    editor.update(cx, |e, cx| {
        e.set_height(EditorHeight::MaxLines(4), cx);
        e.toggle_wrap(cx);
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("end");
    cx.update(|window, cx| window.simulate_next_frame(cx));
    editor.read_with(cx, |e, _| {
        assert!(e.scroll.offset().y < px(0.));
        let caret = e.cursor_bounds().unwrap();
        let view = e.scroll.bounds();
        assert!(
            view.contains(&caret.origin)
                && caret.bottom() <= view.bottom()
                && caret.right() <= view.right(),
            "{caret:?} {view:?}"
        );
    });
    editor.update(cx, |e, cx| e.set_text_at_start(&statement, cx));
    cx.run_until_parked();
    editor.read_with(cx, |e, _| {
        assert_eq!(e.scroll.offset().y, px(0.));
        assert_eq!(e.cursor(), 0);
        assert!(
            e.scroll
                .bounds()
                .contains(&e.cursor_bounds().unwrap().origin)
        );
    });
}

#[gpui::test]
fn query_wrap_keeps_a_moving_unicode_caret_visible_in_both_modes(cx: &mut TestAppContext) {
    let statement = format!(
        "{}RETURN '{}'",
        "RETURN '東京🙂'\n".repeat(9),
        "café🙂 ".repeat(32)
    );
    for choice in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mut app = cx.new_app();
        let (host, cx) = open_with(&mut app, |e| e.max_lines(4));
        cx.update(|_, cx| theme::set_choice_unsaved(choice, cx));
        let editor = editor(&host, cx);
        let visible = |cx: &mut VisualTestContext| {
            editor.read_with(cx, |e, _| {
                let caret = e.cursor_bounds().unwrap();
                let viewport = e.scroll.bounds();
                assert!(
                    viewport.contains(&caret.origin)
                        && caret.bottom() <= viewport.bottom()
                        && caret.right() <= viewport.right(),
                    "{caret:?} {viewport:?}"
                );
                e.scroll.offset().y
            })
        };
        for wrap in [false, true] {
            cx.simulate_resize(size(px(640.), px(600.)));
            editor.update(cx, |e, cx| {
                if e.wraps() != wrap {
                    e.toggle_wrap(cx);
                }
                e.set_text_at_start(&statement, cx);
            });
            cx.run_until_parked();
            assert_eq!(visible(cx), px(0.));
            cx.simulate_keystrokes("down down down down down down down down down end");
            let offset = visible(cx);
            assert!(offset < px(0.));
            assert_eq!(editor.read_with(cx, |e, _| e.cursor()), statement.len());
            assert_eq!(scroll_x(&editor, cx) > px(0.), !wrap);
            cx.update(|window, cx| {
                let e = editor.read(cx);
                let layout = e.layout.as_ref().unwrap();
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let labels = build_gutter(layout, wrap, |label| {
                    let run = style.to_run(label.len());
                    window
                        .text_system()
                        .shape_line(label.into(), font_size, &[run], None)
                });
                let numbers = labels
                    .iter()
                    .filter(|label| label.glyph.text.starts_with(|c: char| c.is_ascii_digit()));
                let expected = layout
                    .rows
                    .rows()
                    .iter()
                    .enumerate()
                    .filter_map(|(row, source)| {
                        Some((source.line_number?.to_string(), layout.row_top(row)))
                    });
                assert!(
                    numbers
                        .map(|label| (label.glyph.text.to_string(), label.origin.y))
                        .eq(expected)
                );
                assert_eq!(
                    labels.iter().any(|label| label.glyph.text.as_ref() == "←"),
                    !wrap
                );
            });
            if wrap {
                cx.simulate_resize(size(px(300.), px(600.)));
                cx.run_until_parked();
                assert!(visible(cx) < offset, "the narrower width adds more rows");
            }
            cx.simulate_keystrokes("home up up up up up up up up up");
            assert!(visible(cx) > offset);
            editor.update(cx, |e, cx| e.set_text_at_start(&statement, cx));
            cx.run_until_parked();
            assert_eq!(visible(cx), px(0.));
            assert_eq!(scroll_x(&editor, cx), px(0.));
        }
    }
}
