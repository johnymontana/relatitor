//! The gallery's component sections: every shared component (`crate::ui`) in each
//! of its states, held still, beside a live one to try with the pointer and the
//! keyboard.

use gpui::{
    AnyElement, AppContext as _, Axis, Bounds, Context, DismissEvent, ElementId, Entity,
    MouseButton, Pixels, Point, SharedString, Subscription, Window, anchored, deferred, div, point,
    prelude::*, px, size,
};

use crate::icons::Icon;
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{CAPTION, MONO, SMALL};
use crate::ui::{
    Interaction,
    button::{Button, ButtonKind},
    context_menu::{ContextMenu, ItemState, MenuItem},
    empty_state::EmptyState,
    key_value::KeyValueRow,
    list_row::ListRow,
    pill::{Pill, PillTone},
    popover::{GAP, MARGIN, PANEL_WIDTH, PanelSide, Popover, place_panel, popover_panel},
    progress::{InlineProgress, ProgressStatus},
    search_field::SearchField,
    section_caption::SectionCaption,
    segmented::{Segment, SegmentedControl},
    split_panel::{SplitPanel, SplitState},
    switch::Switch,
    tab_bar::{Tab, TabBar, TabBarKind},
    text_input::TextInput,
    tooltip::{Tooltip, tooltip_body},
};

use super::Gallery;

/// The width of a state column.
const CELL: f32 = 150.;
/// The width of the column that names each row.
const ROW_LABEL: f32 = 150.;

/// The database tabs (`docs/design/screens.md`, "Shell").
const DATABASE_TABS: [&str; 7] = [
    "Overview", "Query", "Ask", "Explore", "Ontology", "Schema", "Operate",
];

/// Explore's lenses, with their icons.
const LENSES: [(&str, Icon); 6] = [
    ("Graph", Icon::Graph),
    ("Table", Icon::Table),
    ("Map", Icon::Map),
    ("Time", Icon::Calendar),
    ("Vectors", Icon::Vectors),
    ("Reader", Icon::Reader),
];

/// Labels and counts for the sample sidebar.
const SAMPLE_LABELS: [(&str, u64); 4] = [
    ("Person", 12_408),
    ("Company", 3_115),
    ("City", 842),
    ("Document", 96),
];

/// The live components' state.
pub struct Demo {
    last: SharedString,
    primary_tab: usize,
    lens: usize,
    switch_on: bool,
    safe_mode: bool,
    result_view: usize,
    label: usize,
    popover_open: bool,
    text: Entity<TextInput>,
    limit: Entity<TextInput>,
    search: Entity<TextInput>,
    text_previews: Vec<Entity<TextInput>>,
    search_previews: Vec<Entity<TextInput>>,
    menu: Option<(Entity<ContextMenu>, Point<Pixels>, Subscription)>,
    menu_preview: Entity<ContextMenu>,
    split: Entity<SplitState>,
    split_stacked: Entity<SplitState>,
    split_previews: Vec<Entity<SplitState>>,
}

impl Demo {
    pub fn new(cx: &mut Context<Gallery>) -> Self {
        let text = cx.new(|cx| TextInput::new(cx).placeholder("Property name"));
        let search = SearchField::build("Search this database", Some("⌘K"), cx);
        let limit = cx.new(|cx| TextInput::new(cx).mono(true).text_value("1000"));
        let text_previews = Interaction::ALL
            .iter()
            .map(|&state| {
                cx.new(|cx| {
                    TextInput::new(cx)
                        .text_value("Ada Lovelace")
                        .preview(state)
                        .disabled(state == Interaction::Disabled)
                })
            })
            .collect();
        let search_previews = Interaction::ALL
            .iter()
            .map(|&state| {
                cx.new(|cx| {
                    SearchField::configure(TextInput::new(cx), "Search", Some("⌘K"))
                        .preview(state)
                        .disabled(state == Interaction::Disabled)
                })
            })
            .collect();
        for input in [&text, &search, &limit] {
            cx.subscribe(input, |gallery: &mut Gallery, input, event, cx| {
                let text = input.read(cx).text().to_owned();
                gallery.demo.activated(format!("input {event:?}: {text:?}"));
                cx.notify();
            })
            .detach();
        }
        let menu_preview = cx.new(|cx| {
            sample_menu(ContextMenu::empty(cx))
                .preview(0, ItemState::Rest)
                .preview(1, ItemState::Hover)
                .preview(2, ItemState::Pressed)
                .preview(3, ItemState::Highlighted)
        });
        Self {
            last: "nothing yet".into(),
            primary_tab: 1,
            lens: 0,
            switch_on: true,
            safe_mode: false,
            result_view: 0,
            label: 0,
            popover_open: false,
            text,
            limit,
            search,
            text_previews,
            search_previews,
            menu: None,
            menu_preview,
            split: cx.new(|_| SplitState::new(Axis::Horizontal, 0.35)),
            split_stacked: cx.new(|_| SplitState::new(Axis::Vertical, 0.5)),
            split_previews: Interaction::ALL
                .iter()
                .map(|_| cx.new(|_| SplitState::new(Axis::Horizontal, 0.5)))
                .collect(),
        }
    }

