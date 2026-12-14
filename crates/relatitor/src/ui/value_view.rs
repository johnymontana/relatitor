//! Typed values: one renderer that draws a Cypher value by its type, for table
//! cells, inspector rows and lenses (issue #26, ADR-0020, story L1).
//!
//! ```ignore
//! // A table cell.
//! ValueView::new(("cell", row), value.clone())
//! // An inspector row, whose owner keeps whether it is open.
//! ValueView::new("born", value.clone())
//!     .variant(Variant::Expanded)
//!     .expanded(self.open.contains("born"))
//!     .on_toggle(move |_, cx| toggle("born", cx))
//! ```
//!
//! Two variants. [`Variant::Compact`] is one line, for a table cell: text is
//! cut to [`COMPACT_CHARS`] characters before it is laid out, so a 10,000
//! character string costs no more than a short one. [`Variant::Expanded`] is
//! for the inspector: text wraps and folds after [`EXPANDED_LINES`] lines with
//! a Show all button, collections list their items, nodes list their
//! properties, and a geographic point draws a locator on a world outline.
//!
//! The words come from the core (`relatitor_core::result::display`): dates on
//! their own clock, except a zoned date-time, which reads on the device's clock
//! when the app knows it ([`crate::device_zone`], issue #278), all with the
//! exact stored ISO 8601 value on hover, durations in words,
//! numbers that copy back exactly. Numbers, durations, ids and bytes are set in
//! Fira Code and line up at the end of a column.
//!
//! Vectors: a `VECTOR` value, and a `LIST` of at least eight floats, are drawn
//! as pictures (issue #32, ADR-0019): a stripe in a table cell; the type line,
//! health badges, stripe and Copy in the inspector; and the quilt when the
//! stripe is clicked. See [`vector`].
//!
//! Links: text that is a whole `http` or `https` address is drawn as a link.
//! Nothing is fetched (ADR-0029). A link opens in the system browser only on
//! a click or Enter, and the first time in a run the app asks first
//! ([`request_open`]).
//!
//! The view is controlled: it keeps no state. The owner passes whether it is
//! expanded and a handler for the Show all and disclosure buttons, as with
//! [`super::popover::Popover`].

mod locator;
pub mod vector;

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, Global, PromptLevel, SharedString, Stateful, Window, div,
    prelude::*, px,
};
use relatitor_core::result::{
    self as result, Align, Folded, LinkKind, Map, Node, Path, Point, Relationship, Tz, Value,
};
use relatitor_core::vectors::VectorData;

use crate::device_zone;
use crate::icons::{Icon, icon};
use crate::theme::{ActiveTheme, Theme};
use crate::typography::{BODY, MONO, SMALL};

use super::button::Button;
use super::interaction::focus_ring;
use super::key_value::KEY_WIDTH;
use super::tooltip::Tooltip;

pub use locator::{LOCATOR_SIZE, THUMBNAIL_SIZE, locator};
pub use vector::vector_view;

/// How much room a value has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Variant {
    /// One line, for a table cell.
    Compact,
    /// Several lines, for an inspector row.
    Expanded,
}

/// The most characters a compact cell lays out.
pub const COMPACT_CHARS: usize = 120;
/// The lines an expanded string shows before Show all.
pub const EXPANDED_LINES: usize = 4;
/// Roughly four wrapped lines at the default inspector width. A paragraph
/// without explicit line breaks should still fold.
pub const EXPANDED_CHARS: usize = 160;
/// The most characters Show all lays out. Longer text is cut, with a note.
pub const SHOW_ALL_CHARS: usize = 20_000;
/// The most items or properties an expanded collection lists.
pub const MAX_ITEMS: usize = 100;

pub(crate) type ToggleHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// A value drawn by its type. See the module documentation.
#[derive(IntoElement)]
pub struct ValueView {
    id: ElementId,
    value: Rc<Value>,
    variant: Variant,
    expanded: bool,
    on_toggle: Option<ToggleHandler>,
}

