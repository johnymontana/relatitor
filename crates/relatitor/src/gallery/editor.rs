//! The gallery's Cypher editor section (issue #21): the design brief's
//! three-line statement, a statement with a string and a parameter, and a broken
//! one. Explain (or Cmd-Enter in an editor) explains the text on an in-memory
//! store, off the UI thread, and shows the engine's error at its position.
//! Every editor completes from a small fixed source (issue #22): type `:` in
//! a pattern, `m.`, `$` or two letters, or press Ctrl-Space (or Option-Escape
//! on macOS).

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, Entity, SharedString, Subscription, Task,
    Window, div, prelude::*,
};
use relatitor_core::cypher::{CompletionSource, Routine, complete, error_position};
use relatitor_core::engine::RelateEngine;
use relatitor_core::session::{Location, Params, Session, SessionError};

use crate::icons::Icon;
use crate::theme::ActiveTheme;
use crate::typography::{CAPTION, SMALL};
use crate::ui::button::Button;
use crate::ui::code_editor::{self, CodeEditor, DiagnosticPresentation, EditorEvent, SyntaxError};

use super::Gallery;

/// The statement the design brief shows in the Query workspace
/// (`docs/design/screens.md`, section C).
pub const BRIEF_EXAMPLE: &str = "MATCH (m:Message)-[:MENTIONS]->(e:Entity)\n\
                                 OPTIONAL MATCH (s:Statement)-[:ABOUT]->(e)\n\
                                 RETURN m, e, s LIMIT 25";

/// A statement with a string, a parameter, a number and a comment.
pub const STRING_AND_PARAMETER: &str = "// Who mentions Ada?\n\
                                        MATCH (m:Message)-[:MENTIONS]->(e:Entity)\n\
                                        WHERE e.name = 'Ada' AND m.id = $id\n\
                                        RETURN m.text AS text, count(e) AS n LIMIT 10";

/// A statement the engine refuses, with its position.
pub const BROKEN: &str = "MATCH (m:Message\nRETURN m LIMIT 5";

/// What the section's editors complete from: the brief's labels and types,
/// a few properties, functions, procedures and parameters. No store.
pub fn sample_completion_source() -> CompletionSource {
    let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let routine = |name: &str, description: &str| Routine {
        name: name.into(),
        description: description.into(),
    };
    let mut label_properties = BTreeMap::new();
    label_properties.insert("Entity".to_owned(), names(&["kind", "name"]));
    label_properties.insert("Message".to_owned(), names(&["id", "sent", "text"]));
    label_properties.insert("Statement".to_owned(), names(&["claim", "confidence"]));
    let mut type_properties = BTreeMap::new();
    type_properties.insert("MENTIONS".to_owned(), names(&["offset"]));
    CompletionSource {
        labels: names(&["Entity", "Message", "Statement"]),
        relationship_types: names(&["ABOUT", "MENTIONS"]),
        label_properties,
        type_properties,
        functions: vec![
            routine("collect", "Collects values into a list."),
            routine("count", "Counts the rows or the values that are not null."),
            routine("toLower", "The string in lower case."),
            routine("toUpper", "The string in upper case."),
        ],
        procedures: vec![
            routine("db.labels", "Lists the labels in the database."),
            routine("db.relationshipTypes", "Lists the relationship types."),
        ],
        parameters: names(&["id", "limit"]),
    }
}

/// One editor in the section, and what its last Explain said.
struct Sample {
    title: &'static str,
    editor: Entity<CodeEditor>,
    status: SharedString,
    explaining: Option<Task<()>>,
}

/// The section's editors and their Explain results.
pub struct EditorDemo {
    samples: Vec<Sample>,
    _subscriptions: Vec<Subscription>,
}

impl EditorDemo {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        // Run (Cmd-Enter) comes from the action registry, which the gallery's
        // window does not otherwise bind.
        cx.bind_keys(code_editor::registered_key_bindings());
        let mut samples = Vec::new();
        let mut subscriptions = Vec::new();
        let source = Arc::new(sample_completion_source());
        for (index, (title, text)) in [
            ("The design brief's statement", BRIEF_EXAMPLE),
            ("A string, a parameter and a comment", STRING_AND_PARAMETER),
            ("A statement with a syntax error", BROKEN),
        ]
        .into_iter()
        .enumerate()
        {
            let editor = cx.new(|cx| {
                let mut editor = CodeEditor::new(cx).with_text(text).max_lines(8);
                editor.set_completion_source(Some(source.clone()), cx);
                editor
            });
            subscriptions.push(cx.subscribe(
                &editor,
                move |gallery, _, event: &EditorEvent, cx| {
                    if *event == EditorEvent::Run {
                        gallery.demo.activated(format!("run editor {}", index + 1));
                        explain(gallery, index, cx);
                    }
                },
            ));
            samples.push(Sample {
                title,
                editor,
                status: "Explain checks the statement on an empty store in memory.".into(),
                explaining: None,
            });
        }
        Self {
            samples,
            _subscriptions: subscriptions,
        }
    }

    /// The editor of sample `index`, for the tests.
    #[cfg(test)]
    pub fn editor(&self, index: usize) -> Entity<CodeEditor> {
        self.samples[index].editor.clone()
    }
}

/// What Explain found.
enum Explained {
    Valid,
    Refused(SessionError),
    NoStore(SessionError),
}

