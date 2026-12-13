//! The theme gallery: a debug view that shows every token as a swatch with its name,
//! every text style and icon, and every shared component in each of its states,
//! in the current theme. Open it with `cargo run -p relatitor -- --gallery`, or
//! one section with `--gallery <section>` (for example `--gallery buttons`), so a
//! section fits in the window for a screenshot. The switcher at the top changes
//! the section too.
//!
//! The gallery is a list of [`Section`]s. To show something new, write a function
//! that draws it and add it to [`SECTIONS`]. A section that only needs the theme
//! is [`Draw::Theme`]; one with live controls, which keep state in the gallery, is
//! [`Draw::Live`].
//!
//! Tab and Shift-Tab move the focus through the live controls in the order they
//! are drawn (the gallery's root is a [`ui::focus_scope`]); Enter or Space
//! activates the focused control, and the line at the top says which one did.

mod components;
mod date_picker;
mod editor;
mod lists;
mod map;
mod values;
mod vectors;

use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, FontFeatures, FontWeight, IntoElement, Render,
    Rgba, SharedString, Subscription, TaskExt as _, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
};
use relatitor_core::settings::ThemeChoice;

use crate::icons::{Icon, icon};
use crate::theme::{self, ActiveTheme, Appearance, LABEL_SLOTS, Theme, TokenGroup};
use crate::typography::{self, CAPTION, FONT_FILES, Face, MONO, SMALL, STYLES};
use crate::ui::{
    self,
    segmented::{Segment, SegmentedControl},
    tab_bar::{Tab, TabBar, TabBarKind},
};

pub use components::Demo;

/// The window's initial size, in logical pixels.
const INITIAL_SIZE: (f32, f32) = (1440., 900.);

/// How a section is drawn.
pub enum Draw {
    /// From the theme alone.
    Theme(fn(&Theme) -> AnyElement),
    /// With live controls whose state the gallery keeps.
    Live(fn(&mut Gallery, &mut Window, &mut Context<Gallery>) -> AnyElement),
}

/// One part of the gallery: a short name for the command line and the switcher, a
/// title, and how to draw it.
pub struct Section {
    pub slug: &'static str,
    pub title: &'static str,
    pub render: Draw,
}

/// What the gallery shows, top to bottom.
pub const SECTIONS: &[Section] = &[
    Section {
        slug: "tokens",
        title: "Colour tokens",
        render: Draw::Theme(tokens_section),
    },
    Section {
        slug: "labels",
        title: "Label slots, ink on fill",
        render: Draw::Theme(labels_section),
    },
    Section {
        slug: "type",
        title: "Text styles",
        render: Draw::Theme(type_section),
    },
    Section {
        slug: "icons",
        title: "Icons",
        render: Draw::Theme(icons_section),
    },
    Section {
        slug: "buttons",
        title: "Buttons",
        render: Draw::Live(components::buttons),
    },
    Section {
        slug: "pills",
        title: "Pills",
        render: Draw::Live(components::pills),
    },
    Section {
        slug: "tabs",
        title: "Tab bars",
        render: Draw::Live(components::tabs),
    },
    Section {
        slug: "inputs",
        title: "Text input and search field",
        render: Draw::Live(components::inputs),
    },
    Section {
        slug: "editor",
        title: "Cypher editor",
        render: Draw::Live(editor::editor),
    },
    Section {
        slug: "toggles",
        title: "Switch and segmented control",
        render: Draw::Live(components::toggles),
    },
    Section {
        slug: "rows",
        title: "Key and value rows, section captions, list rows",
        render: Draw::Live(components::rows),
    },
    Section {
        slug: "lists",
        title: "Virtualized list and table",
        render: Draw::Live(lists::lists),
    },
    Section {
        slug: "overlays",
        title: "Tooltip, popover, context menu",
        render: Draw::Live(components::overlays),
    },
    Section {
        slug: "layout",
        title: "Split panel, empty state, inline progress",
        render: Draw::Live(components::layout),
    },
    Section {
        slug: "values",
        title: "Typed values, compact and expanded",
        render: Draw::Live(values::values),
    },
    Section {
        slug: "vectors",
        title: "Vector pictures",
        render: Draw::Live(vectors::vectors),
    },
    Section {
        slug: "map",
        title: "Map element",
        render: Draw::Live(map::map),
    },
    Section {
        slug: "date-picker",
        title: "Date picker, shaded by data",
        render: Draw::Live(date_picker::date_picker),
    },
];