impl ValueView {
    pub fn new(id: impl Into<ElementId>, value: impl Into<Rc<Value>>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            variant: Variant::Compact,
            expanded: false,
            on_toggle: None,
        }
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    /// Whether the folded part is shown: all of a long string, the items of a
    /// list or map. Only the expanded variant uses it.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Called by the Show all and disclosure buttons. Without it the value
    /// shows how much is hidden but offers no button.
    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

/// The part of a string a view lays out. Pure, so the cost of a long string
/// can be checked without drawing it.
pub fn fold_for(text: &str, variant: Variant, expanded: bool) -> Folded<'_> {
    match (variant, expanded) {
        (Variant::Compact, _) => result::fold_text(text, 1, COMPACT_CHARS),
        (Variant::Expanded, false) => result::fold_text(text, EXPANDED_LINES, EXPANDED_CHARS),
        (Variant::Expanded, true) => result::fold_text(text, usize::MAX, SHOW_ALL_CHARS),
    }
}

impl RenderOnce for ValueView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let root = div().id(self.id.clone()).min_w_0();
        let root = match self.variant {
            Variant::Compact => compact_root(root, &self.value),
            Variant::Expanded => root.flex().flex_col().gap(px(2.)),
        };
        draw(root, &self, &theme, device_zone::zone(cx))
    }
}

/// A one-line box: no wrapping, cut with an ellipsis, numbers at the end.
fn compact_root(root: Stateful<Div>, value: &Value) -> Stateful<Div> {
    let root = root
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.))
        .overflow_hidden()
        .whitespace_nowrap();
    match result::align(value) {
        Align::End => root.justify_end(),
        Align::Start => root,
    }
}

/// Text that is cut with an ellipsis when it does not fit.
fn cut(element: Div) -> Div {
    element.min_w_0().overflow_hidden().text_ellipsis()
}

fn mono(theme: &Theme, text: impl Into<SharedString>) -> Div {
    MONO.apply(div()).text_color(theme.text).child(text.into())
}

fn muted(theme: &Theme, text: impl Into<SharedString>) -> Div {
    SMALL
        .apply(div())
        .flex_none()
        .text_color(theme.muted)
        .child(text.into())
}

fn body(theme: &Theme, text: impl Into<SharedString>) -> Div {
    BODY.apply(div()).text_color(theme.text).child(text.into())
}

fn draw(root: Stateful<Div>, view: &ValueView, theme: &Theme, zone: Option<Tz>) -> AnyElement {
    let compact = view.variant == Variant::Compact;
    match view.value.as_ref() {
        Value::Null => root
            .child(MONO.apply(div()).text_color(theme.muted).child("null"))
            .into_any_element(),
        Value::Boolean(b) => root
            .child(mono(theme, if *b { "true" } else { "false" }))
            .into_any_element(),
        Value::Integer(i) => root
            .child(cut(mono(theme, result::format_integer(*i))))
            .into_any_element(),
        Value::Float(f) => root
            .child(cut(mono(theme, result::format_float(*f))))
            .into_any_element(),
        Value::String(text) => string_view(root, text, view, theme),
        Value::Bytes(bytes) => root
            .child(cut(mono(theme, result::bytes_summary(bytes))))
            .into_any_element(),
        Value::Uuid(uuid) => root
            .child(cut(mono(theme, uuid.to_string())))
            .into_any_element(),
        Value::Date(_)
        | Value::Time(_)
        | Value::LocalTime(_)
        | Value::LocalDateTime(_)
        | Value::DateTime(_) => match temporal_texts(&view.value, zone) {
            Some((readable, exact)) => temporal(root, readable, exact, compact, theme),
            None => root.into_any_element(),
        },
        Value::Duration(d) => {
            let exact = d.to_string();
            let words = cut(mono(theme, result::duration_in_words(d)));
            let root = root
                .tooltip(Tooltip::text(exact.clone(), None))
                .child(words);
            if compact {
                root.into_any_element()
            } else {
                root.child(muted(theme, exact).font_family(MONO.face.family()))
                    .into_any_element()
            }
        }
        Value::Point(p) => point_view(root, p, compact, theme),
        Value::Vector(v) => root
            .child(vector_view(VectorData::from_vector(v), view.variant, theme))
            .into_any_element(),
        Value::List(_) => match VectorData::from_value(&view.value) {
            Some(data) => root
                .child(vector_view(data, view.variant, theme))
                .into_any_element(),
            None => collection_view(root, view, theme),
        },
        Value::Map(_) => collection_view(root, view, theme),
        Value::Node(node) => graph_view(
            root,
            result::node_caption(node),
            Some(&node.properties),
            None,
            view,
            theme,
        ),
        Value::Relationship(rel) => graph_view(
            root,
            result::relationship_caption(rel),
            Some(&rel.properties),
            Some(relationship_ends(rel)),
            view,
            theme,
        ),
        Value::Path(path) => path_view(root, path, view, theme),
    }
}

