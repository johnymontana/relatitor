//! Checks every token against the reference CSS in `docs/design/tokens.md`.
//!
//! The test resolves the CSS itself (`var`, `transparent` and `color-mix` in sRGB)
//! and compares the result with [`Theme::dark`] and [`Theme::light`], so a value
//! changed in one place and not the other fails here.

use std::collections::{BTreeMap, BTreeSet};

use gpui::Rgba;

use super::Appearance;
use super::tokens::{LABEL_SLOTS, Theme};

const TOKENS_MD: &str = include_str!("../../../../docs/design/tokens.md");

/// The ten brand colours. The CSS declares them as variables; the theme does not
/// expose them, because components never name a brand colour (ADR-0016).
const BRAND: [&str; 10] = [
    "--baltic-darkest",
    "--baltic-mid",
    "--baltic-light",
    "--black",
    "--gray-dark",
    "--cream",
    "--gray-light",
    "--forest",
    "--forest-light",
    "--yellow",
];

type Env = BTreeMap<String, String>;

/// The `css` code blocks of `tokens.md`, light first, then dark.
fn css_blocks() -> Vec<String> {
    let doc = TOKENS_MD.replace("\r\n", "\n");
    doc.split("```css\n")
        .skip(1)
        .map(|rest| rest.split("```").next().unwrap_or_default().to_owned())
        .collect()
}

fn strip_comments(css: &str) -> String {
    let mut out = String::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let end = rest[start..].find("*/").expect("unclosed comment");
        rest = &rest[start + end + 2..];
    }
    out.push_str(rest);
    out
}

