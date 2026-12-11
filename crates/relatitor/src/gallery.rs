//! The theme gallery: a debug view that shows every token as a swatch with its name,
//! in the current theme. Open it with `cargo run -p relatitor -- --gallery`.
//!
//! The gallery is a list of [`Section`]s. To show something new, such as
//! components, write a function that draws it from the theme and add it to
//! [`SECTIONS`].

use gpui::{
    AnyElement, App, Bounds, Context, FontFeatures, FontWeight, IntoElement, Render, Rgba,
    SharedString, Subscription, TaskExt as _, TitlebarOptions, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, size,
};
use relatitor_core::settings::ThemeChoice;

use crate::icons::{Icon, icon};
use crate::theme::{self, ActiveTheme, Appearance, LABEL_SLOTS, Theme, TokenGroup};
use crate::typography::{self, CAPTION, FONT_FILES, Face, MONO, SMALL, STYLES};

/// The window's initial size, in logical pixels.
const INITIAL_SIZE: (f32, f32) = (1440., 900.);

/// One part of the gallery: a title and a function that draws it.
pub struct Section {
    pub title: &'static str,
    pub render: fn(&Theme) -> AnyElement,
}

/// What the gallery shows, top to bottom.
pub const SECTIONS: &[Section] = &[
    Section {
        title: "Colour tokens",
        render: tokens_section,
    },
    Section {
        title: "Label slots, ink on fill",
        render: labels_section,
    },
    Section {
        title: "Text styles",
        render: type_section,
    },
    Section {
        title: "Icons",
        render: icons_section,
    },
];

/// The names of the label slots in order, then the neutral (ADR-0017).
const SLOT_NAMES: [&str; LABEL_SLOTS + 1] = [
    "cyan", "orange", "violet", "green", "magenta", "gold", "blue", "red", "neutral",
];

/// The root view of the gallery window.
pub struct Gallery {
    _appearance: Subscription,
}

impl Render for Gallery {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let choice = cx.global::<theme::ThemeState>().choice();
        typography::BODY
            .apply(div())
            .id("gallery")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.deep)
            .text_color(theme.text)
            .p_5()
            .flex()
            .flex_col()
            .gap_4()
            .child(header(&theme, choice))
            .children(SECTIONS.iter().map(|section| {
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(typography::HEADING.text(section.title))
                    .child((section.render)(&theme))
            }))
    }
}

/// The title, the theme in use and the Auto / Dark / Light switch.
fn header(theme: &Theme, choice: ThemeChoice) -> impl IntoElement {
    let appearance = match theme.appearance {
        Appearance::Dark => "dark",
        Appearance::Light => "light",
    };
    let choices = [
        (ThemeChoice::Auto, "Auto"),
        (ThemeChoice::Dark, "Dark"),
        (ThemeChoice::Light, "Light"),
    ];
    div()
        .flex()
        .items_center()
        .gap_4()
        .child(div().text_xl().child("Theme gallery"))
        .child(
            div()
                .text_color(theme.muted)
                .child(format!("Showing the {appearance} theme")),
        )
        .child(
            div()
                .flex()
                .gap_1()
                .p_1()
                .rounded_md()
                .bg(theme.ground)
                .border_1()
                .border_color(theme.line)
                .children(choices.into_iter().map(|(option, label)| {
                    let selected = option == choice;
                    div()
                        .id(label)
                        .px_3()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .when(selected, |this| {
                            this.bg(theme.accent).text_color(theme.on_accent)
                        })
                        .when(!selected, |this| this.hover(|this| this.bg(theme.raised_2)))
                        .child(label)
                        .on_click(move |_, _, cx| theme::set_choice(option, cx))
                })),
        )
}

/// Every token, by group. Small groups sit side by side.
fn tokens_section(theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .gap_x_8()
        .gap_y_4()
        .children(
            theme
                .token_groups()
                .into_iter()
                .map(|group| token_group(theme, group)),
        )
        .into_any_element()
}

/// Each label slot as a chip: its ink on its fill, as a node caption would be.
fn labels_section(theme: &Theme) -> AnyElement {
    div()
        .flex()
        .flex_wrap()
        .gap_3()
        .children(SLOT_NAMES.iter().enumerate().map(|(slot, name)| {
            let colour = theme.label(slot);
            let number = if slot < LABEL_SLOTS {
                format!("{}", slot + 1)
            } else {
                "9+".to_owned()
            };
            div()
                .px_3()
                .py_1()
                .rounded_full()
                .bg(colour.fill)
                .text_color(colour.ink)
                .child(format!("{number} {name}"))
        }))
        .into_any_element()
}

/// What each named style is shown with.
fn style_sample(name: &str) -> &'static str {
    match name {
        "heading" => "Fleet overview",
        "body" => "Every Relate database on this device. Read-only · snapshot",
        "small" => "12,408 nodes · 31,977 relationships · checkpoint 2 min ago",
        "caption" => "Properties",
        _ => "MATCH (a:Person)-[:KNOWS]->(b) WHERE a.age >= 30 AND b.name <> $name RETURN b",
    }
}