/// The readable text and the exact ISO 8601 text of a date or time, or `None`
/// for any other value. A zoned date-time reads on `zone`'s clock when there
/// is one (issue #278); its exact text is always the stored value. Local
/// date-times, dates and times read as stored.
pub(crate) fn temporal_texts(value: &Value, zone: Option<Tz>) -> Option<(String, String)> {
    Some(match value {
        Value::Date(d) => (result::readable_date(d), d.to_string()),
        Value::Time(t) => (result::readable_time(t), t.to_string()),
        Value::LocalTime(t) => (result::readable_local_time(t), t.to_string()),
        Value::LocalDateTime(dt) => (result::readable_local_datetime(dt), dt.to_string()),
        Value::DateTime(dt) => (result::readable_datetime_in(dt, zone), dt.to_string()),
        _ => return None,
    })
}

/// A date or time: the readable form, and the exact ISO 8601 value on hover
/// and, in the expanded variant, under it.
fn temporal(
    root: Stateful<Div>,
    readable: String,
    exact: String,
    compact: bool,
    theme: &Theme,
) -> AnyElement {
    let root = root
        .tooltip(Tooltip::text(exact.clone(), None))
        .child(cut(body(theme, readable)));
    if compact {
        root.into_any_element()
    } else {
        root.child(muted(theme, exact).font_family(MONO.face.family()))
            .into_any_element()
    }
}

fn string_view(root: Stateful<Div>, text: &str, view: &ValueView, theme: &Theme) -> AnyElement {
    let folded = fold_for(text, view.variant, view.expanded);
    // Only the visible part is laid out. Links still open the whole URL.
    let link = result::as_link(text);
    let content = if let Some(link) = link {
        link_view(link.url, link.kind, folded, view.variant, theme)
    } else {
        let text = body(theme, folded.shown.to_owned());
        match view.variant {
            Variant::Compact => cut(text),
            Variant::Expanded => text,
        }
        .into_any_element()
    };
    let root = root.child(content);
    match view.variant {
        Variant::Compact => root
            .when(link.is_none() && folded.is_folded(), |this| {
                this.child(muted(theme, folded.hidden_note()))
            })
            .into_any_element(),
        Variant::Expanded => {
            let toggle = view.on_toggle.clone();
            let button = match (view.expanded, folded.is_folded() || view.expanded) {
                (false, true) => Some(("show-all", format!("Show all · {}", folded.hidden_note()))),
                (true, true) => Some(("show-less", "Show less".to_owned())),
                _ => None,
            };
            root.when(view.expanded && folded.is_folded(), |this| {
                this.child(muted(
                    theme,
                    format!(
                        "{} more characters not shown",
                        folded.hidden_note().trim_start_matches('+')
                    ),
                ))
            })
            .when_some(button, |this, (id, label)| match toggle {
                Some(toggle) => this.child(div().flex().child(
                    div().debug_selector(|| format!("value-{id}")).child(
                        Button::new(id, label).on_click(move |_, window, cx| toggle(window, cx)),
                    ),
                )),
                None if !view.expanded => this.child(muted(theme, folded.hidden_note())),
                None => this,
            })
            .into_any_element()
        }
    }
}

/// A web or image address: accent text with an icon, underlined on hover. A
/// click or Enter asks [`request_open`]; nothing opens without one.
fn link_view(
    url: &str,
    kind: LinkKind,
    folded: Folded<'_>,
    variant: Variant,
    theme: &Theme,
) -> AnyElement {
    let shown = if folded.is_folded() {
        format!("{}…", folded.shown)
    } else {
        folded.shown.to_owned()
    };
    let target = SharedString::from(url.to_owned());
    let (glyph, hint) = match kind {
        LinkKind::Web => (Icon::Link, "Open in your browser"),
        LinkKind::Image => (Icon::Image, "Image link, not loaded · open in your browser"),
    };
    let ring = focus_ring(theme);
    let element = BODY
        .apply(div().id("link"))
        .debug_selector(|| "value-link".into())
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w_0()
        .rounded(px(3.))
        .text_color(theme.accent)
        .cursor_pointer()
        .tab_index(0)
        .hover(|style| style.underline())
        .focus_visible(move |style| style.shadow(ring))
        .tooltip(Tooltip::text(hint, None))
        .on_click(move |_, window, cx| request_open(target.clone(), window, cx))
        .child(icon(glyph).size(px(13.)));
    match variant {
        Variant::Compact => element.child(cut(div().child(shown))).into_any_element(),
        Variant::Expanded => element
            .items_start()
            .child(div().min_w_0().child(shown))
            .into_any_element(),
    }
}