    /// Records that a control was used, for the line at the top of the gallery.
    pub fn activated(&mut self, what: impl Into<SharedString>) {
        self.last = what.into();
    }

    /// The last control used.
    pub fn last_activated(&self) -> SharedString {
        self.last.clone()
    }

    /// The open context menu, if any.
    #[cfg(test)]
    pub fn open_menu(&self) -> Option<Entity<ContextMenu>> {
        self.menu.as_ref().map(|(menu, _, _)| menu.clone())
    }
}

/// A listener that records `what` as the last control activated.
fn record(
    what: &'static str,
    cx: &mut Context<Gallery>,
) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |gallery, _, _, cx| {
        gallery.demo.activated(what);
        cx.notify();
    })
}

/// A small caption over a group.
fn caption(theme: &Theme, text: &str) -> impl IntoElement {
    div()
        .text_color(theme.muted)
        .child(CAPTION.text(SharedString::from(text.to_owned())))
}

/// A grid: a header of state names, then one row per variant with a cell per
/// state and a last, live cell.
fn state_grid(theme: &Theme, rows: Vec<(String, Vec<AnyElement>)>) -> AnyElement {
    let header = div()
        .flex()
        .items_center()
        .child(div().w(px(ROW_LABEL)).flex_none())
        .children(
            Interaction::ALL
                .iter()
                .map(|state| state.name())
                .chain(["live"])
                .map(|name| div().w(px(CELL)).flex_none().child(caption(theme, name))),
        );
    div()
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(header)
        .children(rows.into_iter().map(|(name, cells)| {
            div()
                .flex()
                .items_center()
                .child(
                    SMALL
                        .apply(div())
                        .w(px(ROW_LABEL))
                        .flex_none()
                        .text_color(theme.muted)
                        .child(name),
                )
                .children(
                    cells
                        .into_iter()
                        .map(|cell| div().w(px(CELL)).flex_none().flex().child(cell)),
                )
        }))
        .into_any_element()
}

/// A preview for every state, then a live one.
fn per_state(
    mut preview: impl FnMut(Interaction) -> AnyElement,
    live: AnyElement,
) -> Vec<AnyElement> {
    Interaction::ALL
        .iter()
        .map(|&state| preview(state))
        .chain([live])
        .collect()
}

fn id(parts: impl std::fmt::Display) -> ElementId {
    ElementId::Name(SharedString::from(parts.to_string()))
}

