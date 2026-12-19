//! The token values: the only place in the app crate where colours are written out.
//!
//! Every value comes from the reference CSS in `docs/design/tokens.md`. A token that
//! the CSS defines with `color-mix(in srgb, ...)` or `var(...)` is resolved here to a
//! fixed colour, and the expression is kept in a comment beside it:
//!
//! - A mix of two opaque colours is the per-channel weighted average.
//! - A mix with `transparent` is the colour itself with the mix amount as its alpha.
//! - Channels are rounded to the nearest of 256 steps, halves up. This gives the
//!   `#F7F1E3` canvas that the roles table in `tokens.md` gives for the light theme.
//!
//! A test reads `tokens.md`, resolves the CSS itself and checks every value below.

use gpui::{Rgba, rgba};

/// Dark or light: what a theme looks like, and what the system asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Appearance {
    Dark,
    Light,
}

/// Declares the [`Theme`] struct and the table of its tokens from one list, so that
/// the gallery and the tests always see every field.
macro_rules! theme_tokens {
    ($($group:literal => { $($field:ident: $css:literal),* $(,)? })*) => {
        /// Every colour the app draws, by role (ADR-0016). Built with [`Theme::dark`]
        /// or [`Theme::light`]; components read it through
        /// [`ActiveTheme`](super::ActiveTheme) and never name a colour themselves.
        #[derive(Debug, Clone, PartialEq)]
        pub struct Theme {
            /// Which of the two themes this is.
            pub appearance: Appearance,
            $($(
                #[doc = concat!("`", $css, "` (", $group, ")")]
                pub $field: Rgba,
            )*)*
        }

        impl Theme {
            /// Every token in display order, grouped as in `docs/design/tokens.md`.
            pub fn token_groups(&self) -> Vec<TokenGroup> {
                vec![$(
                    TokenGroup {
                        name: $group,
                        tokens: vec![$(Token { name: $css, colour: self.$field }),*],
                    }
                ),*]
            }
        }
    };
}

/// One named colour, as the gallery shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Token {
    /// The CSS custom property name from `tokens.md`, such as `--deep`.
    pub name: &'static str,
    pub colour: Rgba,
}

/// Tokens that belong together, such as the label fills.
#[derive(Debug, Clone, PartialEq)]
pub struct TokenGroup {
    pub name: &'static str,
    pub tokens: Vec<Token>,
}

theme_tokens! {
    "Surfaces" => {
        ground: "--ground",
        deep: "--deep",
        raised: "--raised",
        raised_2: "--raised-2",
        chrome: "--chrome",
        shadow: "--shadow",
    }
    "Lines" => {
        line: "--line",
        line_strong: "--line-strong",
    }
    "Text" => {
        text: "--text",
        muted: "--muted",
    }
    "Accent" => {
        accent: "--accent",
        on_accent: "--on-accent",
        accent_strong: "--accent-strong",
        on_strong: "--on-strong",
    }
    "Status" => {
        ok: "--ok",
        on_ok: "--on-ok",
        note: "--note",
        on_note: "--on-note",
        warn: "--warn",
        danger: "--danger",
        on_danger: "--on-danger",
    }
    "Selection" => {
        select: "--select",
        select_halo: "--select-halo",
        select_wash: "--select-wash",
    }
    "Label fills" => {
        c1: "--c1",
        c2: "--c2",
        c3: "--c3",
        c4: "--c4",
        c5: "--c5",
        c6: "--c6",
        c7: "--c7",
        c8: "--c8",
        c_other: "--c-other",
    }
    "Label inks" => {
        k1: "--k1",
        k2: "--k2",
        k3: "--k3",
        k4: "--k4",
        k5: "--k5",
        k6: "--k6",
        k7: "--k7",
        k8: "--k8",
        k_other: "--k-other",
    }
    "Amounts" => {
        h0: "--h0",
        h1: "--h1",
        h2: "--h2",
        h3: "--h3",
        h4: "--h4",
        on_h3: "--on-h3",
        on_h4: "--on-h4",
        seq: "--seq",
        on_seq: "--on-seq",
    }
    "Vector values" => {
        dv_n3: "--dv-n3",
        dv_n2: "--dv-n2",
        dv_n1: "--dv-n1",
        dv_mid: "--dv-mid",
        dv_p1: "--dv-p1",
        dv_p2: "--dv-p2",
        dv_p3: "--dv-p3",
    }
    "Basemap" => {
        m_sea: "--m-sea",
        m_land: "--m-land",
        m_b0: "--m-b0",
        m_b1: "--m-b1",
        m_b2: "--m-b2",
        m_river: "--m-river",
        m_road: "--m-road",
        m_road2: "--m-road2",
    }
}

