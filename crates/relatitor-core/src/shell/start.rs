//! The words of the debug start variable, `RELATITOR_SHELL_START` (issue #244),
//! parsed with no UI.
//!
//! The app's debug builds read the variable once at start and run its words in
//! order, so a screen can be put into a state and checked by eye without a
//! pointer or a keyboard. This module only reads the text: what each word does
//! is the app's (`crates/relatitor/src/shell/start.rs`).
//!
//! Grammar. Words are separated by `,` and trimmed; keywords are matched in any
//! case, and the values after them (paths, labels, names, statements) are kept
//! as written. A statement word (`run:`, `explain:`, `profile:`) takes
//! everything up to the next `;` that is outside quotes (`'…'`, `"…"` and
//! `` `…` ``, with backslash escapes inside them), or to the end of the text,
//! so a statement may hold commas; a `,` right after that `;` is skipped. The
//! statement is kept verbatim, never changed or joined with other Cypher.
//! `open:` takes the rest of its word as the path, so a path with a comma
//! cannot be opened this way. An unknown word, or a word with a bad value, is
//! returned as a [`StartError`] and not run.

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use super::DatabaseTab;
use crate::explore::calendar::PickMode;
use crate::explore::frame::{lens_from_word, lens_word};
use crate::explore::time::TimeGrain;
use crate::query::{ParamKind, RunKind};
use crate::result::Date;
use crate::serve::{ServeMode, Surface};
use crate::settings::{Lens, ThemeChoice};

/// The longest `wait:` a start word may ask for.
pub const MAX_START_WAIT: Duration = Duration::from_secs(60);

