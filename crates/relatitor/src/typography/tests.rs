//! Tests for the fonts and text styles.
//!
//! The text system tests run against GPUI's cosmic-text system built with no system
//! fonts at all (`CosmicTextSystem::new_without_system_fonts`), so the only fonts
//! it knows are the ones the app bundles. If text shapes with every glyph found in
//! the bundled face, the app does not depend on a font being installed. The same
//! text system is used on every platform, so the tests behave the same in CI on
//! macOS, Windows and Linux.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui::{Font, FontId, FontRun, FontWeight, GlyphId, PlatformTextSystem, px};
use gpui_renderer_wgpu::CosmicTextSystem;

use super::*;

/// Every printable ASCII character.
fn ascii() -> String {
    (' '..='~').collect()
}

/// Punctuation the interface uses beyond ASCII, such as `Read-only · snapshot`.
const INTERFACE_EXTRA: &str = "·…–—‘’“”×≤≥≠°";

/// Characters code and data use beyond ASCII. Keyboard shortcuts are drawn in the
/// mono face because Public Sans has no ⌘, ⇧ or ⌥.
const MONO_EXTRA: &str = "·…–—→←↑↓≤≥≠×⌘⇧⌥✓";

/// The font a style in `face` resolves to at `weight`, as `TypeStyle::apply` sets it.
fn face_font(face: Face, weight: FontWeight) -> Font {
    Font {
        family: face.family().into(),
        features: face.features(),
        fallbacks: face.fallbacks(),
        weight,
        style: gpui::FontStyle::Normal,
    }
}

/// A text system that knows only the bundled fonts.
fn bundled_only() -> CosmicTextSystem {
    let text_system = CosmicTextSystem::new_without_system_fonts(INTERFACE_FAMILY);
    text_system
        .add_fonts(font_data())
        .expect("the bundled fonts load");
    text_system
}

fn font_id(text_system: &CosmicTextSystem, font: &Font) -> FontId {
    text_system
        .font_id(font)
        .unwrap_or_else(|err| panic!("{} {:?}: {err}", font.family, font.weight))
}

/// Shapes `text` in one font and returns every glyph with the font it came from.
fn shape(text_system: &CosmicTextSystem, font: FontId, text: &str) -> Vec<(FontId, GlyphId)> {
    let layout = text_system.layout_line(
        text,
        px(14.),
        &[FontRun {
            len: text.len(),
            font_id: font,
        }],
    );
    layout
        .runs
        .iter()
        .flat_map(|run| run.glyphs.iter().map(move |glyph| (run.font_id, glyph.id)))
        .collect()
}

#[test]
fn a_text_system_without_system_fonts_knows_only_the_bundled_families() {
    let text_system = bundled_only();
    assert_eq!(
        text_system.all_font_names(),
        vec![MONO_FAMILY.to_owned(), INTERFACE_FAMILY.to_owned()]
    );
}

#[test]
fn text_renders_in_the_bundled_faces_with_no_fallback() {
    let text_system = bundled_only();
    for (face, extra) in [(Face::Interface, INTERFACE_EXTRA), (Face::Mono, MONO_EXTRA)] {
        let sample = format!("{}{extra}", ascii());
        for file in FONT_FILES.iter().filter(|f| f.family == face.family()) {
            let font = face_font(face, file.weight);
            let id = font_id(&text_system, &font);
            let glyphs = shape(&text_system, id, &sample);
            assert!(!glyphs.is_empty(), "{}: nothing shaped", file.file);
            for (glyph_font, glyph) in glyphs {
                assert_eq!(
                    glyph_font, id,
                    "{}: a glyph came from another font",
                    file.file
                );
                assert_ne!(glyph.0, 0, "{}: a character is missing", file.file);
            }
            for c in sample.chars() {
                assert!(
                    text_system.glyph_for_char(id, c).is_some(),
                    "{} has no glyph for {c:?}",
                    file.file
                );
            }
        }
    }
}

#[test]
fn each_weight_selects_its_own_file() {
    let text_system = bundled_only();
    for face in [Face::Interface, Face::Mono] {
        let weights: Vec<FontWeight> = FONT_FILES
            .iter()
            .filter(|f| f.family == face.family())
            .map(|f| f.weight)
            .collect();
        let ids: HashSet<FontId> = weights
            .iter()
            .map(|weight| font_id(&text_system, &face_font(face, *weight)))
            .collect();
        assert_eq!(
            ids.len(),
            weights.len(),
            "{}: two weights resolve to one file",
            face.family()
        );
    }
}

