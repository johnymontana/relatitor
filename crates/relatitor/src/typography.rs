//! Fonts and text styles (ADR-0014, ADR-0015).
//!
//! Interface text is Public Sans. Code, property keys, counts and raw values are
//! Fira Code with its ligatures on, so `->` in a Cypher pattern reads as an arrow.
//! Both families are embedded in the binary from `assets/fonts/` and registered
//! with GPUI at start ([`register_fonts`]), so the app looks the same on every
//! platform whether or not the fonts are installed.
//!
//! Components take their text from the named styles here ([`BODY`], [`SMALL`],
//! [`CAPTION`], [`HEADING`], [`MONO`]) and never name a family or a size
//! themselves.

use std::borrow::Cow;
use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, FontFallbacks, FontFeatures, FontWeight, IntoElement, ParentElement as _,
    SharedString, Styled, div, px,
};

/// The interface family.
pub const INTERFACE_FAMILY: &str = "Public Sans";
/// The family for code and data.
pub const MONO_FAMILY: &str = "Fira Code";

/// Where fonts live in the asset source.
pub const FONT_DIR: &str = "fonts/";

/// One embedded font file.
#[derive(Debug, Clone, Copy)]
pub struct FontFile {
    /// The file name in `assets/fonts/`.
    pub file: &'static str,
    /// The family it belongs to.
    pub family: &'static str,
    /// Its weight within the family.
    pub weight: FontWeight,
    pub bytes: &'static [u8],
}

macro_rules! font_files {
    ($($file:literal: $family:expr, $weight:expr;)*) => {
        /// Every font the app ships. A few weights only: the interface uses four and
        /// code three.
        pub const FONT_FILES: &[FontFile] = &[$(
            FontFile {
                file: $file,
                family: $family,
                weight: $weight,
                bytes: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/fonts/", $file)),
            },
        )*];
    };
}

font_files! {
    "PublicSans-Regular.ttf": INTERFACE_FAMILY, FontWeight::NORMAL;
    "PublicSans-Medium.ttf": INTERFACE_FAMILY, FontWeight::MEDIUM;
    "PublicSans-SemiBold.ttf": INTERFACE_FAMILY, FontWeight::SEMIBOLD;
    "PublicSans-Bold.ttf": INTERFACE_FAMILY, FontWeight::BOLD;
    "FiraCode-Regular.ttf": MONO_FAMILY, FontWeight::NORMAL;
    "FiraCode-Medium.ttf": MONO_FAMILY, FontWeight::MEDIUM;
    "FiraCode-Bold.ttf": MONO_FAMILY, FontWeight::BOLD;
}

/// The embedded fonts as GPUI's text system takes them.
pub fn font_data() -> Vec<Cow<'static, [u8]>> {
    FONT_FILES
        .iter()
        .map(|font| Cow::Borrowed(font.bytes))
        .collect()
}

/// Registers the embedded fonts with GPUI. Call once at start, before any window
/// opens.
pub fn register_fonts(cx: &mut App) {
    if let Err(err) = cx.text_system().add_fonts(font_data()) {
        log::error!("fonts: could not register the bundled fonts: {err}");
    }
}

/// Which of the two families a style uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Face {
    /// Public Sans, for interface text.
    Interface,
    /// Fira Code, for code, keys, counts and raw values.
    Mono,
}

/// Contextual alternates and standard ligatures on: Fira Code draws its arrows and
/// operators (`->`, `>=`, `!=`) through `calt`.
static LIGATURES_ON: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("calt".into(), 1), ("liga".into(), 1)])));

/// Monospaced families to fall back to for a glyph Fira Code lacks, so columns stay
/// aligned (ADR-0015): one that ships with each desktop platform.
static MONO_FALLBACKS: LazyLock<FontFallbacks> = LazyLock::new(|| {
    FontFallbacks::from_fonts(vec![
        "Menlo".into(),
        "Consolas".into(),
        "DejaVu Sans Mono".into(),
    ])
});