/// Every kind of button in every state.
pub fn buttons(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let _ = gallery;
    let sample = |kind: ButtonKind, key: &str| -> Button {
        let button = match kind {
            ButtonKind::Default => Button::new(id(key), "Explain").icon(Icon::Plan),
            ButtonKind::Primary => Button::new(id(key), "Run").icon(Icon::Play),
            ButtonKind::Danger => Button::new(id(key), "Delete").icon(Icon::Trash),
            ButtonKind::IconOnly => Button::icon_only(id(key), Icon::ZoomIn, "Zoom in"),
        };
        button.kind(kind)
    };
    let rows = ButtonKind::ALL
        .iter()
        .map(|&kind| {
            let live_label = match kind {
                ButtonKind::Default => "button Explain",
                ButtonKind::Primary => "button Run",
                ButtonKind::Danger => "button Delete",
                ButtonKind::IconOnly => "button Zoom in",
            };
            let cells = per_state(
                |state| {
                    sample(kind, &format!("{}-{}", kind.name(), state.name()))
                        .preview(state)
                        .disabled(state == Interaction::Disabled)
                        .into_any_element()
                },
                sample(kind, &format!("{}-live", kind.name()))
                    .on_click(record(live_label, cx))
                    .into_any_element(),
            );
            (kind.name().to_owned(), cells)
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(state_grid(&theme, rows))
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Icon-only buttons carry their label as a tooltip. Tab to a live button and press Enter or Space."),
        )
        .into_any_element()
}

/// Every tone with an icon, a dot or neither, then pills as controls in every state.
pub fn pills(_: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let words = |tone: PillTone| match tone {
        PillTone::Neutral => ("Read-only · snapshot", Icon::Lock),
        PillTone::Confirmed => ("12 checks passed", Icon::Check),
        PillTone::Warning => ("3 findings", Icon::Warning),
        PillTone::Danger => ("Check failed", Icon::Error),
        PillTone::Accent => ("Read-only · live", Icon::Eye),
    };
    let labels = PillTone::ALL.iter().map(|&tone| {
        let (text, each) = words(tone);
        let name = tone.name();
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                SMALL
                    .apply(div())
                    .w(px(ROW_LABEL))
                    .text_color(theme.muted)
                    .child(name),
            )
            .child(Pill::new(id(format!("{name}-plain")), text).tone(tone))
            .child(
                Pill::new(id(format!("{name}-icon")), text)
                    .tone(tone)
                    .icon(each),
            )
            .child(Pill::new(id(format!("{name}-dot")), text).tone(tone).dot())
    });
    let rows = PillTone::ALL
        .iter()
        .map(|&tone| {
            let (_, each) = words(tone);
            let text = match tone {
                PillTone::Neutral => "timeout 30 s",
                PillTone::Confirmed => "safe mode",
                PillTone::Warning => "no row limit",
                PillTone::Danger => "writes on",
                PillTone::Accent => "live",
            };
            let live_label = match tone {
                PillTone::Neutral => "pill timeout",
                PillTone::Confirmed => "pill safe mode",
                PillTone::Warning => "pill row limit",
                PillTone::Danger => "pill writes",
                PillTone::Accent => "pill live",
            };
            let cells = per_state(
                |state| {
                    Pill::new(id(format!("{}-{}", tone.name(), state.name())), text)
                        .tone(tone)
                        .icon(each)
                        .preview(state)
                        .disabled(state == Interaction::Disabled)
                        .into_any_element()
                },
                Pill::new(id(format!("{}-live", tone.name())), text)
                    .tone(tone)
                    .icon(each)
                    .on_click(record(live_label, cx))
                    .into_any_element(),
            );
            (format!("{} control", tone.name()), cells)
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(caption(
            &theme,
            "As labels: plain, with an icon, with a dot",
        ))
        .child(div().flex().flex_col().gap_2().children(labels))
        .child(caption(&theme, "As controls, such as the guardrail pills"))
        .child(state_grid(&theme, rows))
        .into_any_element()
}

/// The primary and secondary tab bars live, then single tabs in every state.
pub fn tabs(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let primary = DATABASE_TABS
        .iter()
        .fold(
            TabBar::new("database-tabs", TabBarKind::Primary),
            |bar, name| bar.tab(Tab::new(*name)),
        )
        .selected(gallery.demo.primary_tab)
        .on_select(cx.listener(|gallery, index: &usize, _, cx| {
            gallery.demo.primary_tab = *index;
            gallery
                .demo
                .activated(format!("tab {}", DATABASE_TABS[*index]));
            cx.notify();
        }));
    let secondary = LENSES
        .iter()
        .enumerate()
        .fold(
            TabBar::new("lenses", TabBarKind::Secondary),
            |bar, (i, (name, each))| {
                // The Reader lens shows disabled, as when the data does not support it.
                bar.tab(Tab::new(*name).icon(*each).disabled(i == LENSES.len() - 1))
            },
        )
        .selected(gallery.demo.lens)
        .on_select(cx.listener(|gallery, index: &usize, _, cx| {
            gallery.demo.lens = *index;
            gallery.demo.activated(format!("lens {}", LENSES[*index].0));
            cx.notify();
        }));
    let mut rows = Vec::new();
    for kind in TabBarKind::ALL {
        for selected in [false, true] {
            let name = format!(
                "{} {}",
                kind.name(),
                if selected { "selected" } else { "not selected" }
            );
            let bar = |key: String, state: Option<Interaction>| {
                let tab = Tab::new(if kind == TabBarKind::Primary {
                    "Query"
                } else {
                    "Graph"
                });
                let tab = match state {
                    Some(state) => tab.preview(state),
                    None => tab,
                };
                // A one-tab bar; when the tab is meant not to be selected, point the
                // selection past it.
                TabBar::new(id(key), kind)
                    .tab(tab)
                    .selected(if selected { 0 } else { 1 })
            };
            let cells = per_state(
                |state| bar(format!("{name}-{}", state.name()), Some(state)).into_any_element(),
                bar(format!("{name}-live"), None)
                    .on_select(record_index("tab preview", cx))
                    .into_any_element(),
            );
            rows.push((name, cells));
        }
    }
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(caption(&theme, "Primary: a database's tabs"))
        .child(primary)
        .child(caption(
            &theme,
            "Secondary: Explore's lenses (Reader disabled)",
        ))
        .child(secondary)
        .child(state_grid(&theme, rows))
        .into_any_element()
}

/// An `on_select` listener that records `what`.
fn record_index(
    what: &'static str,
    cx: &mut Context<Gallery>,
) -> impl Fn(&usize, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |gallery, _: &usize, _, cx| {
        gallery.demo.activated(what);
        cx.notify();
    })
}

/// The text input and the search field in every state.
pub fn inputs(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let demo = &gallery.demo;
    let cells = |previews: &[Entity<TextInput>], live: &Entity<TextInput>| {
        previews
            .iter()
            .map(|input| {
                div()
                    .w(px(CELL - 12.))
                    .child(input.clone())
                    .into_any_element()
            })
            .chain([div()
                .w(px(CELL - 12.))
                .child(live.clone())
                .into_any_element()])
            .collect::<Vec<_>>()
    };
    let rows = vec![
        (
            "text input".to_owned(),
            cells(&demo.text_previews, &demo.text),
        ),
        (
            "search field".to_owned(),
            cells(&demo.search_previews, &demo.search),
        ),
    ];
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(state_grid(&theme, rows))
        .child(caption(&theme, "The search field in the title bar"))
        .child(div().w(px(380.)).child(demo.search.clone()))
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Enter submits; Escape empties the search field. The line at the top shows what the inputs report."),
        )
        .into_any_element()
}

