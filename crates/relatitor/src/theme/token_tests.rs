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

/// The two caption colours NVL 2.1.2 chooses between (`Mi` and `Ni` in
/// `@neo4j-nvl/base`): for each node fill it draws the caption in whichever has the
/// higher contrast (`textColorForBackground`, tinycolor's `mostReadable`). NVL
/// ignores the theme's label inks (ADR-0017); these are its own.
const NVL_CAPTION_DARK: Rgba = gpui::Rgba {
    r: 0x1a as f32 / 255.,
    g: 0x1b as f32 / 255.,
    b: 0x1d as f32 / 255.,
    a: 1.,
};
const NVL_CAPTION_LIGHT: Rgba = gpui::Rgba {
    r: 1.,
    g: 1.,
    b: 1.,
    a: 1.,
};

/// WCAG 2 relative luminance of an opaque colour.
fn luminance(c: Rgba) -> f32 {
    let channel = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// WCAG 2 contrast ratio between two opaque colours, 1 to 21.
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The caption colour NVL draws on `fill`, and its contrast.
fn nvl_caption(fill: Rgba) -> (&'static str, f32) {
    let dark = contrast(fill, NVL_CAPTION_DARK);
    let light = contrast(fill, NVL_CAPTION_LIGHT);
    if dark >= light {
        ("#1A1B1D", dark)
    } else {
        ("#FFFFFF", light)
    }
}

#[test]
fn contrast_follows_wcag() {
    let black = gpui::Rgba {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    assert!((contrast(black, NVL_CAPTION_LIGHT) - 21.).abs() < 0.01);
    assert!((contrast(NVL_CAPTION_LIGHT, NVL_CAPTION_LIGHT) - 1.).abs() < 0.001);
}

/// NVL's caption contrast on every label slot and the neutral, in both themes,
/// as recorded in `docs/design/tokens.md`, "NVL caption contrast (issue #123)".
/// Each entry: the caption colour NVL picks, and the ratio to one decimal.
#[test]
fn nvl_caption_contrast_is_as_recorded() {
    let recorded: [(Theme, [(&str, f32); LABEL_SLOTS + 1]); 2] = [
        (Theme::dark(), RECORDED_DARK),
        (Theme::light(), RECORDED_LIGHT),
    ];
    for (theme, expected) in recorded {
        let measured: Vec<(&str, f32)> = (0..=LABEL_SLOTS)
            .map(|slot| {
                let (ink, ratio) = nvl_caption(theme.label(slot).fill);
                (ink, (ratio * 10.).round() / 10.)
            })
            .collect();
        assert_eq!(measured, expected, "{:?}", theme.appearance);
    }
}

const RECORDED_DARK: [(&str, f32); LABEL_SLOTS + 1] = [
    ("#1A1B1D", 6.6),
    ("#FFFFFF", 4.2),
    ("#1A1B1D", 6.0),
    ("#1A1B1D", 6.7),
    ("#FFFFFF", 4.3),
    ("#1A1B1D", 6.3),
    ("#1A1B1D", 4.4),
    ("#FFFFFF", 4.3),
    ("#1A1B1D", 5.4),
];
const RECORDED_LIGHT: [(&str, f32); LABEL_SLOTS + 1] = [
    ("#1A1B1D", 4.4),
    ("#1A1B1D", 5.0),
    ("#FFFFFF", 6.5),
    ("#1A1B1D", 5.0),
    ("#FFFFFF", 6.6),
    ("#1A1B1D", 4.7),
    ("#FFFFFF", 6.1),
    ("#FFFFFF", 6.5),
    ("#FFFFFF", 4.4),
];

/// The slots (1 to 8, then 9 for the neutral) where NVL's caption falls below WCAG
/// AA for body text, 4.5 to 1, and below 3 to 1, measured without rounding.
#[test]
fn nvl_caption_slots_below_aa_are_as_recorded() {
    let below = |theme: &Theme, limit: f32| -> Vec<usize> {
        (0..=LABEL_SLOTS)
            .filter(|&slot| nvl_caption(theme.label(slot).fill).1 < limit)
            .map(|slot| slot + 1)
            .collect()
    };
    let (dark, light) = (Theme::dark(), Theme::light());
    assert_eq!(below(&dark, 4.5), [2, 5, 7, 8]);
    assert_eq!(below(&light, 4.5), [1, 9]);
    assert_eq!(below(&dark, 3.), Vec::<usize>::new());
    assert_eq!(below(&light, 3.), Vec::<usize>::new());
}

/// NVL's caption contrast on the amounts scale, `h1` to `h4`, the fills of a
/// node whose label is coloured by a number (issue #30), as recorded in
/// `docs/design/tokens.md`, "NVL caption contrast (issue #123)", "Amounts".
#[test]
fn nvl_caption_contrast_on_amounts_is_as_recorded() {
    let measured = |theme: &Theme| -> Vec<(&'static str, f32)> {
        [theme.h1, theme.h2, theme.h3, theme.h4]
            .into_iter()
            .map(|fill| {
                let (ink, ratio) = nvl_caption(fill);
                (ink, (ratio * 10.).round() / 10.)
            })
            .collect()
    };
    assert_eq!(
        measured(&Theme::dark()),
        [
            ("#FFFFFF", 6.9),
            ("#1A1B1D", 4.2),
            ("#1A1B1D", 7.2),
            ("#1A1B1D", 11.8)
        ]
    );
    assert_eq!(
        measured(&Theme::light()),
        [
            ("#1A1B1D", 13.0),
            ("#1A1B1D", 8.9),
            ("#1A1B1D", 5.3),
            ("#FFFFFF", 10.8)
        ]
    );
    // None falls below 3 to 1; only h2 in dark falls below 4.5 to 1.
    for theme in [Theme::dark(), Theme::light()] {
        let below_aa: Vec<usize> = [theme.h1, theme.h2, theme.h3, theme.h4]
            .into_iter()
            .enumerate()
            .filter(|(_, fill)| {
                let ratio = nvl_caption(*fill).1;
                assert!(ratio >= 3., "{:?}", theme.appearance);
                ratio < 4.5
            })
            .map(|(i, _)| i + 1)
            .collect();
        let expected: &[usize] = match theme.appearance {
            Appearance::Dark => &[2],
            Appearance::Light => &[],
        };
        assert_eq!(below_aa, expected, "{:?}", theme.appearance);
    }
}

/// The date picker's day numbers on the amounts scale (issue #44): `text` on
/// `h1` and `h2`, `on-h3` on `h3`, `on-h4` on `h4`
/// (`crate::ui::date_picker::band_ink`). Every step reaches 3 to 1, WCAG AA
/// for large text and for interface parts, in both themes; every step but
/// `h2` in the dark theme reaches 4.5 to 1, AA for body text. On dark `h2`
/// neither `text` nor `on-h3` reaches 4.5, so the day keeps `text`, the
/// better of the two, as recorded in `docs/design/tokens.md`.
#[test]
fn date_picker_day_numbers_are_readable_on_every_step() {
    use crate::ui::date_picker::{band_fill, band_ink};
    for theme in [Theme::dark(), Theme::light()] {
        let ratios: Vec<f32> = (0..4u8)
            .map(|band| contrast(band_fill(&theme, band), band_ink(&theme, band)))
            .collect();
        for (band, ratio) in ratios.iter().enumerate() {
            assert!(
                *ratio >= 3.,
                "h{} in {:?}: {ratio}",
                band + 1,
                theme.appearance
            );
        }
        let below_aa: Vec<usize> = ratios
            .iter()
            .enumerate()
            .filter(|(_, r)| **r < 4.5)
            .map(|(band, _)| band + 1)
            .collect();
        let expected: &[usize] = match theme.appearance {
            Appearance::Dark => &[2],
            Appearance::Light => &[],
        };
        assert_eq!(below_aa, expected, "{:?}: {ratios:?}", theme.appearance);
        // On dark h2 the ink chosen is the more readable of the two.
        if theme.appearance == Appearance::Dark {
            assert!(contrast(theme.h2, theme.text) > contrast(theme.h2, theme.on_h3));
        }
        // An empty day's muted number is readable on the surfaces the picker
        // sits on: a popover (`raised`) and the lens's panel (`deep`).
        for surface in [theme.raised, theme.deep] {
            assert!(
                contrast(surface, theme.muted) >= 4.5,
                "{:?}",
                theme.appearance
            );
        }
    }
}