impl Face {
    pub fn family(self) -> &'static str {
        match self {
            Face::Interface => INTERFACE_FAMILY,
            Face::Mono => MONO_FAMILY,
        }
    }

    /// The OpenType features the face is drawn with.
    pub fn features(self) -> FontFeatures {
        match self {
            Face::Interface => FontFeatures::default(),
            Face::Mono => LIGATURES_ON.clone(),
        }
    }

    /// Families to try for a glyph the face lacks, before the platform's own.
    pub fn fallbacks(self) -> Option<FontFallbacks> {
        match self {
            Face::Interface => None,
            Face::Mono => Some(MONO_FALLBACKS.clone()),
        }
    }
}

/// A named text style: face, size, line height, weight, case and letter spacing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeStyle {
    pub face: Face,
    /// Font size in logical pixels.
    pub size: f32,
    /// Line height as a multiple of the size.
    pub line_height: f32,
    pub weight: FontWeight,
    /// Draw the text in capitals.
    pub uppercase: bool,
    /// Extra space after each character, as a fraction of the size (CSS `em`).
    pub tracking: f32,
}

/// Running interface text: labels, buttons, table cells, menus.
pub const BODY: TypeStyle = TypeStyle {
    face: Face::Interface,
    size: 13.,
    line_height: 1.45,
    weight: FontWeight::NORMAL,
    uppercase: false,
    tracking: 0.,
};

/// Secondary interface text: hints, status lines, counts beside labels.
pub const SMALL: TypeStyle = TypeStyle {
    face: Face::Interface,
    size: 12.,
    line_height: 1.4,
    weight: FontWeight::NORMAL,
    uppercase: false,
    tracking: 0.,
};

/// Section and column captions: capitals, letter-spaced, in the mono face, as the
/// design brief draws panel and table headings.
pub const CAPTION: TypeStyle = TypeStyle {
    face: Face::Mono,
    size: 10.5,
    line_height: 1.3,
    weight: FontWeight::MEDIUM,
    uppercase: true,
    tracking: 0.1,
};

/// Panel and dialog headings.
pub const HEADING: TypeStyle = TypeStyle {
    face: Face::Interface,
    size: 17.,
    line_height: 1.2,
    weight: FontWeight::SEMIBOLD,
    uppercase: false,
    tracking: 0.,
};

/// Code and data: the Cypher editor, property keys, counts, raw values, shortcuts.
pub const MONO: TypeStyle = TypeStyle {
    face: Face::Mono,
    size: 12.5,
    line_height: 1.6,
    weight: FontWeight::NORMAL,
    uppercase: false,
    tracking: 0.,
};

/// Every named style, for the gallery and the tests.
pub const STYLES: &[(&str, TypeStyle)] = &[
    ("heading", HEADING),
    ("body", BODY),
    ("small", SMALL),
    ("caption", CAPTION),
    ("mono", MONO),
];

impl TypeStyle {
    /// The line height in logical pixels, rounded to a whole pixel so lines sit on
    /// the pixel grid.
    pub fn line_height_px(self) -> f32 {
        (self.size * self.line_height).round()
    }

    /// The gap drawn between characters, in logical pixels.
    pub fn tracking_px(self) -> f32 {
        self.size * self.tracking
    }

    /// The text as this style draws it: in capitals when the style asks.
    pub fn transform(self, text: &str) -> String {
        if self.uppercase {
            text.to_uppercase()
        } else {
            text.to_owned()
        }
    }

    /// Sets this style's font, size, line height and weight on `element`. Children
    /// inherit them.
    pub fn apply<E: Styled>(self, element: E) -> E {
        let mut element = element
            .font_family(self.face.family())
            .font_features(self.face.features())
            .text_size(px(self.size))
            .line_height(px(self.line_height_px()))
            .font_weight(self.weight);
        // The text style carries fallbacks; set them so a missing glyph is drawn
        // from a monospaced face too.
        element.text_style().font_fallbacks = self.face.fallbacks();
        element
    }

    /// `text` drawn in this style, in capitals and letter-spaced when the style
    /// asks. GPUI has no letter spacing, so a tracked style lays out one character
    /// per box with a gap between them; use it for short captions only.
    pub fn text(self, text: impl Into<SharedString>) -> AnyElement {
        let text = self.transform(&text.into());
        if self.tracking == 0. {
            return self.apply(div()).child(text).into_any_element();
        }
        self.apply(div())
            .flex()
            .flex_row()
            .gap(px(self.tracking_px()))
            .children(
                text.chars()
                    .map(|c| div().child(SharedString::from(c.to_string()))),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