/// Opens links. The app uses the system browser; tests put a recorder here.
pub struct LinkOpener(pub OpenUrl);

/// A function that opens an address.
pub type OpenUrl = Rc<dyn Fn(&str, &mut App)>;

impl Global for LinkOpener {}

/// Whether the person has said yes to opening links in this run. Not saved: a
/// new run asks again.
#[derive(Default)]
struct LinkConsent {
    allowed: bool,
}

impl Global for LinkConsent {}

/// The question asked before the first link of a run opens.
pub const OPEN_LINK_QUESTION: &str = "Open this link in your browser?";

/// Opens `url` in the system browser after the person's click. The first time
/// in a run it asks first, with the address shown; Open allows links for the
/// rest of the run, Cancel opens nothing. Text that is not an `http` or
/// `https` address is never opened.
pub fn request_open(url: SharedString, window: &mut Window, cx: &mut App) {
    if result::as_link(&url).is_none() {
        return;
    }
    if cx.try_global::<LinkConsent>().is_some_and(|c| c.allowed) {
        open(&url, cx);
        return;
    }
    let answer = window.prompt(
        PromptLevel::Info,
        OPEN_LINK_QUESTION,
        Some(&url),
        &["Open", "Cancel"],
        cx,
    );
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) {
            cx.update(|cx| {
                cx.set_global(LinkConsent { allowed: true });
                open(&url, cx);
            });
        }
    })
    .detach();
}

fn open(url: &str, cx: &mut App) {
    match cx.try_global::<LinkOpener>() {
        Some(opener) => {
            let opener = opener.0.clone();
            opener(url, cx);
        }
        None => cx.open_url(url),
    }
}

fn point_view(root: Stateful<Div>, p: &Point, compact: bool, theme: &Theme) -> AnyElement {
    let text = result::point_text(p);
    if compact {
        root.when(p.is_geographic(), |this| {
            this.child(locator(p, THUMBNAIL_SIZE, theme))
        })
        .child(cut(mono(theme, text)))
        .into_any_element()
    } else {
        root.child(mono(theme, text))
            .when(p.is_geographic(), |this| {
                this.child(locator(p, LOCATOR_SIZE, theme))
            })
            .into_any_element()
    }
}

/// The disclosure button of a collection, or a plain chevron without a handler.
fn disclosure(view: &ValueView, label: &str) -> AnyElement {
    let (glyph, word) = if view.expanded {
        (Icon::ChevronDown, "Hide")
    } else {
        (Icon::ChevronRight, "Show")
    };
    match view.on_toggle.clone() {
        Some(toggle) => Button::icon_only("toggle", glyph, format!("{word} {label}"))
            .on_click(move |_, window, cx| toggle(window, cx))
            .into_any_element(),
        None => icon(glyph).size(px(13.)).into_any_element(),
    }
}

fn collection_view(root: Stateful<Div>, view: &ValueView, theme: &Theme) -> AnyElement {
    let summary = result::collection_summary(&view.value).unwrap_or_default();
    if view.variant == Variant::Compact {
        return root
            .text_color(theme.muted)
            .child(icon(Icon::ChevronRight).size(px(13.)))
            .child(cut(body(theme, summary).text_color(theme.muted)))
            .into_any_element();
    }
    let label = match view.value.as_ref() {
        Value::Map(_) => "keys",
        _ => "items",
    };
    let header = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_color(theme.muted)
        .child(disclosure(view, label))
        .child(body(theme, summary).text_color(theme.muted));
    let root = root.child(header);
    if !view.expanded {
        return root.into_any_element();
    }
    let rows: Vec<(String, Value)> = match view.value.as_ref() {
        Value::List(items) => items
            .iter()
            .take(MAX_ITEMS)
            .enumerate()
            .map(|(i, item)| (i.to_string(), item.clone()))
            .collect(),
        Value::Map(map) => map
            .iter()
            .take(MAX_ITEMS)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        _ => Vec::new(),
    };
    let total = match view.value.as_ref() {
        Value::List(items) => items.len(),
        Value::Map(map) => map.len(),
        _ => 0,
    };
    root.child(entry_rows(rows, total, theme))
        .into_any_element()
}

