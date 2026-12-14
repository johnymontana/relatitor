---
type: ADR
id: ADR-0010
number: 10
title: "Scope plain-key bindings to GPUI focus"
status: accepted
date:
  __type: date
  value: 2026-12-11
phases:
  - 0
  - 1
IN_AREA:
  - "[[Area/graph-surface]]"
DEPENDS_ON:
  - "[[ADR/0008-nvl-in-a-web-view]]"
---
# ADR-0010: Scope plain-key bindings to GPUI focus

## Context

The real-input pass on macOS showed that while the graph page has focus, the page sees a plain key first and GPUI key bindings then fire as well. Backspace typed in the page triggered a GPUI delete binding. Command shortcuts go to GPUI, and the page sees only the modifier.

## Decision

GPUI bindings for plain keys are scoped to GPUI focus contexts, so they do not fire while the graph page has the keyboard. Command shortcuts stay global. Text entry inside the page gets its own handling for copy, paste and undo.

## Consequences

- A destructive plain-key action can never be triggered by typing in the page.
- In-page text fields need a check for copy, paste, undo and input methods before the inline editor ships on any platform that uses one.
- 2026-12-11, issue #14 (PR #116) built this on macOS. A keystroke interceptor stops every plain key while the page's focus handle is focused, so no plain-key binding fires from the page. Command shortcuts still reach GPUI. The page reports a key it did not use as `unhandledKey`.
- In-process events showed that copy, paste and undo do not work yet in an in-page text field, probably because the app has no Edit menu. This is still to be confirmed with real keys. Input methods, trackpad pinch and Cmd-C, Cmd-V and Cmd-Z with real keys are not yet checked by a person (the hands-on checklist in `docs/architecture.md`).
- 2026-12-11, a plain key here means a key without Command or Control (`is_command` in `crates/relatitor/src/graph/keys.rs`). A Control-letter key typed in the page therefore still reaches GPUI bindings; #123 is to document this. Copy, paste and undo in in-page text fields are #120, and the hands-on pass with real keys is #119.
- 2026-12-11, the owner decided that on macOS a Control-letter key counts as a plain key while the graph page has focus, since Control-letter keys are text-editing keys there. On Windows and Linux Control stays the command key. Not built yet: today Control counts as a command key on every platform.
- 2026-12-11, a first hands-on pass (issue #119) sent keys from outside the app, through the window server. It confirmed the scoping: a plain key typed in the page fires no GPUI action, a Command shortcut fires once from the page and from a GPUI element, a key the page cancels does not come back, and typing in an in-page text field reaches no GPUI binding. A dead key (Option-E, e) composes in the field. Copy, paste and undo do not work there with these keys either (#120), and macOS autocorrection is on in the field. A trackpad pinch, the accent menu from a held key, and Pinyin and Japanese input still need a person. The results are in `docs/architecture.md`.
- 2026-12-11, built (#123). On macOS, Control with a letter is a plain key while the page has focus: the interceptor stops it, and `is_command` in `crates/relatitor/src/graph/keys.rs` is the one definition. Control with any other key is a command shortcut, and on Windows and Linux Control with a letter is too. Unit tests check both rules, and the self-test checks Control-K on macOS with in-process events: kept from GPUI with the page focused, fired once from a GPUI element. A modifier key going down by itself is no longer reported by the page as `unhandledKey`, nor by the interceptor as kept from bindings.
- 2026-12-11, the Cypher editor (#21) is a GPUI element, not an in-page field, so #120 does not apply to it. Its copy, cut, paste, undo and redo are its own actions in its key context, `CodeEditor`, and typing and input methods go through GPUI's platform input handler. GPUI's headless test platform confirms typing, Cmd-C, Cmd-X, Cmd-V (with the test clipboard), Cmd-Z and Shift-Cmd-Z, and that the editor's plain keys do nothing while it does not have the focus. Tab indents inside the editor, so Tab no longer leaves it: Escape then Tab does.
- 2026-12-12, completion in the Cypher editor (#22) adds `completing` to the editor's key context while its list is open. Up, Down, Tab, Enter and Escape are bound in `CodeEditor && completing`, after the editor's own bindings, so they act on the list only while it is open; GPUI's headless test platform confirms they win over the editor's Up, Down, Indent, Newline and Escape then, and that Tab indents and Enter breaks the line when the list is closed. Ctrl-Space opens the list; it is a component key in the editor's context, not a registry action. On macOS Ctrl-Space is also the system's default shortcut for switching input sources, which takes it first when more than one input source is on. The list never takes the focus, so every other key keeps editing.
- 2026-12-12, the command palette (#36) opens with ⌘K on macOS and Ctrl+K elsewhere, a command shortcut with no key context, so it is global. A debug run on macOS (start word `palette`) gave the graph page the keyboard and sent ⌘K in-process: the palette opened, in both themes. Not yet checked with a real keyboard (#119). Its Up, Down, Enter and Escape are component keys in its `CommandPalette` key context, like the editor's completion keys, not registry actions; Enter and Escape are bound in `CommandPalette > TextInput` after the components' keys so they win over the search field's own. Quit is in the registry as `app.quit`, with ⌘Q on macOS and no shortcut on Windows and Linux (#149). The shell test now accepts any binding with a key context and requires a command shortcut for one without, with no list of exceptions (#216).
- 2026-12-12, completion opens on Ctrl-Space and, on macOS, on Option-Escape too (owner decision, issue #156); both are registered as `editor.show_completions` in the `CodeEditor` key context, so the shortcut map lists them, and Ctrl-Space is no longer a hand-written component key. GPUI's headless test platform confirms Option-Escape opens the list on macOS (#275).
- 2026-12-12, the owner confirmed that Tab and Shift-Tab indent and outdent in the Cypher editor, that completion opens automatically and on Ctrl-Space, and that Quit has the shortcut ⌘Q on macOS only (issue #156).
- 2026-12-12, the owner decided that on Windows command shortcuts will reach the app while WebView2 has the keyboard through a native WebView2 accelerator key handler, which adds `webview2-com` 0.39 and `windows` 0.62 as direct dependencies, the versions wry 0.58.2 already uses (#324).
- 2026-12-13, issue #120. GPUI handles Cmd-A, Cmd-C, Cmd-X, Cmd-V, Cmd-Z and Shift-Cmd-Z in the macOS `GraphPage` context and sends the operation to the focused plain text field through the typed bridge. The page owns the field’s undo history. Clipboard access starts only with the matching host shortcut. GPUI text inputs use the same shortcuts in their own context and keep their own histories. The two probes use a private clipboard. In-page fields disable autocorrection, automatic capitalisation, spell checking and autocomplete.