/// The switch off and on, and segments selected and not, in every state.
pub fn toggles(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let demo = &gallery.demo;
    let mut rows = Vec::new();
    for on in [false, true] {
        let name = if on { "switch on" } else { "switch off" };
        let live = if on {
            Switch::new("switch-live-on", demo.switch_on)
                .label("Live")
                .on_change(cx.listener(|gallery, on: &bool, _, cx| {
                    gallery.demo.switch_on = *on;
                    gallery.demo.activated(format!("switch {on}"));
                    cx.notify();
                }))
        } else {
            Switch::new("switch-live-off", demo.safe_mode)
                .label("Safe mode")
                .on_change(cx.listener(|gallery, on: &bool, _, cx| {
                    gallery.demo.safe_mode = *on;
                    gallery.demo.activated(format!("safe mode {on}"));
                    cx.notify();
                }))
        };
        let cells = per_state(
            |state| {
                Switch::new(id(format!("{name}-{}", state.name())), on)
                    .label(if on { "On" } else { "Off" })
                    .preview(state)
                    .disabled(state == Interaction::Disabled)
                    .into_any_element()
            },
            live.into_any_element(),
        );
        rows.push((name.to_owned(), cells));
    }
    for selected in [false, true] {
        let name = if selected {
            "segment selected"
        } else {
            "segment"
        };
        let cells = per_state(
            |state| {
                let segment = Segment::new("Table")
                    .preview(state)
                    .disabled(state == Interaction::Disabled);
                let control = SegmentedControl::new(id(format!("{name}-{}", state.name())));
                let control = if selected {
                    control.option(segment).selected(0)
                } else {
                    control.option(segment).selected(1)
                };
                control.into_any_element()
            },
            SegmentedControl::new(id(format!("{name}-live")))
                .option(Segment::new("Table"))
                .selected(if selected { 0 } else { 1 })
                .on_select(record_index("segment preview", cx))
                .into_any_element(),
        );
        rows.push((name.to_owned(), cells));
    }
    let views = [
        ("Graph", Icon::Graph),
        ("Table", Icon::Table),
        ("Plan", Icon::Plan),
        ("Raw", Icon::Code),
    ];
    let result_views = views
        .iter()
        .fold(
            SegmentedControl::new("result-view"),
            |control, (name, each)| control.option(Segment::new(*name).icon(*each)),
        )
        .selected(demo.result_view)
        .on_select(cx.listener(move |gallery, index: &usize, _, cx| {
            gallery.demo.result_view = *index;
            gallery
                .demo
                .activated(format!("result view {}", views[*index].0));
            cx.notify();
        }));
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(state_grid(&theme, rows))
        .child(caption(&theme, "A segmented control"))
        .child(div().flex().child(result_views))
        .into_any_element()
}