/// The index of the section named `slug`.
pub fn section_index(slug: &str) -> Option<usize> {
    SECTIONS.iter().position(|section| section.slug == slug)
}

/// Every section's short name, for the command line's help.
pub fn section_slugs() -> Vec<&'static str> {
    SECTIONS.iter().map(|section| section.slug).collect()
}

/// The names of the label slots in order, then the neutral (ADR-0017).
const SLOT_NAMES: [&str; LABEL_SLOTS + 1] = [
    "cyan", "orange", "violet", "green", "magenta", "gold", "blue", "red", "neutral",
];

/// The root view of the gallery window.
pub struct Gallery {
    focus_handle: FocusHandle,
    /// The section shown, or every section.
    section: Option<usize>,
    /// The typed values' expanded rows.
    pub values: values::ValuesDemo,
    /// The vector pictures' sample vectors.
    pub vectors: vectors::VectorsDemo,
    /// The live components' state.
    pub demo: Demo,
    /// The Cypher editors.
    pub editor: editor::EditorDemo,
    /// The virtualized list's and table's state.
    pub lists: lists::ListsDemo,
    /// The map element.
    pub map: map::MapDemo,
    /// The date pickers, one per mode.
    pub date_picker: date_picker::DatePickerDemo,
    _appearance: Option<Subscription>,
}

impl Gallery {
    /// A gallery showing `section`, or every section.
    pub fn new(section: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            focus_handle,
            values: values::ValuesDemo::default(),
            vectors: vectors::VectorsDemo::default(),
            section,
            demo: Demo::new(cx),
            editor: editor::EditorDemo::new(cx),
            lists: lists::ListsDemo::new(cx),
            map: map::MapDemo::new(cx),
            date_picker: date_picker::DatePickerDemo::new(cx),
            _appearance: None,
        }
    }

    /// The section shown, or `None` for all of them.
    #[cfg(test)]
    pub fn section(&self) -> Option<usize> {
        self.section
    }

    fn sections(&self) -> Vec<usize> {
        match self.section {
            Some(index) => vec![index],
            None => (0..SECTIONS.len()).collect(),
        }
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let choice = cx.global::<theme::ThemeState>().choice();
        let header = header(self, &theme, choice, cx);
        let sections: Vec<AnyElement> = self
            .sections()
            .into_iter()
            .map(|index| {
                let section = &SECTIONS[index];
                let body = match section.render {
                    Draw::Theme(draw) => draw(&theme),
                    Draw::Live(draw) => draw(self, window, cx),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(typography::HEADING.text(section.title))
                    .child(body)
                    .into_any_element()
            })
            .collect();
        ui::focus_scope(
            typography::BODY
                .apply(div())
                .id("gallery")
                .track_focus(&self.focus_handle),
        )
        .size_full()
        .overflow_y_scroll()
        .bg(theme.deep)
        .text_color(theme.text)
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .child(header)
        .children(sections)
    }
}

/// The title, the theme in use, the Auto / Dark / Light switch, the section
/// switcher and the last control activated.
fn header(
    gallery: &Gallery,
    theme: &Theme,
    choice: ThemeChoice,
    cx: &mut Context<Gallery>,
) -> AnyElement {
    let appearance = match theme.appearance {
        Appearance::Dark => "dark",
        Appearance::Light => "light",
    };
    let choices = [ThemeChoice::Auto, ThemeChoice::Dark, ThemeChoice::Light];
    let selected_choice = choices.iter().position(|c| *c == choice).unwrap_or(0);
    let theme_switch = SegmentedControl::new("theme-choice")
        .option(Segment::new("Auto"))
        .option(Segment::new("Dark"))
        .option(Segment::new("Light"))
        .selected(selected_choice)
        .on_select(cx.listener(move |this, index: &usize, _, cx| {
            let option = choices[*index];
            this.demo.activated(format!("theme {option:?}"));
            theme::set_choice(option, cx);
        }));
    let switcher = std::iter::once("all")
        .chain(SECTIONS.iter().map(|s| s.slug))
        .fold(
            TabBar::new("sections", TabBarKind::Secondary),
            |bar, name| bar.tab(Tab::new(name)),
        )
        .selected(gallery.section.map_or(0, |index| index + 1))
        .on_select(cx.listener(|this, index: &usize, _, cx| {
            this.section = index.checked_sub(1);
            cx.notify();
        }));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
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
                .child(theme_switch)
                .child(
                    MONO.apply(div())
                        .text_color(theme.muted)
                        .child(format!("last activated: {}", gallery.demo.last_activated())),
                ),
        )
        .child(switcher)
        .into_any_element()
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