/// A label colour: the fill and the ink drawn on it (ADR-0017).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelColour {
    pub fill: Rgba,
    pub ink: Rgba,
}

/// How many label slots there are before the neutral (ADR-0017).
pub const LABEL_SLOTS: usize = 8;

impl Theme {
    /// The dark theme: Baltic Darkest surfaces, Light Gray text (ADR-0016).
    pub fn dark() -> Self {
        Self {
            appearance: Appearance::Dark,
            // Surfaces
            ground: rgba(0x002b43ff),   // var(--baltic-darkest)
            deep: rgba(0x0b212eff),     // color-mix(in srgb,var(--baltic-darkest) 56%,var(--black))
            raised: rgba(0x0b3a50ff), // color-mix(in srgb,var(--baltic-darkest) 92%,var(--baltic-light))
            raised_2: rgba(0x15475cff), // color-mix(in srgb,var(--baltic-darkest) 85%,var(--baltic-light))
            chrome: rgba(0x0f1d26ff),   // color-mix(in srgb,var(--baltic-darkest) 39%,var(--black))
            shadow: rgba(0x181414ff),   // var(--black)
            // Lines
            line: rgba(0x8fe3e826), // color-mix(in srgb,var(--baltic-light) 15%,transparent)
            line_strong: rgba(0x8fe3e852), // color-mix(in srgb,var(--baltic-light) 32%,transparent)
            // Text
            text: rgba(0xfcf9f6ff),  // var(--gray-light)
            muted: rgba(0xa6b3b9ff), // color-mix(in srgb,var(--gray-light) 66%,var(--baltic-darkest))
            // Accent
            accent: rgba(0x8fe3e8ff),        // var(--baltic-light)
            on_accent: rgba(0x002b43ff),     // var(--baltic-darkest)
            accent_strong: rgba(0x0a6190ff), // var(--baltic-mid)
            on_strong: rgba(0xfcf9f6ff),     // var(--gray-light)
            // Status
            ok: rgba(0x90cb62ff),      // var(--forest-light)
            on_ok: rgba(0x002b43ff),   // var(--baltic-darkest)
            note: rgba(0xf2ead4ff),    // var(--cream)
            on_note: rgba(0x002b43ff), // var(--baltic-darkest)
            warn: rgba(0xf1ba4bff),
            danger: rgba(0xfd736dff),
            on_danger: rgba(0x002b43ff), // var(--baltic-darkest)
            // Selection
            select: rgba(0xfaff00ff),      // var(--yellow)
            select_halo: rgba(0x00000000), // transparent
            select_wash: rgba(0xfaff0012), // color-mix(in srgb,var(--yellow) 7%,transparent)
            // Label fills
            c1: rgba(0x06b1c0ff),
            c2: rgba(0xc16302ff),
            c3: rgba(0xac85ebff),
            c4: rgba(0x6bb251ff),
            c5: rgba(0xc1558aff),
            c6: rgba(0xc19600ff),
            c7: rgba(0x2784d5ff),
            c8: rgba(0xca5551ff),
            c_other: rgba(0x7d93a0ff),
            // Label inks
            k1: rgba(0x002b43ff),
            k2: rgba(0xfcf9f6ff),
            k3: rgba(0x002b43ff),
            k4: rgba(0x002b43ff),
            k5: rgba(0xfcf9f6ff),
            k6: rgba(0x002b43ff),
            k7: rgba(0xfcf9f6ff),
            k8: rgba(0xfcf9f6ff),
            k_other: rgba(0x002b43ff),
            // Amounts
            h0: rgba(0x15475cff), // var(--raised-2)
            h1: rgba(0x0f617dff),
            h2: rgba(0x1488a2ff),
            h3: rgba(0x41b7c7ff),
            h4: rgba(0x8fe3e8ff),
            on_h3: rgba(0x002b43ff), // var(--baltic-darkest)
            on_h4: rgba(0x002b43ff), // var(--baltic-darkest)
            seq: rgba(0x8fe3e8ff),
            on_seq: rgba(0x002b43ff), // var(--baltic-darkest)
            // Vector values
            dv_n3: rgba(0x8fe3e8ff),
            dv_n2: rgba(0x1794b5ff),
            dv_n1: rgba(0x075378ff),
            dv_mid: rgba(0x0b212eff),
            dv_p1: rgba(0x80421aff),
            dv_p2: rgba(0xca7322ff),
            dv_p3: rgba(0xf8bf6cff),
            // Basemap
            m_sea: rgba(0x0b212eff), // color-mix(in srgb,var(--baltic-darkest) 56%,var(--black))
            m_land: rgba(0x06324aff), // color-mix(in srgb,var(--baltic-darkest) 96%,var(--baltic-light))
            m_b0: rgba(0x8fe3e866),   // color-mix(in srgb,var(--baltic-light) 40%,transparent)
            m_b1: rgba(0x8fe3e840),   // color-mix(in srgb,var(--baltic-light) 25%,transparent)
            m_b2: rgba(0x8fe3e824),   // color-mix(in srgb,var(--baltic-light) 14%,transparent)
            m_river: rgba(0x277ea3ff), // color-mix(in srgb,var(--baltic-mid) 78%,var(--baltic-light))
            m_road: rgba(0xf2ead46b),  // color-mix(in srgb,var(--cream) 42%,transparent)
            m_road2: rgba(0xf2ead433), // color-mix(in srgb,var(--cream) 20%,transparent)
        }
    }