/// An inspector card of key and value rows under captions, and list rows with
/// counts in every state.
pub fn rows(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let selected_label = gallery.demo.label;
    let card = div()
        .w(px(340.))
        .flex_none()
        .flex()
        .flex_col()
        .pb(px(8.))
        .rounded(px(8.))
        .bg(theme.ground)
        .border_1()
        .border_color(theme.line)
        .child(SectionCaption::new("Properties").rule())
        .child(KeyValueRow::new("name", "Ada Lovelace"))
        .child(KeyValueRow::new("born", "1815-12-10").mono().note("DATE"))
        .child(KeyValueRow::new("occupation", "Mathematician, writer"))
        .child(
            KeyValueRow::new("embedding", "VECTOR<FLOAT32>(1536)")
                .mono()
                .note("16 non-zero · norm 1.00"),
        )
        .child(KeyValueRow::new(
            "a_very_long_property_key",
            "keys are cut short",
        ))
        .child(SectionCaption::new("Relationships").count(31_977))
        .child(
            SectionCaption::new("Saved queries").end(
                Button::icon_only("save-query", Icon::Plus, "Save query")
                    .on_click(record("button Save query", cx)),
            ),
        );
    let sidebar = div()
        .w(px(260.))
        .flex_none()
        .flex()
        .flex_col()
        .py(px(4.))
        .rounded(px(8.))
        .bg(theme.ground)
        .border_1()
        .border_color(theme.line)
        .child(SectionCaption::new("Labels").count(4))
        .children(
            SAMPLE_LABELS
                .iter()
                .enumerate()
                .map(|(slot, (name, count))| {
                    ListRow::new(id(format!("label-{name}")), *name)
                        .dot(theme.label(slot).fill)
                        .count(*count)
                        .selected(slot == selected_label)
                        .on_click(cx.listener(move |gallery, _, _, cx| {
                            gallery.demo.label = slot;
                            gallery.demo.activated(format!("row {name}"));
                            cx.notify();
                        }))
                }),
        )
        .child(SectionCaption::new("Relationship types"))
        .child(
            ListRow::new("rel-knows", "KNOWS")
                .icon(Icon::Route)
                .count(31_977)
                .on_click(record("row KNOWS", cx)),
        )
        .child(
            ListRow::new("rel-works", "WORKS_AT")
                .icon(Icon::Route)
                .count(9_204)
                .disabled(true),
        );
    let mut grid = Vec::new();
    for selected in [false, true] {
        let name = if selected { "row selected" } else { "row" };
        let cells = per_state(
            |state| {
                ListRow::new(id(format!("{name}-{}", state.name())), "Person")
                    .dot(theme.label(0).fill)
                    .count(12_408)
                    .selected(selected)
                    .preview(state)
                    .into_any_element()
            },
            ListRow::new(id(format!("{name}-live")), "Person")
                .dot(theme.label(0).fill)
                .count(12_408)
                .selected(selected)
                .on_click(record("row preview", cx))
                .into_any_element(),
        );
        grid.push((name.to_owned(), cells));
    }
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .items_start()
                .gap_5()
                .child(card)
                .child(sidebar),
        )
        .child(caption(&theme, "List rows with a count"))
        .child(state_grid(&theme, grid))
        .into_any_element()
}

