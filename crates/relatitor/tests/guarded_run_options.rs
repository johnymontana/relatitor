//! Every statement the app runs has a timeout (ADR-0048, issue #195).
//!
//! `RunOptions::unguarded()` is test-only inside the core, so the app crate
//! cannot call it: the build shows that. `RunOptions`' fields are public, so
//! the app could still write a struct literal with no timeout. This test reads
//! every Rust file under `crates/relatitor/src` and fails if its non-test code
//! writes, in code (not in a comment or a string):
//!
//! - `unguarded(`;
//! - `timeout: None`, a struct literal or pattern with no timeout;
//! - `.timeout = None`, an assignment that removes one.
//!
//! Test code is skipped: files named `tests.rs` or `*_tests.rs`, anything
//! under a `tests` folder, and any item that follows a `#[cfg(test)]`
//! attribute (a `mod tests { .. }` block, a test-only function or field).
//!
//! To run a statement, take options from the query guardrails or from
//! `RunOptions::background` or `RunOptions::as_background`.

use std::fs;
use std::path::{Path, PathBuf};

/// What a line may not write in code, outside tests.
const FORBIDDEN: [&str; 3] = ["unguarded(", "timeout: None", ".timeout = None"];

/// What a byte of a line is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Code,
    /// Inside a string literal, quotes included.
    Str,
    /// A `//` comment, to the end of the line.
    Comment,
}

/// Splits a line into code, string literals and a trailing `//` comment, byte
/// by byte, as `colour_literals.rs` does: a string literal is `"` to `"` with
/// `\` escapes, and the character literal `'"'` is code.
fn parts(line: &str) -> Vec<Part> {
    let bytes = line.as_bytes();
    let mut out = vec![Part::Code; bytes.len()];
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            out[i] = Part::Str;
            if b == b'\\' && i + 1 < bytes.len() {
                out[i + 1] = Part::Str;
                i += 2;
                continue;
            }
            if b == b'"' {
                in_string = false;
            }
        } else if bytes[i..].starts_with(b"'\"'") {
            i += 3;
            continue;
        } else if b == b'"' {
            in_string = true;
            out[i] = Part::Str;
        } else if bytes[i..].starts_with(b"//") {
            out[i..].fill(Part::Comment);
            break;
        }
        i += 1;
    }
    out
}

/// The code of a line, with strings and comments blanked out.
fn code_of(line: &str) -> String {
    let parts = parts(line);
    line.bytes()
        .zip(parts)
        .map(|(b, part)| if part == Part::Code { b } else { b' ' })
        .map(char::from)
        .collect()
}

/// The forbidden texts on one line of code.
fn line_violations(line: &str) -> Vec<&'static str> {
    let code = code_of(line);
    FORBIDDEN
        .into_iter()
        .filter(|text| code.contains(text))
        .collect()
}

/// The attribute that marks test-only code.
const CFG_TEST: &str = "#[cfg(test)]";

/// How far an item marked `#[cfg(test)]` has been read.
#[derive(Default)]
struct TestItem {
    /// Open `{`.
    braces: usize,
    /// Open `(` and `[`.
    parens: usize,
    /// Whether the item's first `{` has been seen.
    opened: bool,
}

impl TestItem {
    /// Reads one line of code; true when the item ends on it. The item ends
    /// at a `;` or `,` outside brackets before any `{` (a `mod tests;`, a
    /// field), or at the `}` that closes its first `{`. Further attributes
    /// and blank lines before the item belong to it.
    fn ends_on(&mut self, code: &str) -> bool {
        if !self.opened && self.braces == 0 && self.parens == 0 {
            let trimmed = code.trim();
            if trimmed.is_empty() || trimmed.starts_with("#[") {
                return false;
            }
        }
        for c in code.chars() {
            match c {
                '{' => {
                    self.braces += 1;
                    self.opened = true;
                }
                '}' => {
                    self.braces = self.braces.saturating_sub(1);
                    if self.opened && self.braces == 0 {
                        return true;
                    }
                }
                '(' | '[' => self.parens += 1,
                ')' | ']' => self.parens = self.parens.saturating_sub(1),
                ';' | ',' if !self.opened && self.braces == 0 && self.parens == 0 => return true,
                _ => {}
            }
        }
        false
    }
}

/// The lines of a file's text that are not test code, with their 1-based
/// numbers: every line but a `#[cfg(test)]` attribute and the item it
/// applies to (see [`TestItem::ends_on`]).
fn non_test_lines(source: &str) -> Vec<(usize, &str)> {
    let mut kept = Vec::new();
    let mut lines = source.lines().enumerate();
    while let Some((n, line)) = lines.next() {
        let code = code_of(line);
        let Some(rest) = code.trim_start().strip_prefix(CFG_TEST) else {
            kept.push((n + 1, line));
            continue;
        };
        let mut item = TestItem::default();
        if item.ends_on(rest) {
            continue;
        }
        for (_, line) in lines.by_ref() {
            if item.ends_on(&code_of(line)) {
                break;
            }
        }
    }
    kept
}

/// Every forbidden text in a file's non-test code, as `(line, text)`.
fn violations(source: &str) -> Vec<(usize, &'static str)> {
    non_test_lines(source)
        .into_iter()
        .flat_map(|(n, line)| line_violations(line).into_iter().map(move |t| (n, t)))
        .collect()
}