/// Every named text style, the weights that ship, and Fira Code's ligatures on and
/// off.
fn type_section(theme: &Theme) -> AnyElement {
    let label = |text: String| {
        div()
            .w(px(260.))
            .flex_none()
            .text_color(theme.muted)
            .child(CAPTION.text(text))
    };
    let row = |name: String, sample: AnyElement| {
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(label(name))
            .child(sample)
    };
    let styles = STYLES.iter().map(|(name, style)| {
        let spec = format!(
            "{name} · {} {}/{}",
            style.face.family(),
            style.size,
            style.line_height_px()
        );
        row(spec, style.text(style_sample(name)))
    });
    let weights = [Face::Interface, Face::Mono].map(|face| {
        let samples = FONT_FILES
            .iter()
            .filter(|file| file.family == face.family())
            .map(|file| {
                div().font_weight(file.weight).child(format!(
                    "{} {}",
                    weight_name(file.weight),
                    file.weight.0
                ))
            });
        let style = if face == Face::Mono {
            MONO
        } else {
            typography::BODY
        };
        row(
            format!("{} weights", face.family()),
            style
                .apply(div())
                .flex()
                .gap_4()
                .children(samples)
                .into_any_element(),
        )
    });
    let arrows = "-> <- => >= <= != == :: .. |> </";
    let ligatures_on = row(
        "ligatures on".into(),
        MONO.apply(div()).child(arrows).into_any_element(),
    );
    let ligatures_off = row(
        "ligatures off".into(),
        MONO.apply(div())
            .font_features(FontFeatures::disable_ligatures())
            .child(arrows)
            .into_any_element(),
    );
    div()
        .flex()
        .flex_col()
        .gap_2()
        .children(styles)
        .children(weights)
        .child(ligatures_on)
        .child(ligatures_off)
        .into_any_element()
}

fn weight_name(weight: FontWeight) -> &'static str {
    match weight.0 as u32 {
        400 => "Regular",
        500 => "Medium",
        600 => "SemiBold",
        700 => "Bold",
        _ => "Other",
    }
}

/// Every icon with its name, then icons beside words in the status colours, to show
/// that an icon takes the text colour around it.
fn icons_section(theme: &Theme) -> AnyElement {
    let cards = Icon::ALL.iter().map(|&each| {
        div()
            .w(px(112.))
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .py_2()
            .rounded_md()
            .bg(theme.ground)
            .border_1()
            .border_color(theme.line)
            .child(icon(each).size(px(24.)))
            .child(div().text_color(theme.muted).child(SMALL.text(each.name())))
    });
    let in_colour = [
        (Icon::Play, "Run", theme.accent),
        (Icon::Check, "Confirmed", theme.ok),
        (Icon::Info, "Note", theme.note),
        (Icon::Warning, "Warning", theme.warn),
        (Icon::Error, "Danger", theme.danger),
        (Icon::Lock, "Read-only", theme.muted),
        (Icon::Edit, "Editing", theme.text),
    ]
    .map(|(each, word, colour)| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .text_color(colour)
            .child(icon(each))
            .child(word)
    });
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(div().flex().flex_wrap().gap_2().children(cards))
        .child(div().flex().flex_wrap().gap_5().children(in_colour))
        .into_any_element()
}

fn token_group(theme: &Theme, group: TokenGroup) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_sm().text_color(theme.muted).child(group.name))
        .child(
            div().flex().flex_wrap().gap_2().children(
                group
                    .tokens
                    .into_iter()
                    .map(|token| swatch(theme, token.name, token.colour)),
            ),
        )
}

/// A card with the colour, its token name and its value.
fn swatch(theme: &Theme, name: &'static str, colour: Rgba) -> impl IntoElement {
    div()
        .w(px(132.))
        .flex()
        .items_center()
        .gap_2()
        .p_1()
        .rounded_md()
        .bg(theme.ground)
        .border_1()
        .border_color(theme.line)
        .child(
            div()
                .size(px(28.))
                .flex_none()
                .rounded_sm()
                .bg(colour)
                .border_1()
                .border_color(theme.line),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_xs().child(name))
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(hex_label(colour)),
                ),
        )
}

/// A colour as `#rrggbb`, with the alpha appended when it is not opaque.
fn hex_label(colour: Rgba) -> SharedString {
    let byte = |v: f32| (v * 255.).round() as u8;
    let (r, g, b, a) = (
        byte(colour.r),
        byte(colour.g),
        byte(colour.b),
        byte(colour.a),
    );
    if a == u8::MAX {
        format!("#{r:02x}{g:02x}{b:02x}").into()
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}").into()
    }
}

/// Opens the gallery as its own window.
pub fn open_gallery_window(cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(INITIAL_SIZE.0), px(INITIAL_SIZE.1)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::new_static("Relatitor theme gallery")),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        let appearance = theme::observe_system_appearance(window);
        cx.new(|_| Gallery {
            _appearance: appearance,
        })
    })
    .detach_and_log_err(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_labels_show_alpha_only_when_needed() {
        // Colour values are written only in the theme module, so compare shapes here.
        let theme = Theme::dark();
        // In the dark theme `--line` is the accent colour made translucent.
        let opaque = hex_label(theme.accent);
        assert!(opaque.starts_with('#') && opaque.len() == 7, "{opaque}");
        let translucent = hex_label(theme.line);
        assert!(translucent.starts_with(opaque.as_ref()), "{translucent}");
        assert_eq!(translucent.len(), 9);
        assert!(hex_label(theme.select_halo).ends_with("00"));
    }

    #[test]
    fn the_gallery_starts_with_the_tokens() {
        assert_eq!(SECTIONS[0].title, "Colour tokens");
    }

    #[test]
    fn the_gallery_shows_the_text_styles_and_the_icons() {
        let titles: Vec<&str> = SECTIONS.iter().map(|s| s.title).collect();
        assert!(titles.contains(&"Text styles"), "{titles:?}");
        assert!(titles.contains(&"Icons"), "{titles:?}");
    }

    #[test]
    fn every_style_has_a_sample_and_every_weight_a_name() {
        for (name, _) in STYLES {
            assert!(!style_sample(name).is_empty());
        }
        assert!(style_sample("mono").contains("->"));
        for file in FONT_FILES {
            assert_ne!(weight_name(file.weight), "Other", "{}", file.file);
        }
    }
}