/// The menu the gallery opens, and previews.
fn sample_menu(menu: ContextMenu) -> ContextMenu {
    menu.item(MenuItem::new("Expand neighbours").icon(Icon::Expand))
        .item(MenuItem::new("Find similar").icon(Icon::Sparkle))
        .item(MenuItem::new("Copy id").icon(Icon::Copy).shortcut("⌘C"))
        .item(MenuItem::new("Edit").icon(Icon::Edit).shortcut("⏎"))
        .item(MenuItem::new("Pin result").icon(Icon::Pin).disabled(true))
        .separator()
        .item(MenuItem::new("Delete node").icon(Icon::Trash).danger())
}

impl Gallery {
    /// Opens the sample context menu at `position`.
    pub(super) fn open_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entity = cx.entity().downgrade();
        let menu = ContextMenu::new(window, cx, |menu| {
            let pick = |name: &'static str| {
                let entity = entity.clone();
                move |_: &mut Window, cx: &mut gpui::App| {
                    entity
                        .update(cx, |gallery, cx| {
                            gallery.demo.activated(format!("menu {name}"));
                            cx.notify();
                        })
                        .ok();
                }
            };
            menu.item(
                MenuItem::new("Expand neighbours")
                    .icon(Icon::Expand)
                    .on_select(pick("Expand neighbours")),
            )
            .item(
                MenuItem::new("Find similar")
                    .icon(Icon::Sparkle)
                    .on_select(pick("Find similar")),
            )
            .item(
                MenuItem::new("Copy id")
                    .icon(Icon::Copy)
                    .shortcut("⌘C")
                    .on_select(pick("Copy id")),
            )
            .item(MenuItem::new("Pin result").icon(Icon::Pin).disabled(true))
            .separator()
            .item(
                MenuItem::new("Delete node")
                    .icon(Icon::Trash)
                    .danger()
                    .on_select(pick("Delete node")),
            )
        });
        let subscription =
            cx.subscribe_in(&menu, window, |gallery, _, _: &DismissEvent, window, cx| {
                gallery.demo.menu = None;
                // Give the focus back to the page, so Tab carries on from the top.
                window.focus(&gallery.focus_handle, cx);
                cx.notify();
            });
        self.demo.menu = Some((menu, position, subscription));
        cx.notify();
    }
}

/// The size of the small window [`placement_frame`] draws.
const FRAME: (f32, f32) = (300., 230.);

/// An open popover in a small window, placed by the popover's own rule
/// ([`place_panel`]) with its trigger at `trigger_y`: below the trigger when there
/// is room, above it when there is not.
fn placement_frame(theme: &Theme, id: &'static str, trigger_y: f32) -> impl IntoElement {
    // The trigger's box and the panel's height, in the frame's coordinates.
    let trigger = Bounds::new(point(px(24.), px(trigger_y)), size(px(112.), px(26.)));
    let panel = size(px(PANEL_WIDTH), px(84.));
    let placed = place_panel(
        trigger,
        panel,
        size(px(FRAME.0), px(FRAME.1)),
        px(GAP),
        px(MARGIN),
    );
    let side = match placed.side {
        PanelSide::Below => "below",
        PanelSide::Above => "above",
    };
    div()
        .relative()
        .flex_none()
        .w(px(FRAME.0))
        .h(px(FRAME.1))
        .rounded(px(8.))
        .border_1()
        .border_dashed()
        .border_color(theme.line_strong)
        .bg(theme.deep)
        .child(
            div()
                .absolute()
                .left(trigger.origin.x)
                .top(trigger.origin.y)
                .child(Button::new(ElementId::Name(id.into()), "Guardrails").icon(Icon::Shield)),
        )
        .child(
            popover_panel(theme)
                .absolute()
                .left(placed.origin.x)
                .top(placed.origin.y)
                .h(panel.height)
                .overflow_hidden()
                .child(
                    div()
                        .text_color(theme.muted)
                        .child(CAPTION.text("Guardrails")),
                )
                .child(KeyValueRow::new("timeout", "30 s").mono())
                .child(
                    SMALL
                        .apply(div())
                        .text_color(theme.muted)
                        .child(format!("Opens {side} its trigger")),
                ),
        )
}

