//! Components use role tokens, never a colour value (ADR-0016).
//!
//! This test reads every Rust file under `crates/relatitor/src` except the theme
//! module (`src/theme/`) and fails if one writes a colour itself:
//!
//! - a CSS-style hex colour, `#` and six or eight hex digits, as in `"#0A6190"`;
//! - a short CSS-style hex colour, `#` and three or four hex digits, when it is a
//!   whole string literal in code, as in `"#fff"` or `"#0a6f"`. Only a whole string
//!   counts, so issue numbers such as #121 in comments and messages are not colours;
//! - a hex integer of six or eight digits, as in `0x0A6190` or `0x0A6190FF`;
//! - a call to gpui's colour constructors: `rgb(`, `rgba(`, `hsla(`;
//! - a call to gpui's named colours in code (not in a comment or a string):
//!   `black(`, `white(`, `red(`, `green(`, `blue(`, `yellow(`, `transparent_black(`,
//!   `transparent_white(` and `opaque_grey(`, alone or through a `gpui::`, `Hsla::`
//!   or `Rgba::` path. A method (`.red()`) or another module's function of the same
//!   name (`other::red()`) is not a colour.
//!
//! To add a colour, add a token to the theme (`src/theme/tokens.rs`) and to
//! `docs/design/tokens.md`.

use std::fs;
use std::path::{Path, PathBuf};

/// The folder under `src` that may write colours.
const THEME_DIR: &str = "theme";

/// gpui functions that build a colour from numbers.
const CONSTRUCTORS: [&str; 3] = ["rgb", "rgba", "hsla"];

/// gpui functions that return a fixed colour (`src/color.rs` in gpui 0.3.0): free
/// functions, and the same names on `Hsla`.
const NAMED: [&str; 9] = [
    "black",
    "white",
    "red",
    "green",
    "blue",
    "yellow",
    "transparent_black",
    "transparent_white",
    "opaque_grey",
];

/// The paths a named colour may be called through.
const NAMED_PATHS: [&str; 3] = ["gpui::", "Hsla::", "Rgba::"];

/// What a byte of a line is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Code,
    /// Inside a string literal, quotes included.
    Str,
    /// A `//` comment, to the end of the line.
    Comment,
}