/// Explains sample `index`'s text in the background and shows the result.
fn explain(gallery: &mut Gallery, index: usize, cx: &mut Context<Gallery>) {
    let Some(sample) = gallery.editor.samples.get_mut(index) else {
        return;
    };
    let text = sample.editor.read(cx).text().to_owned();
    let statement = text.clone();
    let task = cx.background_spawn(async move {
        match Session::open_snapshot(&RelateEngine, &Location::Memory) {
            Ok(session) => match session.explain(statement, Params::new()).wait() {
                Ok(_) => Explained::Valid,
                Err(err) => Explained::Refused(err),
            },
            Err(err) => Explained::NoStore(err),
        }
    });
    sample.status = "Explaining…".into();
    // A newer Explain of the same editor replaces, and so cancels, this one.
    sample.explaining = Some(cx.spawn(async move |this, cx| {
        let explained = task.await;
        this.update(cx, |gallery, cx| show(gallery, index, &text, explained, cx))
            .ok();
    }));
    cx.notify();
}

fn show(
    gallery: &mut Gallery,
    index: usize,
    text: &str,
    explained: Explained,
    cx: &mut Context<Gallery>,
) {
    let Some(sample) = gallery.editor.samples.get_mut(index) else {
        return;
    };
    // The text may have changed while the engine looked at it.
    let current = sample.editor.read(cx).text() == text;
    let (status, error) = match explained {
        Explained::Valid => (
            "Explain: the engine accepts the statement.".to_owned(),
            None,
        ),
        Explained::NoStore(err) => (format!("Explain could not open a store: {err}"), None),
        Explained::Refused(err) => match error_position(text, &err) {
            Some(position) => (
                format!(
                    "Explain: the engine refuses it at line {}, column {}.",
                    position.line, position.column
                ),
                Some(SyntaxError {
                    position,
                    message: err.to_string(),
                }),
            ),
            None => (
                format!(
                    "Explain: {} (the engine gives no position for this error)",
                    err.to_string().lines().next().unwrap_or_default()
                ),
                None,
            ),
        },
    };
    sample.status = status.into();
    if current {
        sample.editor.update(cx, |editor, cx| {
            editor.set_syntax_error(error, DiagnosticPresentation::InlineSummary, cx)
        });
    }
    cx.notify();
}

/// The section: each editor with its Explain button and result.
pub fn editor(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let keys = if cfg!(target_os = "macos") {
        "⌘↵ explains here (in the app it runs) · Tab indents · Esc then Tab leaves · \
         ⌘/ comments · ⌘F finds · ⌘Z and ⇧⌘Z undo and redo · ⌃Space or ⌥⎋ completes"
    } else {
        "Ctrl+Enter explains here (in the app it runs) · Tab indents · Esc then Tab leaves · \
         Ctrl+/ comments · Ctrl+F finds · Ctrl+Z and Ctrl+Y undo and redo · Ctrl+Space completes"
    };
    div()
        .flex()
        .flex_col()
        .gap_4()
        .max_w(gpui::px(760.))
        .child(SMALL.apply(div()).text_color(theme.muted).child(keys))
        .children(
            gallery
                .editor
                .samples
                .iter()
                .enumerate()
                .map(|(index, sample)| {
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_color(theme.muted)
                                .child(CAPTION.text(sample.title)),
                        )
                        .child(sample.editor.clone())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    Button::new(
                                        ElementId::Name(format!("explain-{index}").into()),
                                        "Explain",
                                    )
                                    .icon(Icon::Plan)
                                    .on_click(cx.listener(
                                        move |gallery, _, _, cx| {
                                            gallery
                                                .demo
                                                .activated(format!("explain editor {}", index + 1));
                                            explain(gallery, index, cx);
                                        },
                                    )),
                                )
                                .child(
                                    SMALL
                                        .apply(div())
                                        .text_color(theme.muted)
                                        .child(sample.status.clone()),
                                ),
                        )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_color(theme.muted)
                        .child(CAPTION.text("The completion list after m. in a RETURN")),
                )
                .child(completion_preview(&theme)),
        )
        .into_any_element()
}

/// The completion list as it shows under `MATCH (m:Message) RETURN m.`, drawn
/// in place so both themes can be checked without typing.
fn completion_preview(theme: &crate::theme::Theme) -> AnyElement {
    let text = "MATCH (m:Message) RETURN m.";
    let found = complete(&sample_completion_source(), text, text.len());
    code_editor::preview_list(&found.items, 1, theme)
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use relatitor_core::settings::ThemeChoice;

    use super::*;
    use crate::gallery::section_index;
    use crate::theme;

    /// The acceptance criterion: a statement with a syntax error shows the
    /// engine's message at the reported column, through the real engine.
    #[gpui::test]
    fn explain_shows_the_engine_error_at_its_column(cx: &mut TestAppContext) {
        cx.update(|cx| {
            theme::init_for_tests(ThemeChoice::Light, cx);
            crate::ui::init(cx);
        });
        let (gallery, cx) =
            cx.add_window_view(|window, cx| Gallery::new(section_index("editor"), window, cx));
        cx.run_until_parked();
        let broken = gallery.read_with(cx, |g, _| g.editor.editor(2));
        let brief = gallery.read_with(cx, |g, _| g.editor.editor(0));
        gallery.update(cx, |gallery, cx| {
            explain(gallery, 0, cx);
            explain(gallery, 2, cx);
        });
        cx.run_until_parked();
        let error = broken
            .read_with(cx, |editor, _| editor.syntax_error().cloned())
            .expect("the broken statement shows an error");
        assert_eq!((error.position.line, error.position.column), (2, 1));
        assert!(error.message.contains("parse error"), "{}", error.message);
        assert!(brief.read_with(cx, |editor, _| editor.syntax_error().is_none()));
        let statuses = gallery.read_with(cx, |g, _| {
            g.editor
                .samples
                .iter()
                .map(|sample| sample.status.to_string())
                .collect::<Vec<_>>()
        });
        assert!(statuses[0].contains("accepts"), "{statuses:?}");
        assert!(statuses[2].contains("line 2, column 1"), "{statuses:?}");
    }
}