/// A tooltip, a popover and a context menu, each shown open in place and live.
pub fn overlays(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let tooltip = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(caption(&theme, "Tooltip"))
        .child(
            div()
                .flex()
                .child(tooltip_body(&theme, "Run".into(), Some("⌘↵".into()))),
        )
        .child(div().flex().child(tooltip_body(
            &theme,
            "Fit the graph to the view".into(),
            None,
        )))
        .child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("tooltip-live", "Hover me")
                        .on_click(record("button Hover me", cx))
                        .into_any_element(),
                )
                .child(
                    div()
                        .id("tooltip-target")
                        .child(
                            Button::icon_only("fit", Icon::Fit, "Fit")
                                .on_click(record("button Fit", cx)),
                        )
                        .tooltip(Tooltip::text("Fit the graph to the view", Some("⇧1"))),
                ),
        );
    let panel_content = |theme: &Theme| {
        popover_panel(theme)
            .child(
                div()
                    .text_color(theme.muted)
                    .child(CAPTION.text("Guardrails")),
            )
            .child(KeyValueRow::new("timeout", "30 s").mono())
            .child(
                div().flex().child(
                    Pill::new("popover-pill", "safe mode")
                        .tone(PillTone::Confirmed)
                        .dot(),
                ),
            )
            .child(
                SMALL
                    .apply(div())
                    .text_color(theme.muted)
                    .child("Row limit"),
            )
    };
    let limit = gallery.demo.limit.clone();
    let popover = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(caption(&theme, "Popover"))
        .child(
            Popover::new("guardrails", gallery.demo.popover_open)
                .trigger(
                    Button::new("guardrails-button", "Guardrails")
                        .icon(Icon::Shield)
                        .on_click(cx.listener(|gallery, _, _, cx| {
                            gallery.demo.popover_open = !gallery.demo.popover_open;
                            gallery.demo.activated("button Guardrails");
                            cx.notify();
                        })),
                )
                .content(
                    panel_content(&theme).child(limit).child(
                        Button::new("popover-close", "Done")
                            .kind(ButtonKind::Primary)
                            .on_click(cx.listener(|gallery, _, _, cx| {
                                gallery.demo.popover_open = false;
                                gallery.demo.activated("button Done");
                                cx.notify();
                            })),
                    ),
                )
                .on_dismiss({
                    let gallery = cx.entity().downgrade();
                    move |_, cx| {
                        gallery
                            .update(cx, |gallery, cx| {
                                gallery.demo.popover_open = false;
                                cx.notify();
                            })
                            .ok();
                    }
                }),
        )
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Open, drawn in place:"),
        )
        .child(
            panel_content(&theme).child(
                MONO.apply(div())
                    .h(px(28.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .bg(theme.deep)
                    .border_1()
                    .border_color(theme.line_strong)
                    .child("1000"),
            ),
        )
        .child(
            SMALL
                .apply(div())
                .text_color(theme.muted)
                .child("Beside its trigger, never over it: room below, and none below"),
        )
        .child(placement_frame(&theme, "placement-below", 24.))
        .child(placement_frame(
            &theme,
            "placement-above",
            FRAME.1 - 26. - 18.,
        ));
    let target = div()
        .id("menu-target")
        .tab_index(0)
        .w(px(320.))
        .h(px(84.))
        .flex()
        .items_center()
        .justify_center()
        .p_2()
        .rounded(px(8.))
        .border_1()
        .border_dashed()
        .border_color(theme.line_strong)
        .text_color(theme.muted)
        .cursor_context_menu()
        .hover(|s| s.bg(theme.raised))
        .focus_visible(move |s| s.shadow(crate::ui::interaction::focus_ring(&theme)))
        .child(SMALL.text("Right-click here, or Tab here and press Enter"))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|gallery, event: &gpui::MouseDownEvent, window, cx| {
                gallery.open_menu(event.position, window, cx);
            }),
        )
        .on_click(
            cx.listener(|gallery, event: &gpui::ClickEvent, window, cx| {
                if let gpui::ClickEvent::Keyboard(key) = event {
                    gallery.open_menu(key.bounds.center(), window, cx);
                }
            }),
        );
    let theme = cx.theme().clone();
    let menu = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(caption(&theme, "Context menu"))
        .child(target)
        .child(SMALL.apply(div()).text_color(theme.muted).child(
            "Held in each item state: rest, hover, pressed, keyboard highlight, disabled, danger",
        ))
        .child(div().w(px(240.)).child(gallery.demo.menu_preview.clone()))
        .when_some(gallery.demo.menu.as_ref(), |this, (menu, at, _)| {
            this.child(
                deferred(
                    anchored()
                        .position(*at)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu.clone()),
                )
                .with_priority(2),
            )
        });
    div()
        .flex()
        .items_start()
        .gap(px(48.))
        .child(tooltip)
        .child(popover)
        .child(menu)
        .into_any_element()
}