/// Opens the gallery as its own window, showing `section` or every section.
pub fn open_gallery_window(section: Option<usize>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(INITIAL_SIZE.0), px(INITIAL_SIZE.1)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::new_static("Relatitor theme gallery")),
            ..Default::default()
        }),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        let appearance = theme::observe_system_appearance(window);
        cx.new(|cx| {
            let mut gallery = Gallery::new(section, window, cx);
            gallery._appearance = Some(appearance);
            gallery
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

    mod keyboard {
        use super::*;
        use gpui::{Entity, KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};

        /// Opens the gallery on one section, headless, in `choice`.
        fn open<'a>(
            slug: &str,
            choice: ThemeChoice,
            cx: &'a mut TestAppContext,
        ) -> (Entity<Gallery>, &'a mut VisualTestContext) {
            cx.update(|cx| {
                theme::init_for_tests(choice, cx);
                ui::init(cx);
            });
            let section = section_index(slug);
            assert!(section.is_some(), "no section {slug}");
            let (gallery, cx) = cx.add_window_view(|window, cx| Gallery::new(section, window, cx));
            cx.run_until_parked();
            (gallery, cx)
        }

        /// Presses and releases `key`: GPUI clicks a focused element on key-up.
        fn press(key: &'static str, cx: &mut VisualTestContext) {
            cx.simulate_keystrokes(key);
            cx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse(key).expect("a keystroke"),
            });
            cx.run_until_parked();
        }

        fn tab(times: usize, cx: &mut VisualTestContext) {
            for _ in 0..times {
                press("tab", cx);
            }
        }

        fn last(gallery: &Entity<Gallery>, cx: &mut VisualTestContext) -> String {
            gallery.read_with(cx, |gallery, _| gallery.demo.last_activated().to_string())
        }

        /// The header's tab stops: three theme segments, then "all" and a tab
        /// per section.
        fn header_stops() -> usize {
            3 + 1 + SECTIONS.len()
        }

        #[gpui::test]
        fn tab_walks_the_live_buttons_in_order_and_enter_or_space_clicks(cx: &mut TestAppContext) {
            let (gallery, cx) = open("buttons", ThemeChoice::Dark, cx);
            assert_eq!(last(&gallery, cx), "nothing yet");
            tab(header_stops() + 1, cx);
            press("enter", cx);
            assert_eq!(last(&gallery, cx), "button Explain");
            tab(1, cx);
            press("space", cx);
            assert_eq!(last(&gallery, cx), "button Run");
            tab(1, cx);
            press("enter", cx);
            assert_eq!(last(&gallery, cx), "button Delete");
            tab(1, cx);
            press("space", cx);
            assert_eq!(last(&gallery, cx), "button Zoom in");
            press("shift-tab", cx);
            press("enter", cx);
            assert_eq!(last(&gallery, cx), "button Delete");
        }

        #[gpui::test]
        fn the_header_comes_first_and_answers_the_keyboard(cx: &mut TestAppContext) {
            let (gallery, cx) = open("buttons", ThemeChoice::Dark, cx);
            // The third stop is the Light segment of the theme switch.
            tab(3, cx);
            press("space", cx);
            assert_eq!(last(&gallery, cx), "theme Light");
            assert_eq!(cx.update(|_, cx| cx.theme().appearance), Appearance::Light);
            // Then the section switcher: "all", then a tab per section.
            tab(2, cx);
            press("enter", cx);
            assert_eq!(gallery.read_with(cx, |g, _| g.section()), Some(0));
            press("shift-tab", cx);
            press("enter", cx);
            assert_eq!(gallery.read_with(cx, |g, _| g.section()), None);
        }

        #[gpui::test]
        fn the_context_menu_follows_the_arrows(cx: &mut TestAppContext) {
            let (gallery, cx) = open("overlays", ThemeChoice::Light, cx);
            gallery.update_in(cx, |gallery, window, cx| {
                gallery.open_menu(gpui::point(px(40.), px(40.)), window, cx)
            });
            cx.run_until_parked();
            let menu = gallery
                .read_with(cx, |g, _| g.demo.open_menu())
                .expect("the menu is open");
            let highlighted =
                |cx: &mut VisualTestContext| menu.read_with(cx, |m, _| m.highlighted());
            assert_eq!(highlighted(cx), None);
            let mut seen = Vec::new();
            for _ in 0..5 {
                press("down", cx);
                seen.push(highlighted(cx).expect("an item is highlighted"));
            }
            // Expand, Find, Copy, then past the disabled Pin and the separator to
            // Delete, then round to the top.
            assert_eq!(seen, [0, 1, 2, 5, 0]);
            press("up", cx);
            assert_eq!(highlighted(cx), Some(5));
            press("enter", cx);
            assert_eq!(last(&gallery, cx), "menu Delete node");
            assert!(gallery.read_with(cx, |g, _| g.demo.open_menu()).is_none());
        }

        #[gpui::test]
        fn the_map_section_renders_and_its_fit_buttons_fit(cx: &mut TestAppContext) {
            use relatitor_core::basemap::projection::LonLat;
            let (gallery, cx) = open("map", ThemeChoice::Light, cx);
            let map = gallery.read_with(cx, |g, _| g.map.map.clone());
            let bounds = map
                .read_with(cx, |m, _| m.bounds())
                .expect("the map is painted");
            // The element's box, less its one-pixel border.
            assert_eq!(bounds.size.width, px(map::MAP_SIZE.0 - 2.));
            assert_eq!(bounds.size.height, px(map::MAP_SIZE.1 - 2.));
            assert!(map.read_with(cx, |m, _| m.overlays().len()) >= 5);
            // The section starts on Iberia, where the sample overlays are.
            let start = map.read_with(cx, |m, _| *m.viewport());
            let madrid = start.lonlat_to_screen(LonLat::new(-3.7, 40.4));
            assert!(madrid.x > 0. && madrid.x < start.width());
            assert!(madrid.y > 0. && madrid.y < start.height());
            let world_button = cx
                .debug_bounds("map-fit-world")
                .expect("the World button is drawn");
            cx.simulate_click(world_button.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            let world = map.read_with(cx, |m, _| *m.viewport());
            assert!((world.zoom() - world.min_zoom()).abs() < 1e-12);
            let iberia = cx
                .debug_bounds("map-fit-iberia")
                .expect("the Iberia button is drawn");
            cx.simulate_click(iberia.center(), gpui::Modifiers::none());
            cx.run_until_parked();
            let v = map.read_with(cx, |m, _| *m.viewport());
            assert!(v.zoom() > world.zoom() + 2., "{}", v.zoom());
            assert_eq!(v, start);
        }

        #[gpui::test]
        fn escape_closes_the_context_menu(cx: &mut TestAppContext) {
            let (gallery, cx) = open("overlays", ThemeChoice::Dark, cx);
            gallery.update_in(cx, |gallery, window, cx| {
                gallery.open_menu(gpui::point(px(40.), px(40.)), window, cx)
            });
            cx.run_until_parked();
            assert!(gallery.read_with(cx, |g, _| g.demo.open_menu()).is_some());
            press("escape", cx);
            assert!(gallery.read_with(cx, |g, _| g.demo.open_menu()).is_none());
            assert_eq!(last(&gallery, cx), "nothing yet");
        }

        #[gpui::test]
        fn the_date_picker_section_shows_every_mode_and_answers_the_keys(cx: &mut TestAppContext) {
            use relatitor_core::explore::calendar::PickMode;
            let (gallery, cx) = open("date-picker", ThemeChoice::Dark, cx);
            for mode in PickMode::ALL {
                let name = date_picker::picker_name(mode);
                assert!(cx.debug_bounds(name).is_some(), "{name}");
            }
            // 18 to 24 March hold no data; the busy spell does.
            assert!(
                cx.debug_bounds("gallery-date-day-empty-2024-03-20")
                    .is_some()
            );
            assert!(
                cx.debug_bounds("gallery-date-day-empty-2024-03-13")
                    .is_none()
            );
            let day = gallery
                .read_with(cx, |g, _| g.date_picker.picker(PickMode::Day).cloned())
                .expect("the Day picker");
            cx.update(|window, cx| {
                let focus = gpui::Focusable::focus_handle(day.read(cx), cx);
                window.focus(&focus, cx);
            });
            press("right", cx);
            press("enter", cx);
            assert_eq!(last(&gallery, cx), "date picker Thu 14 Mar 2024");
        }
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