#[test]
fn every_style_uses_a_weight_that_ships() {
    for (name, style) in STYLES {
        assert!(
            FONT_FILES
                .iter()
                .any(|f| f.family == style.face.family() && f.weight == style.weight),
            "{name}: {} {:?} is not bundled",
            style.face.family(),
            style.weight
        );
    }
}

/// The glyphs `text` shapes to in Fira Code with the given features.
fn mono_glyphs(text_system: &CosmicTextSystem, features: FontFeatures, text: &str) -> Vec<u32> {
    let mut font = face_font(Face::Mono, FontWeight::NORMAL);
    font.features = features;
    let id = font_id(text_system, &font);
    shape(text_system, id, text)
        .into_iter()
        .map(|(_, glyph)| glyph.0)
        .collect()
}

#[test]
fn arrows_in_the_mono_face_are_ligatures() {
    let text_system = bundled_only();
    let id = font_id(&text_system, &face_font(Face::Mono, FontWeight::NORMAL));
    for arrow in ["->", "<-", "=>", ">=", "!="] {
        let plain: Vec<u32> = arrow
            .chars()
            .map(|c| text_system.glyph_for_char(id, c).expect("glyph").0)
            .collect();
        let without = mono_glyphs(&text_system, FontFeatures::disable_ligatures(), arrow);
        let with = mono_glyphs(&text_system, Face::Mono.features(), arrow);
        assert_eq!(without, plain, "{arrow}: ligatures off still changed it");
        assert_ne!(with, plain, "{arrow}: not drawn as a ligature");
    }
}

#[test]
fn ligatures_are_on_for_mono_and_left_alone_for_the_interface() {
    assert_eq!(Face::Mono.features().is_calt_enabled(), Some(true));
    assert_eq!(Face::Interface.features().is_calt_enabled(), None);
}

#[test]
fn the_mono_fallbacks_are_monospaced_families() {
    let fallbacks = Face::Mono.fallbacks().expect("mono has fallbacks");
    assert!(!fallbacks.fallback_list().is_empty());
    for family in fallbacks.fallback_list() {
        assert!(
            ["Menlo", "Consolas", "DejaVu Sans Mono"].contains(&family.as_str()),
            "{family}"
        );
    }
    assert!(Face::Interface.fallbacks().is_none());
}

#[test]
fn the_named_styles() {
    assert_eq!(BODY.face, Face::Interface);
    assert_eq!(SMALL.face, Face::Interface);
    assert_eq!(HEADING.face, Face::Interface);
    assert_eq!(MONO.face, Face::Mono);
    // Caption: capitals, letter-spaced, mono.
    assert_eq!(CAPTION.face, Face::Mono);
    const {
        assert!(SMALL.size < BODY.size && BODY.size < HEADING.size);
        assert!(HEADING.weight.0 > BODY.weight.0);
        assert!(CAPTION.uppercase);
        assert!(CAPTION.tracking > 0.);
        assert!(CAPTION.size < SMALL.size);
    }
    for (name, style) in STYLES {
        assert!(style.line_height >= 1., "{name}");
        assert_eq!(style.line_height_px().fract(), 0., "{name}");
        assert_eq!(style.uppercase, *name == "caption", "{name}");
    }
}

#[test]
fn captions_are_drawn_in_capitals() {
    assert_eq!(CAPTION.transform("Properties"), "PROPERTIES");
    assert_eq!(BODY.transform("Properties"), "Properties");
    assert!((CAPTION.tracking_px() - 1.05).abs() < 1e-6);
    assert_eq!(BODY.tracking_px(), 0.);
}

#[test]
fn each_family_records_its_licence() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    for (prefix, copyright) in [
        ("PublicSans", "The Public Sans Project Authors"),
        ("FiraCode", "The Fira Code Project Authors"),
    ] {
        let path = dir.join(format!("{prefix}-OFL.txt"));
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        assert!(text.contains(copyright), "{prefix}: no copyright notice");
        assert!(
            text.contains("SIL OPEN FONT LICENSE Version 1.1"),
            "{prefix}: not the OFL"
        );
    }
    for file in FONT_FILES {
        assert!(
            dir.join(file.file).is_file(),
            "{} is not on disk",
            file.file
        );
        let prefix = file.file.split('-').next().unwrap();
        assert!(dir.join(format!("{prefix}-OFL.txt")).is_file());
    }
}