/// Key and value rows, each value compact, capped at [`MAX_ITEMS`] with a line
/// for the rest. Nested collections stay collapsed.
fn entry_rows(rows: Vec<(String, Value)>, total: usize, theme: &Theme) -> Div {
    let hidden = total.saturating_sub(rows.len());
    div()
        .flex()
        .flex_col()
        .pl(px(4.))
        .border_l_1()
        .border_color(theme.line)
        .children(rows.into_iter().enumerate().map(|(i, (key, value))| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .pl(px(6.))
                .child(
                    cut(SMALL.apply(div()))
                        .font_family(MONO.face.family())
                        .w(px(KEY_WIDTH * 0.75))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_color(theme.muted)
                        .child(key),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(ValueView::new(ElementId::named_usize("entry", i), value)),
                )
        }))
        .when(hidden > 0, |this| {
            this.child(
                muted(theme, format!("+{} more", result::group_thousands(hidden))).pl(px(6.)),
            )
        })
}

fn relationship_ends(rel: &Relationship) -> String {
    format!("#{} → #{}", rel.start, rel.end)
}

/// A node or relationship: its caption in one line; expanded, its properties.
fn graph_view(
    root: Stateful<Div>,
    caption: String,
    properties: Option<&Map>,
    ends: Option<String>,
    view: &ValueView,
    theme: &Theme,
) -> AnyElement {
    if view.variant == Variant::Compact {
        return root.child(cut(body(theme, caption))).into_any_element();
    }
    let rows: Vec<(String, Value)> = properties
        .into_iter()
        .flatten()
        .take(MAX_ITEMS)
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let total = properties.map_or(0, |p| p.len());
    root.child(body(theme, caption))
        .when_some(ends, |this, ends| {
            this.child(muted(theme, ends).font_family(MONO.face.family()))
        })
        .when(total > 0, |this| this.child(entry_rows(rows, total, theme)))
        .into_any_element()
}

fn path_view(root: Stateful<Div>, path: &Path, view: &ValueView, theme: &Theme) -> AnyElement {
    let summary = result::path_caption(path);
    if view.variant == Variant::Compact {
        return root.child(cut(body(theme, summary))).into_any_element();
    }
    let mut steps: Vec<String> = Vec::new();
    for (i, node) in path.nodes.iter().enumerate() {
        steps.push(result::node_caption(node));
        if let Some(rel) = path.relationships.get(i) {
            steps.push(format!("  {}", result::relationship_caption(rel)));
        }
    }
    let total = steps.len();
    let hidden = total.saturating_sub(MAX_ITEMS);
    root.child(body(theme, summary))
        .child(
            div()
                .flex()
                .flex_col()
                .pl(px(10.))
                .border_l_1()
                .border_color(theme.line)
                .children(
                    steps
                        .into_iter()
                        .take(MAX_ITEMS)
                        .map(|step| cut(body(theme, step)).whitespace_nowrap()),
                )
                .when(hidden > 0, |this| {
                    this.child(muted(
                        theme,
                        format!("+{} more", result::group_thousands(hidden)),
                    ))
                }),
        )
        .into_any_element()
}