/// One colour written outside the theme.
#[derive(Debug, PartialEq, Eq)]
struct Violation {
    line: usize,
    text: String,
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Counts the hex digits at the start of `s`, allowing `_` separators, and returns
/// the count and the length consumed.
fn hex_run(s: &str) -> (usize, usize) {
    let mut digits = 0;
    let mut len = 0;
    for c in s.chars() {
        if c.is_ascii_hexdigit() {
            digits += 1;
        } else if c != '_' {
            break;
        }
        len += c.len_utf8();
    }
    (digits, len)
}

/// Splits a line into code, string literals and a trailing `//` comment, byte by
/// byte. Good enough for this check: a string literal is `"` to `"` with `\`
/// escapes, and the character literal `'"'` is code.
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

/// Whether the named colour whose name starts at byte `i` is called as gpui's: not
/// as a method, and either without a path or through one of [`NAMED_PATHS`].
fn is_named_colour_call(line: &str, i: usize) -> bool {
    let before = &line[..i];
    if before.ends_with('.') {
        return false;
    }
    if !before.ends_with("::") {
        return true;
    }
    NAMED_PATHS.iter().any(|path| {
        before.strip_suffix(path).is_some_and(|head| {
            !head
                .chars()
                .next_back()
                .is_some_and(|c| is_ident(c) || c == ':')
        })
    })
}

/// The colour literals on one line of source.
fn line_violations(line: &str) -> Vec<String> {
    let mut found = Vec::new();
    let parts = parts(line);
    for (i, c) in line.char_indices() {
        let before = line[..i].chars().next_back();
        let rest = &line[i + c.len_utf8()..];
        match c {
            // `#` and six or eight hex digits, not part of a longer word.
            '#' => {
                let (digits, len) = hex_run(rest);
                let after = rest[len..].chars().next();
                if (digits == 6 || digits == 8) && len == digits && !after.is_some_and(is_ident) {
                    found.push(format!("#{}", &rest[..len]));
                } else if (digits == 3 || digits == 4)
                    && len == digits
                    && parts[i] == Part::Str
                    && before == Some('"')
                    && after == Some('"')
                {
                    // A whole string literal such as "#fff": a short CSS colour.
                    found.push(format!("#{}", &rest[..len]));
                }
            }
            // `0x` and six or eight hex digits, at the start of a number.
            '0' if !before.is_some_and(is_ident) => {
                let Some(hex) = rest.strip_prefix(['x', 'X']) else {
                    continue;
                };
                let (digits, len) = hex_run(hex);
                let after = hex[len..].chars().next();
                if (digits == 6 || digits == 8) && !after.is_some_and(is_ident) {
                    found.push(format!("0x{}", &hex[..len]));
                }
            }
            // `rgb(`, `rgba(` or `hsla(` as a call, not part of a longer name; or
            // a named colour called as gpui's, in code.
            c if c.is_ascii_alphabetic() && !before.is_some_and(is_ident) => {
                let word_len = line[i..]
                    .find(|c: char| !is_ident(c))
                    .unwrap_or(line.len() - i);
                let word = &line[i..i + word_len];
                let call = line[i + word_len..].starts_with('(');
                let constructor = CONSTRUCTORS.contains(&word);
                let named = NAMED.contains(&word)
                    && parts[i] == Part::Code
                    && is_named_colour_call(line, i);
                if call && (constructor || named) {
                    found.push(format!("{word}("));
                }
            }
            _ => {}
        }
    }
    found
}

/// Every colour literal in a file's text.
fn violations(source: &str) -> Vec<Violation> {
    source
        .lines()
        .enumerate()
        .flat_map(|(n, line)| {
            line_violations(line)
                .into_iter()
                .map(move |text| Violation { line: n + 1, text })
        })
        .collect()
}

/// Every `.rs` file under `dir`, skipping `src/theme`.
fn rust_files(src: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("cannot read {}: {err}", dir.display()))
        .map(|entry| entry.expect("a directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            let is_theme = path
                .strip_prefix(src)
                .is_ok_and(|rel| rel == Path::new(THEME_DIR));
            if !is_theme {
                rust_files(src, &path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// Every colour literal in the files under `src`, outside the theme module.
fn scan(src: &Path) -> Vec<String> {
    let mut files = Vec::new();
    rust_files(src, src, &mut files);
    let mut found = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file)
            .unwrap_or_else(|err| panic!("cannot read {}: {err}", file.display()));
        let rel = file.strip_prefix(src).unwrap_or(&file);
        for v in violations(&source) {
            found.push(format!("src/{}:{}: {}", rel.display(), v.line, v.text));
        }
    }
    found
}

fn crate_src() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

#[test]
fn no_colour_literals_outside_the_theme() {
    let src = crate_src();
    assert!(
        src.join(THEME_DIR).join("mod.rs").is_file(),
        "the theme module moved; update THEME_DIR"
    );
    let found = scan(&src);
    assert!(
        found.is_empty(),
        "colours must come from the theme's role tokens (ADR-0016). Found:\n{}",
        found.join("\n")
    );
}

#[test]
fn the_theme_module_is_skipped_but_scanned_files_are_not() {
    let mut files = Vec::new();
    let src = crate_src();
    rust_files(&src, &src, &mut files);
    assert!(files.iter().any(|f| f.ends_with("main.rs")));
    assert!(
        !files
            .iter()
            .any(|f| f.strip_prefix(&src).unwrap().starts_with(THEME_DIR))
    );
}

#[test]
fn a_deliberate_violation_fails_the_scan() {
    let dir = tempfile_dir();
    fs::create_dir_all(dir.join("theme")).unwrap();
    fs::create_dir_all(dir.join("panel")).unwrap();
    // Allowed: the theme module writes colours.
    fs::write(dir.join("theme").join("mod.rs"), "let a = rgb(0x0A6190);\n").unwrap();
    // Not allowed: a component that writes one.
    fs::write(
        dir.join("panel").join("view.rs"),
        "fn render() {\n    div().bg(rgb(0x0A6190))\n}\n",
    )
    .unwrap();
    let found = scan(&dir);
    fs::remove_dir_all(&dir).ok();
    let expected = Path::new("panel").join("view.rs");
    assert_eq!(
        found,
        [
            format!("src/{}:2: rgb(", expected.display()),
            format!("src/{}:2: 0x0A6190", expected.display()),
        ]
    );
}

/// A fresh empty folder for one test run.
fn tempfile_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "relatitor-colour-literals-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn hex_strings_are_caught() {
    let found = |s: &str| {
        violations(s)
            .into_iter()
            .map(|v| v.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(found(r##"let c = "#0A6190";"##), ["#0A6190"]);
    assert_eq!(found(r##"let c = "#0a6190ff";"##), ["#0a6190ff"]);
    assert_eq!(found("let c = 0x0A6190FF;"), ["0x0A6190FF"]);
    assert_eq!(found("let c = 0x0A_61_90;"), ["0x0A_61_90"]);
    assert_eq!(found("let c = gpui::rgba(x);"), ["rgba("]);
    assert_eq!(found("let c = hsla(0.5, 0.2, 0.1, 1.);"), ["hsla("]);
}

fn texts(line: &str) -> Vec<String> {
    violations(line).into_iter().map(|v| v.text).collect()
}

#[test]
fn short_hex_strings_are_caught() {
    assert_eq!(texts(r##"let c = "#fff";"##), ["#fff"]);
    assert_eq!(texts(r##"let c = "#0A6F";"##), ["#0A6F"]);
    assert_eq!(texts(r##"style("color", "#abc")"##), ["#abc"]);
}

#[test]
fn issue_numbers_are_not_short_hex_colours() {
    for line in [
        "// Fixed in #121 and #123.",
        "/// See issue #120, then #1234.",
        r##"log::warn!("see #121 for this");"##,
        r##"let s = "issue #123";"##,
        r##"let s = "#123 is open";"##,
        r##"let c = 1; // "#fff" in a comment"##,
        r##"let s = "#fffff";"##,
    ] {
        assert_eq!(violations(line), [], "{line}");
    }
}

#[test]
fn named_gpui_colours_are_caught() {
    assert_eq!(texts("div().bg(black())"), ["black("]);
    assert_eq!(texts("let c = gpui::white();"), ["white("]);
    assert_eq!(texts("let c = Hsla::red();"), ["red("]);
    assert_eq!(
        texts("let c = transparent_black();"),
        ["transparent_black("]
    );
    assert_eq!(texts("let c = opaque_grey(0.5, 1.0);"), ["opaque_grey("]);
    assert_eq!(
        texts("x(green(), blue(), yellow(), transparent_white())"),
        ["green(", "blue(", "yellow(", "transparent_white("]
    );
    assert_eq!(texts(r#"let q = '"'; let c = white();"#), ["white("]);
}

#[test]
fn other_uses_of_colour_names_are_not_colours() {
    for line in [
        "// Draw it black() here, as before.",
        "let c = style.red();",
        "let c = other::black();",
        "let c = my::gpui::black();",
        "let black = 1; let white_ish = blackish();",
        "let c = Color::White;",
        r#"let s = "white() in a string"; // and red() in a comment"#,
        r#"let s = "a \" quote, then red()";"#,
    ] {
        assert_eq!(violations(line), [], "{line}");
    }
}

#[test]
fn other_text_is_not_a_colour() {
    for line in [
        "#[derive(Debug)]",
        "// See #106 and ADR-0016.",
        "let mask = 0xFF;",
        "let big = 0x1234567890;",
        "let id = item0x123456;",
        "let s = \"#deadbeefcafe\";",
        "theme.surgb(x); my_rgb(x); rgb_value;",
        "format!(\"#{r:02x}{g:02x}{b:02x}\")",
    ] {
        assert_eq!(violations(line), [], "{line}");
    }
}