    /// The light theme: Light Gray and Cream surfaces, Black text (ADR-0016).
    pub fn light() -> Self {
        Self {
            appearance: Appearance::Light,
            // Surfaces
            ground: rgba(0xfcf9f6ff),   // var(--gray-light)
            deep: rgba(0xf7f1e3ff),     // color-mix(in srgb,var(--cream) 55%,var(--gray-light))
            raised: rgba(0xf2f7f5ff), // color-mix(in srgb,var(--baltic-light) 9%,var(--gray-light))
            raised_2: rgba(0xe2f4f3ff), // color-mix(in srgb,var(--baltic-light) 24%,var(--gray-light))
            chrome: rgba(0xe5dec9ff),   // color-mix(in srgb,var(--cream) 92%,var(--gray-dark))
            shadow: rgba(0x002b4361),   // color-mix(in srgb,var(--baltic-darkest) 38%,transparent)
            // Lines
            line: rgba(0x002b4326), // color-mix(in srgb,var(--baltic-darkest) 15%,transparent)
            line_strong: rgba(0x002b4357), // color-mix(in srgb,var(--baltic-darkest) 34%,transparent)
            // Text
            text: rgba(0x181414ff),  // var(--black)
            muted: rgba(0x6f6b6aff), // color-mix(in srgb,var(--black) 62%,var(--gray-light))
            // Accent
            accent: rgba(0x0a6190ff),        // var(--baltic-mid)
            on_accent: rgba(0xfcf9f6ff),     // var(--gray-light)
            accent_strong: rgba(0x002b43ff), // var(--baltic-darkest)
            on_strong: rgba(0xfcf9f6ff),     // var(--gray-light)
            // Status
            ok: rgba(0x145439ff),    // var(--forest)
            on_ok: rgba(0xfcf9f6ff), // var(--gray-light)
            note: rgba(0x6b5829ff),
            on_note: rgba(0xfcf9f6ff), // var(--gray-light)
            warn: rgba(0x8b5502ff),
            danger: rgba(0xb7191cff),
            on_danger: rgba(0xfcf9f6ff), // var(--gray-light)
            // Selection
            select: rgba(0x002b43ff),      // var(--baltic-darkest)
            select_halo: rgba(0xfaff00ff), // var(--yellow)
            select_wash: rgba(0xfaff003d), // color-mix(in srgb,var(--yellow) 24%,transparent)
            // Label fills
            c1: rgba(0x008ca7ff),
            c2: rgba(0xdb6b04ff),
            c3: rgba(0x7444b4ff),
            c4: rgba(0x2f9f3dff),
            c5: rgba(0xa62b6dff),
            c6: rgba(0xae7c02ff),
            c7: rgba(0x0161bdff),
            c8: rgba(0xb02a2dff),
            c_other: rgba(0x7b7876ff),
            // Label inks
            k1: rgba(0xfcf9f6ff),
            k2: rgba(0xfcf9f6ff),
            k3: rgba(0xfcf9f6ff),
            k4: rgba(0xfcf9f6ff),
            k5: rgba(0xfcf9f6ff),
            k6: rgba(0xfcf9f6ff),
            k7: rgba(0xfcf9f6ff),
            k8: rgba(0xfcf9f6ff),
            k_other: rgba(0xfcf9f6ff),
            // Amounts
            h0: rgba(0xece9e6ff), // color-mix(in srgb,var(--black) 7%,var(--gray-light))
            h1: rgba(0xbde7efff),
            h2: rgba(0x73c6d9ff),
            h3: rgba(0x239abcff),
            h4: rgba(0x064163ff),
            on_h3: rgba(0x181414ff), // var(--black)
            on_h4: rgba(0xfcf9f6ff), // var(--gray-light)
            seq: rgba(0x0f86adff),
            on_seq: rgba(0x181414ff), // var(--black)
            // Vector values
            dv_n3: rgba(0x002b43ff),
            dv_n2: rgba(0x0f86adff),
            dv_n1: rgba(0x73c6d9ff),
            dv_mid: rgba(0xf1ebddff),
            dv_p1: rgba(0xebb16cff),
            dv_p2: rgba(0xcf6f19ff),
            dv_p3: rgba(0x7c350eff),
            // Basemap
            m_sea: rgba(0xe2f4f3ff), // color-mix(in srgb,var(--baltic-light) 24%,var(--gray-light))
            m_land: rgba(0xf8f2e7ff), // color-mix(in srgb,var(--cream) 45%,var(--gray-light))
            m_b0: rgba(0x002b4375),  // color-mix(in srgb,var(--baltic-darkest) 46%,transparent)
            m_b1: rgba(0x002b434d),  // color-mix(in srgb,var(--baltic-darkest) 30%,transparent)
            m_b2: rgba(0x002b432b),  // color-mix(in srgb,var(--baltic-darkest) 17%,transparent)
            m_river: rgba(0x469cb8ff), // color-mix(in srgb,var(--baltic-mid) 55%,var(--baltic-light))
            m_road: rgba(0x4f4e4d8c),  // color-mix(in srgb,var(--gray-dark) 55%,transparent)
            m_road2: rgba(0x4f4e4d47), // color-mix(in srgb,var(--gray-dark) 28%,transparent)
        }
    }

    /// The theme for an appearance.
    pub fn for_appearance(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Dark => Self::dark(),
            Appearance::Light => Self::light(),
        }
    }

    /// The colour of label slot `slot`, counted from 0. Slots past the eighth share
    /// the neutral (ADR-0017).
    pub fn label(&self, slot: usize) -> LabelColour {
        let (fill, ink) = match slot {
            0 => (self.c1, self.k1),
            1 => (self.c2, self.k2),
            2 => (self.c3, self.k3),
            3 => (self.c4, self.k4),
            4 => (self.c5, self.k5),
            5 => (self.c6, self.k6),
            6 => (self.c7, self.k7),
            7 => (self.c8, self.k8),
            _ => (self.c_other, self.k_other),
        };
        LabelColour { fill, ink }
    }

    /// The colour of a graph's label slot, as the core numbers it
    /// ([`relatitor_core::graph::LABEL_SLOTS`] and up are the neutral).
    pub fn slot(&self, slot: u32) -> LabelColour {
        self.label(usize::try_from(slot).unwrap_or(usize::MAX))
    }
}