/// One value of every type, with a name, for the gallery and the tests.
pub fn samples() -> Vec<(&'static str, Value)> {
    use relatitor_core::result::{
        Date, DateTime, Duration, LocalDateTime, LocalTime, Time, Uuid, Vector,
    };
    let time = |hour, minute, second, nanosecond| LocalTime {
        hour,
        minute,
        second,
        nanosecond,
    };
    let date = Date {
        year: 2026,
        month: 12,
        day: 11,
    };
    let mut ada = Map::new();
    ada.insert("name".into(), Value::String("Ada Lovelace".into()));
    ada.insert(
        "born".into(),
        Value::Date(Date {
            year: 1815,
            month: 12,
            day: 10,
        }),
    );
    ada.insert("papers".into(), Value::Integer(3));
    let ada = Node {
        id: 1,
        labels: vec!["Person".into()],
        properties: ada,
    };
    let mut lisbon_props = Map::new();
    lisbon_props.insert("name".into(), Value::String("Lisbon".into()));
    let lisbon_point = Point {
        srid: Point::SRID_WGS84,
        x: -9.1393,
        y: 38.7223,
        z: None,
    };
    lisbon_props.insert("location".into(), Value::Point(lisbon_point));
    let lisbon = Node {
        id: 2,
        labels: vec!["City".into(), "Capital".into()],
        properties: lisbon_props,
    };
    let mut since = Map::new();
    since.insert("since".into(), Value::Integer(1833));
    let lived = Relationship {
        id: 10,
        start: 1,
        end: 2,
        rel_type: "VISITED".into(),
        properties: since,
    };
    let mut map = Map::new();
    map.insert("city".into(), Value::String("Tokyo".into()));
    map.insert("population".into(), Value::Integer(13_960_000));
    map.insert(
        "tags".into(),
        Value::List(vec![Value::String("capital".into())]),
    );
    let long: String = "All work and no play makes a long property. "
        .repeat(250)
        .chars()
        .take(10_000)
        .collect();
    vec![
        ("NULL", Value::Null),
        ("BOOLEAN", Value::Boolean(true)),
        ("INTEGER", Value::Integer(9_007_199_254_740_993)),
        ("FLOAT", Value::Float(0.1 + 0.2)),
        ("FLOAT, huge", Value::Float(1e300)),
        ("FLOAT, NaN", Value::Float(f64::NAN)),
        ("STRING", Value::String("Ada Lovelace".into())),
        ("STRING, 10,000 characters", Value::String(long)),
        (
            "STRING, several lines",
            Value::String(
                "First line of a note\nsecond line\nthird line\nfourth line\nfifth line\nsixth"
                    .into(),
            ),
        ),
        (
            "STRING, web link",
            Value::String("https://relatedb.ai".into()),
        ),
        (
            "STRING, image link",
            Value::String("https://example.org/images/lisbon.jpg".into()),
        ),
        (
            "STRING, not a link",
            Value::String("javascript:alert(1)".into()),
        ),
        (
            "BYTES",
            Value::Bytes(vec![0, 1, 0xab, 0xff, 7, 8, 9, 10, 11]),
        ),
        (
            "LIST",
            Value::List((1..=12).map(|i| Value::Integer(i * i)).collect()),
        ),
        ("MAP", Value::Map(map)),
        ("NODE", Value::Node(ada.clone())),
        ("RELATIONSHIP", Value::Relationship(lived.clone())),
        (
            "PATH",
            Value::Path(Path {
                nodes: vec![ada, lisbon],
                relationships: vec![lived],
            }),
        ),
        ("POINT, wgs-84", Value::Point(lisbon_point)),
        (
            "POINT, wgs-84-3d",
            Value::Point(Point {
                srid: Point::SRID_WGS84_3D,
                x: 139.6917,
                y: 35.6895,
                z: Some(40.),
            }),
        ),
        (
            "POINT, cartesian",
            Value::Point(Point {
                srid: Point::SRID_CARTESIAN,
                x: 3.,
                y: 4.5,
                z: None,
            }),
        ),
        ("DATE", Value::Date(date)),
        (
            "TIME",
            Value::Time(Time {
                time: time(14, 3, 5, 0),
                offset_seconds: 3600,
            }),
        ),
        ("LOCAL_TIME", Value::LocalTime(time(9, 30, 0, 0))),
        (
            "LOCAL_DATETIME",
            Value::LocalDateTime(LocalDateTime {
                date,
                time: time(14, 3, 0, 0),
            }),
        ),
        (
            "DATETIME",
            Value::DateTime(DateTime {
                date,
                time: time(14, 3, 0, 0),
                offset_seconds: 0,
                zone: Some("Europe/Lisbon".into()),
            }),
        ),
        (
            "DURATION",
            Value::Duration(Duration::from_nanos(
                14,
                3,
                (4 * 3600 + 5 * 60 + 6) * 1_000_000_000 + 500_000_000,
            )),
        ),
        (
            "VECTOR",
            Value::Vector(Vector::float32(&[
                0.12, -0.5, 0.33, 0.9, -0.07, 0.0, 0.41, -0.2,
            ])),
        ),
        (
            "LIST of 8 floats, a vector",
            Value::List(
                [0.3, -0.1, 0.0, 0.52, -0.44, 0.08, 0.61, -0.25]
                    .into_iter()
                    .map(Value::Float)
                    .collect(),
            ),
        ),
        (
            "UUID",
            Value::Uuid(Uuid(0x123e4567_e89b_12d3_a456_426614174000)),
        ),
    ]
}

#[cfg(test)]
mod tests;