/// Split panels, empty states and inline progress.
pub fn layout(gallery: &mut Gallery, _: &mut Window, cx: &mut Context<Gallery>) -> AnyElement {
    let theme = cx.theme().clone();
    let demo = &gallery.demo;
    let frame = |theme: &Theme| {
        div()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(theme.ground)
            .border_1()
            .border_color(theme.line)
    };
    let sidebar = div()
        .flex()
        .flex_col()
        .py(px(4.))
        .child(SectionCaption::new("Labels"))
        .children(
            SAMPLE_LABELS
                .iter()
                .take(3)
                .enumerate()
                .map(|(slot, (name, count))| {
                    ListRow::new(id(format!("split-{name}")), *name)
                        .dot(theme.label(slot).fill)
                        .count(*count)
                }),
        );
    let empty = EmptyState::new(Icon::Play, "No results yet")
        .message("Write a query and press ⌘↵ to run it.")
        .action(
            Button::new("empty-run", "Run query")
                .kind(ButtonKind::Primary)
                .icon(Icon::Play)
                .on_click(record("button Run query", cx)),
        );
    let stacked = SplitPanel::new("stacked", &demo.split_stacked)
        .first(div().p_3().child(SMALL.text("Editor")))
        .second(div().p_3().child(SMALL.text("Results")));
    let live = div()
        .flex()
        .gap_4()
        .child(
            frame(&theme).w(px(620.)).h(px(230.)).child(
                SplitPanel::new("side-by-side", &demo.split)
                    .first(sidebar)
                    .second(empty),
            ),
        )
        .child(frame(&theme).w(px(240.)).h(px(230.)).child(stacked));
    let dividers = Interaction::ALL
        .iter()
        .zip(&demo.split_previews)
        .map(|(state, split)| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(caption(&theme, state.name()))
                .child(
                    frame(&theme).w(px(140.)).h(px(56.)).child(
                        SplitPanel::new(id(format!("divider-{}", state.name())), split)
                            .preview(*state)
                            .disabled(*state == Interaction::Disabled),
                    ),
                )
        });
    let progress = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(InlineProgress::new("progress-known", "Building vector index").fraction(0.42))
        .child(InlineProgress::new("progress-unknown", "Running query"))
        .child(
            InlineProgress::new("progress-done", "Checkpoint written").status(ProgressStatus::Done),
        )
        .child(
            InlineProgress::new("progress-failed", "Import failed").status(ProgressStatus::Failed),
        );
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(caption(
            &theme,
            &format!(
                "Split panels: drag a divider, or Tab to it and use the arrow keys. First pane {}%",
                crate::ui::progress::percent(demo.split.read(cx).fraction())
            ),
        ))
        .child(live)
        .child(caption(&theme, "The divider in each state"))
        .child(div().flex().gap_3().children(dividers))
        .child(caption(&theme, "Inline progress"))
        .child(progress)
        .into_any_element()
}