/// Whether a file under `src` is test code by its path.
fn is_test_file(rel: &Path) -> bool {
    let in_tests_folder = rel
        .parent()
        .is_some_and(|dir| dir.components().any(|c| c.as_os_str() == "tests"));
    let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or("");
    in_tests_folder || name == "tests.rs" || name.ends_with("_tests.rs")
}

/// Every `.rs` file under `dir`, in a stable order.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// Every forbidden text in the non-test code under `src`.
fn scan(src: &Path) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(src, &mut files);
    let mut found = Vec::new();
    for file in files {
        let rel = file.strip_prefix(src).unwrap_or(&file);
        if is_test_file(rel) {
            continue;
        }
        let source = fs::read_to_string(&file)
            .unwrap_or_else(|err| panic!("cannot read {}: {err}", file.display()));
        for (line, text) in violations(&source) {
            found.push(format!("src/{}:{line}: {text}", rel.display()));
        }
    }
    found
}

fn crate_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

#[test]
fn no_app_code_runs_a_statement_without_a_timeout() {
    let src = crate_src();
    assert!(src.join("main.rs").is_file(), "the app's sources moved");
    let found = scan(&src);
    assert!(
        found.is_empty(),
        "every statement the app runs has a timeout (ADR-0048): take options from \
         the query guardrails or RunOptions::background, never unguarded() or a \
         struct literal with `timeout: None`. Found:\n{}",
        found.join("\n")
    );
}

#[test]
fn forbidden_texts_in_code_are_caught() {
    let found = |line: &str| line_violations(line);
    assert_eq!(found("let o = RunOptions::unguarded();"), ["unguarded("]);
    assert_eq!(
        found("let o = RunOptions { timeout: None, ..RunOptions::default() };"),
        ["timeout: None"]
    );
    assert_eq!(found("    timeout: None,"), ["timeout: None"]);
    assert_eq!(found("options.timeout = None;"), [".timeout = None"]);
}

#[test]
fn comments_strings_and_other_names_are_not_caught() {
    for line in [
        "// RunOptions::unguarded() is test-only.",
        "/// `timeout: None` comes only from tests.",
        r#"let s = "timeout: None";"#,
        r#"log::warn!("unguarded() is gone"); // and timeout: None"#,
        "let timeout = None;",
        "timeout: Some(DEFAULT_TIMEOUT),",
        "let unguarded = 1;",
    ] {
        assert_eq!(line_violations(line), Vec::<&str>::new(), "{line}");
    }
}

#[test]
fn test_items_are_skipped_and_the_code_after_them_is_not() {
    let source = "\
fn run() -> RunOptions {
    RunOptions::background(true)
}

#[cfg(test)]
fn helper() -> RunOptions {
    RunOptions {
        timeout: None,
        ..RunOptions::default()
    }
}

#[cfg(test)]
mod tests;

struct State {
    #[cfg(test)]
    pub(super) fail_next: Option<RunOptions>,
    options: RunOptions,
}

fn later(mut options: RunOptions) {
    options.timeout = None;
}

#[cfg(test)]
#[allow(dead_code)]
mod tests {
    #[test]
    fn t() {
        let _ = RunOptions::unguarded();
        let s = \"}\"; // a brace in a string: }
    }
}

fn last() {
    let _ = RunOptions::unguarded();
}

#[cfg(test)]
#[allow(dead_code, unused)]
fn signature(
    a: RunOptions,
    b: RunOptions,
) -> RunOptions {
    RunOptions { timeout: None, ..a }
}

#[cfg(test)] mod inline;
#[cfg(test)] fn one_line() { RunOptions::unguarded(); }

fn after() {
    let o = RunOptions { timeout: None, ..RunOptions::default() };
}
";
    assert_eq!(
        violations(source),
        [
            (23, ".timeout = None"),
            (37, "unguarded("),
            (53, "timeout: None"),
        ]
    );
}

#[test]
fn test_files_are_known_by_their_path() {
    assert!(is_test_file(Path::new("query_runner/tests.rs")));
    assert!(is_test_file(Path::new("theme/token_tests.rs")));
    assert!(is_test_file(Path::new("shell/tests/support.rs")));
    assert!(!is_test_file(Path::new("query_runner.rs")));
    assert!(!is_test_file(Path::new("shell/tabs/query/editor.rs")));
    assert!(!is_test_file(Path::new("graph/selftest.rs")));
}

#[test]
fn a_deliberate_violation_fails_the_scan() {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-guarded-run-options-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(dir.join("panel")).unwrap();
    // Allowed: a test file.
    fs::write(
        dir.join("panel").join("tests.rs"),
        "let o = RunOptions::unguarded();\n",
    )
    .unwrap();
    // Not allowed: app code with no timeout.
    fs::write(
        dir.join("panel").join("view.rs"),
        "fn options() -> RunOptions {\n    RunOptions { timeout: None, ..Default::default() }\n}\n",
    )
    .unwrap();
    let found = scan(&dir);
    fs::remove_dir_all(&dir).ok();
    let expected = Path::new("panel").join("view.rs");
    assert_eq!(
        found,
        [format!("src/{}:2: timeout: None", expected.display())]
    );
}