/// The custom property declarations of one block, in order.
fn declarations(block: &str) -> Vec<(String, String)> {
    strip_comments(block)
        .split(';')
        .filter_map(|piece| {
            let start = piece.find("--")?;
            let (name, value) = piece[start..].split_once(':')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect()
}

/// The declaration order of the light block, the light variables, and the dark
/// variables layered over the light ones, as the CSS cascades.
fn environments() -> (Vec<String>, Env, Env) {
    let blocks = css_blocks();
    assert_eq!(
        blocks.len(),
        2,
        "tokens.md should have a light and a dark block"
    );
    let light = declarations(&blocks[0]);
    let order = light.iter().map(|(name, _)| name.clone()).collect();
    let light: Env = light.into_iter().collect();
    let mut dark = light.clone();
    dark.extend(declarations(&blocks[1]));
    (order, light, dark)
}

/// A colour as straight (not premultiplied) RGBA, each channel 0 to 1.
type Colour = [f64; 4];

fn parse_hex(hex: &str) -> Colour {
    let hex = hex.trim_start_matches('#');
    assert_eq!(hex.len(), 6, "unexpected colour {hex}");
    let channel = |i: usize| f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.;
    [channel(0), channel(2), channel(4), 1.]
}

/// Resolves a CSS value: a hex colour, `transparent`, `var(--x)` or
/// `color-mix(in srgb, A p%, B)`, mixed with premultiplied alpha as CSS Color 5 does.
fn resolve(value: &str, env: &Env) -> Colour {
    let value = value.trim();
    if value.starts_with('#') {
        return parse_hex(value);
    }
    if value == "transparent" {
        return [0.; 4];
    }
    if let Some(name) = value.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) {
        let inner = env.get(name).unwrap_or_else(|| panic!("undefined {name}"));
        return resolve(inner, env);
    }
    if let Some(args) = value
        .strip_prefix("color-mix(in srgb,")
        .and_then(|v| v.strip_suffix(')'))
    {
        let (first, second) = args.split_once(',').expect("two colours");
        let (first, percent) = first.trim().rsplit_once(' ').expect("a percentage");
        let p = percent.trim_end_matches('%').parse::<f64>().unwrap() / 100.;
        let a = resolve(first, env);
        let b = resolve(second, env);
        let alpha = a[3] * p + b[3] * (1. - p);
        if alpha == 0. {
            return [0.; 4];
        }
        let mix = |i: usize| (a[i] * a[3] * p + b[i] * b[3] * (1. - p)) / alpha;
        return [mix(0), mix(1), mix(2), alpha];
    }
    panic!("cannot resolve {value:?}");
}

/// Rounds to 8 bits per channel, halves up.
fn to_bytes(c: Colour) -> [u8; 4] {
    c.map(|v| (v * 255. + 0.5 + 1e-9).floor() as u8)
}

fn rgba_bytes(c: Rgba) -> [u8; 4] {
    [c.r, c.g, c.b, c.a].map(|v| (v * 255.).round() as u8)
}

fn hex(bytes: [u8; 4]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn token_map(theme: &Theme) -> BTreeMap<&'static str, Rgba> {
    let mut map = BTreeMap::new();
    for group in theme.token_groups() {
        assert!(!group.tokens.is_empty(), "group {} is empty", group.name);
        for token in group.tokens {
            assert!(
                map.insert(token.name, token.colour).is_none(),
                "{} is listed twice",
                token.name
            );
        }
    }
    map
}

/// The colour tokens the CSS declares: everything but the brand colours and fonts.
fn css_token_names(order: &[String]) -> BTreeSet<&str> {
    order
        .iter()
        .map(String::as_str)
        .filter(|name| !BRAND.contains(name) && !name.starts_with("--font-"))
        .collect()
}

/// Every way `theme` differs from the CSS: missing, extra or different tokens.
fn differences(theme: &Theme, env: &Env, order: &[String]) -> Vec<String> {
    let tokens = token_map(theme);
    let css = css_token_names(order);
    let ours: BTreeSet<&str> = tokens.keys().copied().collect();
    let mut found = Vec::new();
    for name in css.difference(&ours) {
        found.push(format!("{name}: in tokens.md but not in the theme"));
    }
    for name in ours.difference(&css) {
        found.push(format!("{name}: in the theme but not in tokens.md"));
    }
    for (name, colour) in &tokens {
        let Some(value) = env.get(*name) else {
            continue;
        };
        let expected = to_bytes(resolve(value, env));
        let actual = rgba_bytes(*colour);
        if expected != actual {
            found.push(format!(
                "{name}: tokens.md gives {}, the theme has {}",
                hex(expected),
                hex(actual)
            ));
        }
    }
    found
}

#[test]
fn dark_matches_tokens_md() {
    let (order, _, dark) = environments();
    let found = differences(&Theme::dark(), &dark, &order);
    assert!(found.is_empty(), "dark theme:\n{}", found.join("\n"));
}

#[test]
fn light_matches_tokens_md() {
    let (order, light, _) = environments();
    let found = differences(&Theme::light(), &light, &order);
    assert!(found.is_empty(), "light theme:\n{}", found.join("\n"));
}

#[test]
fn the_comparison_catches_a_wrong_value() {
    let (order, light, _) = environments();
    let mut theme = Theme::light();
    theme.deep = theme.ground;
    assert_eq!(
        differences(&theme, &light, &order),
        ["--deep: tokens.md gives f7f1e3ff, the theme has fcf9f6ff"]
    );
}

#[test]
fn resolved_values_match_the_roles_table() {
    // The roles table in tokens.md gives these mixes resolved; halves round up.
    assert_eq!(hex(rgba_bytes(Theme::dark().deep)), "0b212eff");
    assert_eq!(hex(rgba_bytes(Theme::light().deep)), "f7f1e3ff");
    assert_eq!(hex(rgba_bytes(Theme::dark().muted)), "a6b3b9ff");
    assert_eq!(hex(rgba_bytes(Theme::light().muted)), "6f6b6aff");
}

#[test]
fn label_slots_end_in_the_neutral() {
    for theme in [Theme::dark(), Theme::light()] {
        assert_eq!(theme.label(0).fill, theme.c1);
        assert_eq!(theme.label(0).ink, theme.k1);
        assert_eq!(theme.label(LABEL_SLOTS - 1).fill, theme.c8);
        assert_eq!(theme.label(LABEL_SLOTS).fill, theme.c_other);
        assert_eq!(theme.label(42).ink, theme.k_other);
    }
}

#[test]
fn each_theme_knows_its_appearance() {
    assert_eq!(Theme::dark().appearance, Appearance::Dark);
    assert_eq!(Theme::light().appearance, Appearance::Light);
    assert_eq!(Theme::for_appearance(Appearance::Dark), Theme::dark());
    assert_eq!(Theme::for_appearance(Appearance::Light), Theme::light());
}