/// One word of the start variable.
#[derive(Debug, Clone, PartialEq)]
pub enum StartWord {
    /// A database tab, by its title: `overview`, `query`, `schema` and so on.
    Tab(DatabaseTab),
    /// `fleet`: fleet home.
    Fleet,
    /// `settings`: the settings page.
    Settings,
    /// `ask-panel`: opens or closes the Ask panel.
    AskPanel,
    /// `palette`: a few seconds later, checks that the palette's keys open it
    /// while the graph page has the keyboard.
    PaletteCheck,
    /// `open-palette`: opens the command palette.
    OpenPalette,
    /// `search:<text>`: opens the command palette with the text, waits for
    /// its Nodes search to end (issue #53) and prints what it found.
    Search(String),
    /// `open:<path>`: opens the store at the path, read-only, and shows it.
    Open(PathBuf),
    /// `sample`: puts the sample graph into the Query tab of the database
    /// showing.
    Sample,
    /// `run:`, `explain:` or `profile:` and a statement, up to `;`: loads the
    /// statement into the Query editor and runs it as Run, Explain or Profile
    /// would.
    Run { kind: RunKind, statement: String },
    /// `view:graph`, `view:table`, `view:plan` or `view:raw`: the result view.
    View(StartView),
    /// `select:node:<n>`, `select:rel:<n>`, `select:label:<Label>` or
    /// `select:type:<TYPE>`: what the inspector shows.
    Select(StartSelect),
    /// `select-many:<n>`: selects the first n nodes of the graph of the
    /// tab showing, as a box selection does (issue #434).
    SelectMany(usize),
    /// `style`: opens the graph's style panel.
    Style,
    /// `colour-by:<Label>:<property>`: colours a label of the database showing
    /// by a property, as the style panel does. The preferences are saved.
    ColourBy { label: String, property: String },
    /// `schema-profile:<Label>:<property>`: shows the Schema tab of the
    /// database showing and profiles that property of the label, as its
    /// Profile button does, then waits for the profile to end (issue #294).
    SchemaProfile { label: String, property: String },
    /// `expand`: expands the node selected on the graph.
    Expand,
    /// `hide:<Label>`: hides a label's nodes on the graph.
    Hide(String),
    /// `layout:force`, `layout:hierarchy` or `layout:rerun`: lays the Query
    /// graph out as the Force and Hierarchy buttons and Re-run layout do
    /// (issue #314).
    Layout(StartLayout),
    /// `zoom:<scale>`: sets the zoom of the graph surface of the database
    /// showing, as a wheel zoom would; 1 is NVL's natural size (issue #165).
    Zoom(f64),
    /// `viewport`: prints the zoom and pan the graph page of the database
    /// showing last reported for the tab whose graph it holds (issue #165).
    Viewport,
    /// `pin`: pins the result showing.
    Pin,
    /// `save:<name>`: saves the editor's statement under the name.
    SaveQuery(String),
    /// `save-field`: opens the Save name field of the database showing, with
    /// its Keep parameter values switch (issue #273). Nothing is saved.
    SaveField,
    /// `library-copy:<name>`: copies the saved query of the database showing
    /// named `<name>` into the library of saved queries (issue #54).
    LibraryCopy(String),
    /// `library-run:<name>`: runs library query `<name>` on the database
    /// showing as its Run button does, checked with `EXPLAIN` first, and
    /// waits for the check (issue #54).
    LibraryRun(String),
    /// `row-menu:saved:<n>` or `row-menu:library:<n>`: opens the More menu
    /// of saved row or library row `<n>` in the Query sidebar of the
    /// database showing, as its More button does (issue #385). Nothing in it
    /// runs.
    RowMenu { library: bool, index: usize },
    /// `popover:namespace`, `popover:timeout`, `popover:safe-mode` or
    /// `popover:rows`: opens a Query toolbar popover.
    Popover(StartPopover),
    /// `safe-mode:on` or `safe-mode:off`: safe mode for the Query tab of the
    /// database showing, as its Safe mode popover sets it.
    SafeMode(bool),
    /// `about`: Settings, at the About section.
    About,
    /// `shortcuts`: Settings, at the keyboard shortcuts.
    Shortcuts,
    /// `live`: follows the writer, for a directory store.
    Live,
    /// `compose-demo`: composes three temporary stores and opens the result.
    ComposeDemo,
    /// `database-menu`: opens the menu of open databases on the header.
    DatabaseMenu,
    /// `theme:dark`, `theme:light` or `theme:auto`: changes the theme for this
    /// run only; nothing is saved.
    Theme(ThemeChoice),
    /// `wait:<seconds>`: waits, up to [`MAX_START_WAIT`]; decimals allowed.
    Wait(Duration),
    /// `scroll:<panel>`: scrolls the tab showing until that panel is in view
    /// (issue #392). The panel names are the app's; the parser only rejects
    /// an empty one, and keeps the name in lower case.
    Scroll(String),
    /// `backup:<path>`: shows the Operate tab of the database showing and
    /// backs it up to the path, as its Back up button does, then waits for the
    /// copy to end (issue #56). The rest of the word is the path.
    Backup(PathBuf),
    /// `serve:<bolt|http|mcp>:<port>`: turns that surface of the Serve panel of
    /// the database showing on, with that port (issue #332).
    ServePort { surface: Surface, port: u16 },
    /// `serve-start` or `serve-start:read-write`: starts serving the database
    /// showing as its Start button does, read-only unless the word says
    /// otherwise, then waits until it answers or fails. The word stands in for
    /// the read-write confirmation.
    ServeStart(ServeMode),
    /// `serve-stop`: stops serving the database showing, and waits.
    ServeStop,
    /// `similar`: Find similar for the node the inspector shows, with the
    /// first vector index and the default count, as its button does, then
    /// waits for the search to end (issue #52).
    Similar,
    /// `lens:graph`, `lens:table`, `lens:map`, `lens:time`, `lens:vectors` or
    /// `lens:reader`: shows the Explore tab of the database showing on that
    /// lens, as its tab does, once the data is checked (issue #42).
    Lens(Lens),
    /// `lens-select:<n>`: selects the n-th node, from 0, of the Explore Graph
    /// or Table lens showing, once it has read, as a click on it does
    /// (issue #337).
    LensSelect(usize),
    /// `filter-label:<Label>`: the Explore filter takes that label, as its
    /// label pill does.
    FilterLabel(String),
    /// `filter-text:<property>:<text>`: the Explore filter keeps the nodes
    /// whose property contains the text, for checking its chips.
    FilterText { property: String, text: String },
    /// `time-property:<Label>.<property>`: the Time lens shows that date
    /// property, as its picker does (issue #43).
    TimeProperty(String),
    /// `time-year:<yyyy>`: the Time lens shows that year.
    TimeYear(i32),
    /// `time-grain:<day|week|month|year>`: the Time lens groups by that grain.
    TimeGrain(TimeGrain),
    /// `time-select:<yyyy-mm-dd>` or `time-select:<yyyy-mm-dd>:<yyyy-mm-dd>`:
    /// selects that day, or the days from the first to the second, in the
    /// Time lens, as a click or a drag does.
    TimeSelect { from: Date, to: Date },
    /// `show-cypher`: opens Explore's Show Cypher.
    ShowCypher,
    /// `map-property:<Label>.<property>`: the Map lens shows that label's
    /// point property, as its picker does, and waits for the places
    /// (issue #49).
    MapProperty { label: String, property: String },
    /// `map-select:<n>`: selects the node of the n-th place of the Map lens,
    /// heaviest first from 0, as a click on its dot does, once the places are
    /// read.
    MapSelect(usize),
    /// `inspector-open-query`: Open in Query for the node or relationship the
    /// inspector shows, as its button does, and runs nothing (issue #243).
    InspectorOpenQuery,
    /// `search-hit:<n>`: chooses the n-th node hit, from 0, of the palette's
    /// last search, as Enter does, and waits until it shows on the Explore
    /// tab's Graph lens (issue #420).
    SearchHit(usize),
    /// `time-gap`: once the Time lens has read its months, presses the gaps
    /// callout's Show, and prints the callout's words or that there is no
    /// gap (issue #45).
    TimeGap,
    /// `date-picker`: opens the date popover of the Explore filter bar
    /// (issue #44).
    DatePicker,
    /// `date-pick:<day|week|month|range>:<yyyy-mm-dd>[:<yyyy-mm-dd>]`: chooses
    /// in the date picker as the keyboard does, in that mode, on the first
    /// day (Range: from the first day to the second, or to the first when
    /// there is no second), and sets the shared date filter.
    DatePick {
        mode: PickMode,
        from: Date,
        to: Date,
    },
    /// `map-tool:<select|box|circle>`: what a press-drag on the Map lens
    /// does, as its tool buttons set it (issue #50).
    MapTool(StartMapTool),
    /// `map-box:<west>:<south>:<east>:<north>`: a search box on the Map lens,
    /// through the same path as a finished drag; west east of east crosses
    /// the antimeridian (issue #50).
    MapBox {
        west: f64,
        south: f64,
        east: f64,
        north: f64,
    },
    /// `map-circle:<lon>:<lat>:<metres>`: a search circle on the Map lens,
    /// through the same path as a finished drag (issue #50).
    MapCircle {
        longitude: f64,
        latitude: f64,
        metres: f64,
    },
    /// `map-clear-area`: removes the shared filter's area, as Clear area does.
    MapClearArea,
    /// `map-lines:<n>`: the Map lens draws lines for the n-th path its Lines
    /// picker lists, from 0, and waits for the pairs (issue #51).
    MapLines(usize),
    /// `param:<name>:<kind>:<text>`: puts a row with that name, kind (a kind's
    /// title, any case) and text into the Query tab's Params panel and opens
    /// it, replacing a row of that name; the text is the rest of the word, so
    /// it may hold `:` but not `,` (issue #351).
    Param {
        name: String,
        kind: ParamKind,
        text: String,
    },
    /// `explore-add`: opens the Explore filter bar's Add popover on its menu
    /// (issue #396).
    ExploreAddMenu,
    /// `explore-add:text:<property>:<text>` or
    /// `explore-add:equals:<property>:<value>`: adds a text or an equals
    /// condition through the Add control, as its Add button does; the value
    /// is read as the property's kind (issue #396).
    ExploreAdd {
        equals: bool,
        property: String,
        value: String,
    },
}

/// A Map lens tool a start word picks (issue #50).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartMapTool {
    Select,
    Box,
    Circle,
}

impl StartMapTool {
    /// The tool's word: `select`, `box` or `circle`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Box => "box",
            Self::Circle => "circle",
        }
    }
}

/// A result view a start word shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartView {
    Graph,
    Table,
    Plan,
    Raw,
}

/// What a `layout:` word does to the Query graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartLayout {
    /// The force-directed layout.
    Force,
    /// The hierarchical layout.
    Hierarchy,
    /// Lets every node go and lays the graph out again.
    Rerun,
}

/// What a `select:` word selects. Indexes count from 0 in the Query graph's
/// own order: no Cypher is run to find them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartSelect {
    Node(usize),
    Relationship(usize),
    Label(String),
    Type(String),
}

/// A Query toolbar popover a start word opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartPopover {
    Namespace,
    Timeout,
    SafeMode,
    RowLimit,
}

/// A word that could not be read, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartError {
    pub word: String,
    pub reason: String,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`: {}", self.word, self.reason)
    }
}

/// Reads the start variable's text into its words, in order, and the words it
/// could not read. See the module documentation for the grammar.
pub fn parse_start(text: &str) -> (Vec<StartWord>, Vec<StartError>) {
    let mut words = Vec::new();
    let mut errors = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some((kind, after)) = statement_prefix(rest) {
            let end = statement_end(after);
            let statement = after[..end].trim();
            let raw = &rest[..rest.len() - after.len() + end];
            if statement.is_empty() {
                errors.push(error(raw, "the statement is empty"));
            } else {
                words.push(StartWord::Run {
                    kind,
                    statement: statement.to_owned(),
                });
            }
            rest = &after[end..];
            if let Some(next) = rest.strip_prefix(';') {
                rest = next.trim_start();
                rest = rest.strip_prefix(',').unwrap_or(rest);
            }
            continue;
        }
        let (word, next) = match rest.find(',') {
            Some(at) => (&rest[..at], &rest[at + 1..]),
            None => (rest, ""),
        };
        rest = next;
        let word = word.trim();
        if word.is_empty() {
            continue;
        }
        match parse_word(word) {
            Ok(parsed) => words.push(parsed),
            Err(reason) => errors.push(error(word, &reason)),
        }
    }
    (words, errors)
}

fn error(word: &str, reason: &str) -> StartError {
    StartError {
        word: word.trim().to_owned(),
        reason: reason.to_owned(),
    }
}

/// `text` with `prefix` taken off its start, matched in any case.
fn strip_keyword<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// The kind of a statement word at the start of `text`, and what follows its
/// keyword.
fn statement_prefix(text: &str) -> Option<(RunKind, &str)> {
    [
        ("run:", RunKind::Run),
        ("explain:", RunKind::Explain),
        ("profile:", RunKind::Profile),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| strip_keyword(text, prefix).map(|after| (kind, after)))
}

/// Where the statement at the start of `text` ends: the byte index of the
/// first `;` outside quotes, or the end of the text.
fn statement_end(text: &str) -> usize {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (at, c) in text.char_indices() {
        match quote {
            Some(_) if escaped => escaped = false,
            Some(_) if c == '\\' => escaped = true,
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
            None if c == ';' => return at,
            None => {}
        }
    }
    text.len()
}

/// One word that is not a statement.
fn parse_word(word: &str) -> Result<StartWord, String> {
    let lower = word.to_ascii_lowercase();
    let simple = match lower.as_str() {
        "fleet" => Some(StartWord::Fleet),
        "settings" => Some(StartWord::Settings),
        "ask-panel" => Some(StartWord::AskPanel),
        "palette" => Some(StartWord::PaletteCheck),
        "open-palette" => Some(StartWord::OpenPalette),
        "sample" => Some(StartWord::Sample),
        "style" => Some(StartWord::Style),
        "expand" => Some(StartWord::Expand),
        "pin" => Some(StartWord::Pin),
        "viewport" => Some(StartWord::Viewport),
        "save-field" => Some(StartWord::SaveField),
        "about" => Some(StartWord::About),
        "shortcuts" => Some(StartWord::Shortcuts),
        "live" => Some(StartWord::Live),
        "compose-demo" => Some(StartWord::ComposeDemo),
        "database-menu" => Some(StartWord::DatabaseMenu),
        "similar" => Some(StartWord::Similar),
        "serve-start" => Some(StartWord::ServeStart(ServeMode::ReadOnly)),
        "serve-stop" => Some(StartWord::ServeStop),
        "show-cypher" => Some(StartWord::ShowCypher),
        "inspector-open-query" => Some(StartWord::InspectorOpenQuery),
        "time-gap" => Some(StartWord::TimeGap),
        "date-picker" => Some(StartWord::DatePicker),
        "map-clear-area" => Some(StartWord::MapClearArea),
        "explore-add" => Some(StartWord::ExploreAddMenu),
        other => DatabaseTab::ALL
            .into_iter()
            .find(|tab| tab.title().eq_ignore_ascii_case(other))
            .map(StartWord::Tab),
    };
    if let Some(simple) = simple {
        return Ok(simple);
    }
    let Some((keyword, value)) = word.split_once(':') else {
        return Err("not a start word".to_owned());
    };
    let value = value.trim();
    match keyword.trim().to_ascii_lowercase().as_str() {
        "open" => non_empty(value, "the path is empty").map(|p| StartWord::Open(PathBuf::from(p))),
        "search" => non_empty(value, "the text is empty").map(|t| StartWord::Search(t.to_owned())),
        "view" => match value.to_ascii_lowercase().as_str() {
            "graph" => Ok(StartWord::View(StartView::Graph)),
            "table" => Ok(StartWord::View(StartView::Table)),
            "plan" => Ok(StartWord::View(StartView::Plan)),
            "raw" => Ok(StartWord::View(StartView::Raw)),
            _ => Err("the view is not graph, table, plan or raw".to_owned()),
        },
        "select" => parse_select(value).map(StartWord::Select),
        "select-many" => value
            .parse::<usize>()
            .map(StartWord::SelectMany)
            .map_err(|_| "select-many needs a node count: select-many:<n>".to_owned()),
        "colour-by" => parse_colour_by(value),
        "schema-profile" => parse_schema_profile(value),
        "hide" => non_empty(value, "the label is empty").map(|l| StartWord::Hide(l.to_owned())),
        "save" => non_empty(value, "the name is empty").map(|n| StartWord::SaveQuery(n.to_owned())),
        "library-copy" => {
            non_empty(value, "the name is empty").map(|n| StartWord::LibraryCopy(n.to_owned()))
        }
        "library-run" => {
            non_empty(value, "the name is empty").map(|n| StartWord::LibraryRun(n.to_owned()))
        }
        "row-menu" => parse_row_menu(value),
        "popover" => match value.to_ascii_lowercase().as_str() {
            "namespace" => Ok(StartWord::Popover(StartPopover::Namespace)),
            "timeout" => Ok(StartWord::Popover(StartPopover::Timeout)),
            "safe-mode" => Ok(StartWord::Popover(StartPopover::SafeMode)),
            "rows" => Ok(StartWord::Popover(StartPopover::RowLimit)),
            _ => Err("the popover is not namespace, timeout, safe-mode or rows".to_owned()),
        },
        "theme" => match value.to_ascii_lowercase().as_str() {
            "dark" => Ok(StartWord::Theme(ThemeChoice::Dark)),
            "light" => Ok(StartWord::Theme(ThemeChoice::Light)),
            "auto" => Ok(StartWord::Theme(ThemeChoice::Auto)),
            _ => Err("the theme is not dark, light or auto".to_owned()),
        },
        "wait" => parse_wait(value).map(StartWord::Wait),
        "scroll" => non_empty(value, "the panel is empty")
            .map(|p| StartWord::Scroll(p.to_ascii_lowercase())),
        "layout" => match value.to_ascii_lowercase().as_str() {
            "force" => Ok(StartWord::Layout(StartLayout::Force)),
            "hierarchy" => Ok(StartWord::Layout(StartLayout::Hierarchy)),
            "rerun" => Ok(StartWord::Layout(StartLayout::Rerun)),
            _ => Err("the layout is not force, hierarchy or rerun".to_owned()),
        },
        "zoom" => parse_zoom(value).map(StartWord::Zoom),
        "safe-mode" => match value.to_ascii_lowercase().as_str() {
            "on" => Ok(StartWord::SafeMode(true)),
            "off" => Ok(StartWord::SafeMode(false)),
            _ => Err("safe mode is not on or off".to_owned()),
        },
        "backup" => {
            non_empty(value, "the path is empty").map(|p| StartWord::Backup(PathBuf::from(p)))
        }
        "serve" => parse_serve_port(value),
        "serve-start" => match value.to_ascii_lowercase().as_str() {
            "read-only" => Ok(StartWord::ServeStart(ServeMode::ReadOnly)),
            "read-write" => Ok(StartWord::ServeStart(ServeMode::ReadWrite)),
            _ => Err("serve-start takes read-only or read-write".to_owned()),
        },
        "map-property" => parse_map_property(value),
        "map-select" => value
            .trim()
            .parse::<usize>()
            .map(StartWord::MapSelect)
            .map_err(|_| "map-select needs a place number from 0: map-select:<n>".to_owned()),
        "lens" => lens_from_word(value)
            .map(StartWord::Lens)
            .ok_or_else(|| "the lens is not graph, table, map, time, vectors or reader".to_owned()),
        "lens-select" => value
            .trim()
            .parse::<usize>()
            .map(StartWord::LensSelect)
            .map_err(|_| "the index is not a whole number from 0".to_owned()),
        "filter-label" => {
            non_empty(value, "the label is empty").map(|l| StartWord::FilterLabel(l.to_owned()))
        }
        "filter-text" => parse_filter_text(value),
        "time-property" => match value.split_once('.') {
            Some((label, property)) if !label.trim().is_empty() && !property.trim().is_empty() => {
                Ok(StartWord::TimeProperty(value.trim().to_owned()))
            }
            _ => Err(
                "time-property needs a label and a property: time-property:<Label>.<property>"
                    .to_owned(),
            ),
        },
        "time-year" => value
            .trim()
            .parse::<i32>()
            .map(StartWord::TimeYear)
            .map_err(|_| "the year is not a whole number".to_owned()),
        "time-grain" => TimeGrain::from_word(value)
            .map(StartWord::TimeGrain)
            .ok_or_else(|| "the grain is not day, week, month or year".to_owned()),
        "time-select" => parse_time_select(value),
        "search-hit" => value
            .trim()
            .parse::<usize>()
            .map(StartWord::SearchHit)
            .map_err(|_| "search-hit needs a hit number from 0: search-hit:<n>".to_owned()),
        "date-pick" => parse_date_pick(value),
        "map-tool" => match value.to_ascii_lowercase().as_str() {
            "select" => Ok(StartWord::MapTool(StartMapTool::Select)),
            "box" => Ok(StartWord::MapTool(StartMapTool::Box)),
            "circle" => Ok(StartWord::MapTool(StartMapTool::Circle)),
            _ => Err("map-tool takes select, box or circle".to_owned()),
        },
        "map-box" => match numbers::<4>(value) {
            Some([west, south, east, north]) => Ok(StartWord::MapBox {
                west,
                south,
                east,
                north,
            }),
            None => {
                Err("map-box needs four numbers: map-box:<west>:<south>:<east>:<north>".to_owned())
            }
        },
        "map-circle" => match numbers::<3>(value) {
            Some([longitude, latitude, metres]) => Ok(StartWord::MapCircle {
                longitude,
                latitude,
                metres,
            }),
            None => {
                Err("map-circle needs three numbers: map-circle:<lon>:<lat>:<metres>".to_owned())
            }
        },
        "map-lines" => value
            .trim()
            .parse::<usize>()
            .map(StartWord::MapLines)
            .map_err(|_| "map-lines needs a path number from 0: map-lines:<n>".to_owned()),
        "param" => parse_param_word(value),
        "explore-add" => parse_explore_add(value),
        _ => Err("not a start word".to_owned()),
    }
}

fn parse_param_word(value: &str) -> Result<StartWord, String> {
    let reason = "param needs a name, a kind and a text: param:<name>:<kind>:<text>";
    let mut parts = value.splitn(3, ':');
    let (Some(name), Some(kind), Some(text)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(reason.to_owned());
    };
    let name = name.trim();
    if name.is_empty() {
        return Err(reason.to_owned());
    }
    let kind = ParamKind::ALL
        .into_iter()
        .find(|k| k.title().eq_ignore_ascii_case(kind.trim()))
        .ok_or_else(|| "the kind is not one the Params panel offers".to_owned())?;
    Ok(StartWord::Param {
        name: name.to_owned(),
        kind,
        text: text.to_owned(),
    })
}

fn parse_explore_add(value: &str) -> Result<StartWord, String> {
    let reason = "explore-add needs text or equals, a property and a value: \
                  explore-add:<text|equals>:<property>:<value>";
    let mut parts = value.splitn(3, ':');
    let (Some(kind), Some(property), Some(value)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(reason.to_owned());
    };
    let equals = match kind.trim().to_ascii_lowercase().as_str() {
        "text" => false,
        "equals" => true,
        _ => return Err(reason.to_owned()),
    };
    let (property, value) = (property.trim(), value.trim());
    if property.is_empty() || value.is_empty() {
        return Err(reason.to_owned());
    }
    Ok(StartWord::ExploreAdd {
        equals,
        property: property.to_owned(),
        value: value.to_owned(),
    })
}

/// `N` finite numbers separated by `:`, or `None`.
fn numbers<const N: usize>(value: &str) -> Option<[f64; N]> {
    let parts: Vec<f64> = value
        .split(':')
        .map(|part| part.trim().parse::<f64>().ok().filter(|n| n.is_finite()))
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn non_empty<'a>(value: &'a str, reason: &str) -> Result<&'a str, String> {
    if value.is_empty() {
        Err(reason.to_owned())
    } else {
        Ok(value)
    }
}

fn parse_row_menu(value: &str) -> Result<StartWord, String> {
    let reason = "row-menu needs saved or library and a row: row-menu:saved:<n>";
    let (list, index) = value.split_once(':').ok_or_else(|| reason.to_owned())?;
    let library = match list.trim().to_ascii_lowercase().as_str() {
        "saved" => false,
        "library" => true,
        _ => return Err(reason.to_owned()),
    };
    let index = index
        .trim()
        .parse::<usize>()
        .map_err(|_| "the row is not a whole number from 0".to_owned())?;
    Ok(StartWord::RowMenu { library, index })
}

fn parse_colour_by(value: &str) -> Result<StartWord, String> {
    let reason = "colour-by needs a label and a property: colour-by:<Label>:<property>";
    let (label, property) = value.split_once(':').ok_or_else(|| reason.to_owned())?;
    let (label, property) = (label.trim(), property.trim());
    if label.is_empty() || property.is_empty() {
        return Err(reason.to_owned());
    }
    Ok(StartWord::ColourBy {
        label: label.to_owned(),
        property: property.to_owned(),
    })
}

fn parse_schema_profile(value: &str) -> Result<StartWord, String> {
    let reason = "schema-profile needs a label and a property: schema-profile:<Label>:<property>";
    let (label, property) = value.split_once(':').ok_or_else(|| reason.to_owned())?;
    let (label, property) = (label.trim(), property.trim());
    if label.is_empty() || property.is_empty() {
        return Err(reason.to_owned());
    }
    Ok(StartWord::SchemaProfile {
        label: label.to_owned(),
        property: property.to_owned(),
    })
}

fn parse_serve_port(value: &str) -> Result<StartWord, String> {
    let reason = "serve needs a surface and a port: serve:<bolt|http|mcp>:<port>";
    let (surface, port) = value.split_once(':').ok_or_else(|| reason.to_owned())?;
    let surface = Surface::from_word(surface).ok_or_else(|| reason.to_owned())?;
    let port = port
        .trim()
        .parse::<u16>()
        .map_err(|_| "the port is not a number from 1 to 65535".to_owned())?;
    Ok(StartWord::ServePort { surface, port })
}

fn parse_map_property(value: &str) -> Result<StartWord, String> {
    let reason = "map-property needs a label and a property: map-property:<Label>.<property>";
    let (label, property) = value.split_once('.').ok_or_else(|| reason.to_owned())?;
    let (label, property) = (label.trim(), property.trim());
    if label.is_empty() || property.is_empty() {
        return Err(reason.to_owned());
    }
    Ok(StartWord::MapProperty {
        label: label.to_owned(),
        property: property.to_owned(),
    })
}

fn parse_filter_text(value: &str) -> Result<StartWord, String> {
    let reason = "filter-text needs a property and a text: filter-text:<property>:<text>";
    let (property, text) = value.split_once(':').ok_or_else(|| reason.to_owned())?;
    let (property, text) = (property.trim(), text.trim());
    if property.is_empty() || text.is_empty() {
        return Err(reason.to_owned());
    }
    Ok(StartWord::FilterText {
        property: property.to_owned(),
        text: text.to_owned(),
    })
}

fn parse_time_select(value: &str) -> Result<StartWord, String> {
    let reason = "time-select needs a day or two: time-select:<yyyy-mm-dd>[:<yyyy-mm-dd>]";
    let day = |text: &str| {
        chrono::NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d")
            .map(|d| Date {
                year: i64::from(chrono::Datelike::year(&d)),
                month: chrono::Datelike::month(&d) as u8,
                day: chrono::Datelike::day(&d) as u8,
            })
            .map_err(|_| reason.to_owned())
    };
    let (from, to) = match value.split_once(':') {
        Some((from, to)) => (day(from)?, day(to)?),
        None => {
            let one = day(value)?;
            (one, one)
        }
    };
    Ok(StartWord::TimeSelect { from, to })
}

fn parse_date_pick(value: &str) -> Result<StartWord, String> {
    let reason = "date-pick needs a mode and a day or two: date-pick:<day|week|month|range>:<yyyy-mm-dd>[:<yyyy-mm-dd>]";
    let (mode, days) = value.split_once(':').ok_or_else(|| reason.to_owned())?;
    let mode = PickMode::from_word(mode).ok_or_else(|| reason.to_owned())?;
    match parse_time_select(days).map_err(|_| reason.to_owned())? {
        StartWord::TimeSelect { from, to } => Ok(StartWord::DatePick { mode, from, to }),
        _ => Err(reason.to_owned()),
    }
}

fn parse_select(value: &str) -> Result<StartSelect, String> {
    let Some((what, rest)) = value.split_once(':') else {
        return Err("select needs node:, rel:, label: or type: and a value".to_owned());
    };
    let rest = rest.trim();
    let index = |rest: &str| {
        rest.parse::<usize>()
            .map_err(|_| "the index is not a whole number from 0".to_owned())
    };
    match what.trim().to_ascii_lowercase().as_str() {
        "node" => index(rest).map(StartSelect::Node),
        "rel" | "relationship" => index(rest).map(StartSelect::Relationship),
        "label" => non_empty(rest, "the label is empty").map(|l| StartSelect::Label(l.to_owned())),
        "type" => non_empty(rest, "the type is empty").map(|t| StartSelect::Type(t.to_owned())),
        _ => Err("select needs node:, rel:, label: or type: and a value".to_owned()),
    }
}

fn parse_zoom(value: &str) -> Result<f64, String> {
    match value.parse::<f64>() {
        Ok(scale) if scale.is_finite() && scale > 0. => Ok(scale),
        _ => Err("the zoom is not a number above 0".to_owned()),
    }
}

fn parse_wait(value: &str) -> Result<Duration, String> {
    let seconds: f64 = value
        .parse()
        .map_err(|_| "the wait is not a number of seconds".to_owned())?;
    if !seconds.is_finite() || seconds < 0. || seconds > MAX_START_WAIT.as_secs_f64() {
        return Err(format!(
            "the wait is not between 0 and {} seconds",
            MAX_START_WAIT.as_secs()
        ));
    }
    Ok(Duration::from_secs_f64(seconds))
}

impl fmt::Display for StartWord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tab(tab) => write!(f, "{}", tab.title().to_ascii_lowercase()),
            Self::Fleet => f.write_str("fleet"),
            Self::Settings => f.write_str("settings"),
            Self::AskPanel => f.write_str("ask-panel"),
            Self::PaletteCheck => f.write_str("palette"),
            Self::OpenPalette => f.write_str("open-palette"),
            Self::Search(text) => write!(f, "search:{text}"),
            Self::Open(path) => write!(f, "open:{}", path.display()),
            Self::Sample => f.write_str("sample"),
            Self::Run { kind, statement } => {
                let keyword = match kind {
                    RunKind::Run => "run",
                    RunKind::Explain => "explain",
                    RunKind::Profile => "profile",
                };
                write!(f, "{keyword}:{statement};")
            }
            Self::View(view) => write!(f, "view:{}", format!("{view:?}").to_ascii_lowercase()),
            Self::Select(StartSelect::Node(n)) => write!(f, "select:node:{n}"),
            Self::Select(StartSelect::Relationship(n)) => write!(f, "select:rel:{n}"),
            Self::Select(StartSelect::Label(label)) => write!(f, "select:label:{label}"),
            Self::Select(StartSelect::Type(rel_type)) => write!(f, "select:type:{rel_type}"),
            Self::SelectMany(n) => write!(f, "select-many:{n}"),
            Self::Style => f.write_str("style"),
            Self::ColourBy { label, property } => write!(f, "colour-by:{label}:{property}"),
            Self::SchemaProfile { label, property } => {
                write!(f, "schema-profile:{label}:{property}")
            }
            Self::Expand => f.write_str("expand"),
            Self::Hide(label) => write!(f, "hide:{label}"),
            Self::Layout(layout) => f.write_str(match layout {
                StartLayout::Force => "layout:force",
                StartLayout::Hierarchy => "layout:hierarchy",
                StartLayout::Rerun => "layout:rerun",
            }),
            Self::Zoom(scale) => write!(f, "zoom:{scale}"),
            Self::Viewport => f.write_str("viewport"),
            Self::Pin => f.write_str("pin"),
            Self::SaveQuery(name) => write!(f, "save:{name}"),
            Self::SaveField => f.write_str("save-field"),
            Self::LibraryCopy(name) => write!(f, "library-copy:{name}"),
            Self::LibraryRun(name) => write!(f, "library-run:{name}"),
            Self::RowMenu { library, index } => {
                let list = if *library { "library" } else { "saved" };
                write!(f, "row-menu:{list}:{index}")
            }
            Self::Popover(which) => f.write_str(match which {
                StartPopover::Namespace => "popover:namespace",
                StartPopover::Timeout => "popover:timeout",
                StartPopover::SafeMode => "popover:safe-mode",
                StartPopover::RowLimit => "popover:rows",
            }),
            Self::SafeMode(on) => f.write_str(if *on { "safe-mode:on" } else { "safe-mode:off" }),
            Self::About => f.write_str("about"),
            Self::Shortcuts => f.write_str("shortcuts"),
            Self::Live => f.write_str("live"),
            Self::ComposeDemo => f.write_str("compose-demo"),
            Self::DatabaseMenu => f.write_str("database-menu"),
            Self::Theme(choice) => {
                write!(f, "theme:{}", format!("{choice:?}").to_ascii_lowercase())
            }
            Self::Wait(wait) => write!(f, "wait:{}", wait.as_secs_f64()),
            Self::Scroll(panel) => write!(f, "scroll:{panel}"),
            Self::Backup(path) => write!(f, "backup:{}", path.display()),
            Self::ServePort { surface, port } => write!(f, "serve:{}:{port}", surface.word()),
            Self::ServeStart(ServeMode::ReadOnly) => f.write_str("serve-start"),
            Self::ServeStart(ServeMode::ReadWrite) => f.write_str("serve-start:read-write"),
            Self::ServeStop => f.write_str("serve-stop"),
            Self::Similar => f.write_str("similar"),
            Self::Lens(lens) => write!(f, "lens:{}", lens_word(*lens)),
            Self::LensSelect(n) => write!(f, "lens-select:{n}"),
            Self::FilterLabel(label) => write!(f, "filter-label:{label}"),
            Self::FilterText { property, text } => write!(f, "filter-text:{property}:{text}"),
            Self::TimeProperty(name) => write!(f, "time-property:{name}"),
            Self::TimeYear(year) => write!(f, "time-year:{year}"),
            Self::TimeGrain(grain) => write!(f, "time-grain:{}", grain.word()),
            Self::TimeSelect { from, to } if from == to => write!(f, "time-select:{from}"),
            Self::TimeSelect { from, to } => write!(f, "time-select:{from}:{to}"),
            Self::ShowCypher => f.write_str("show-cypher"),
            Self::MapProperty { label, property } => write!(f, "map-property:{label}.{property}"),
            Self::MapSelect(at) => write!(f, "map-select:{at}"),
            Self::InspectorOpenQuery => f.write_str("inspector-open-query"),
            Self::SearchHit(n) => write!(f, "search-hit:{n}"),
            Self::TimeGap => f.write_str("time-gap"),
            Self::DatePicker => f.write_str("date-picker"),
            Self::DatePick { mode, from, to } if from == to => {
                write!(f, "date-pick:{}:{from}", mode.word())
            }
            Self::DatePick { mode, from, to } => {
                write!(f, "date-pick:{}:{from}:{to}", mode.word())
            }
            Self::MapTool(tool) => write!(f, "map-tool:{}", tool.word()),
            Self::MapBox {
                west,
                south,
                east,
                north,
            } => write!(f, "map-box:{west}:{south}:{east}:{north}"),
            Self::MapCircle {
                longitude,
                latitude,
                metres,
            } => write!(f, "map-circle:{longitude}:{latitude}:{metres}"),
            Self::MapClearArea => f.write_str("map-clear-area"),
            Self::MapLines(at) => write!(f, "map-lines:{at}"),
            Self::Param { name, kind, text } => {
                write!(
                    f,
                    "param:{name}:{}:{text}",
                    kind.title().to_ascii_lowercase()
                )
            }
            Self::ExploreAddMenu => f.write_str("explore-add"),
            Self::ExploreAdd {
                equals,
                property,
                value,
            } => write!(
                f,
                "explore-add:{}:{property}:{value}",
                if *equals { "equals" } else { "text" }
            ),
        }
    }
}

#[cfg(test)]
mod tests;
