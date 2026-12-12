//! The Raw view's model (issue #28): a result as pretty-printed JSON, line by
//! line, with folding and search, and no text made until a line is drawn.
//!
//! - [`envelope`] is the JSON of a result: for rows, [`ResultSet::to_json`]
//!   (columns with their types, rows, truncation, timings, plan and
//!   notifications); for an Explain, its plan, notifications and query kind.
//! - [`JsonDoc`] holds that JSON as lines. Building it walks the value once
//!   and records, for each line, its depth, its key and what it holds; it
//!   formats nothing. [`JsonDoc::line`] formats one line when it is drawn, so
//!   a large result costs what the lines in view cost.
//!
//! Lines are counted two ways. A *source* line is a line of the whole
//! pretty-printed text, as [`JsonDoc::to_pretty_string`] writes it. A
//! *visible* line is a line left after folding: a folded object or array is
//! one line, `"key": {… 12 keys},`. Folded ranges are kept sorted with the
//! number of lines hidden before each, so turning a visible line into a source
//! line, or back, is a binary search.
//!
//! [`ResultSet::to_json`]: crate::result::ResultSet::to_json

use std::collections::BTreeSet;

use serde_json::{Number, Value};

use super::QueryOutput;

/// The JSON the Raw view shows for a statement's output.
///
/// Rows give [`ResultSet::to_json`](crate::result::ResultSet::to_json)
/// unchanged. An Explain gives `{"plan", "notifications", "queryKind"}`, the
/// same names a result set uses.
pub fn envelope(output: &QueryOutput) -> Value {
    match output {
        QueryOutput::Rows(rows) => rows.to_json(),
        QueryOutput::Plan(explained) => {
            let mut map = serde_json::Map::new();
            map.insert("plan".into(), to_value(&explained.plan));
            map.insert("notifications".into(), to_value(&explained.notifications));
            map.insert("queryKind".into(), to_value(&explained.query_kind));
            Value::Object(map)
        }
    }
}

fn to_value(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("plans and notifications always serialize")
}

/// The most characters of a value [`JsonDoc::line`] gives; a longer value is
/// cut and ends in `…`. Copy all is never cut.
pub const MAX_LINE_CHARS: usize = 2_000;

/// Whether a line's container is open or folded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Open,
    Folded,
}

/// What a line's value part is, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// A bracket: `{`, `}`, `[`, `]`, `{}` or `[]`.
    Bracket,
    /// A folded container's summary, such as `{… 12 keys}`.
    Summary,
    String,
    Number,
    /// `true`, `false` or `null`.
    Literal,
}

/// One line, formatted to be drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonLine {
    /// The line's source line number.
    pub source: usize,
    /// How deep the line is: 0 for the outermost value.
    pub depth: usize,
    /// The key and its colon, `"name": `, for a member of an object.
    pub key: Option<String>,
    /// The rest of the line, with its trailing comma.
    pub value: String,
    pub kind: LineKind,
    /// For a line that opens a non-empty object or array.
    pub fold: Option<Fold>,
}

impl JsonLine {
    /// The whole line without its indentation.
    pub fn text(&self) -> String {
        match &self.key {
            Some(key) => format!("{key}{}", self.value),
            None => self.value.clone(),
        }
    }
}

/// What one source line holds.
#[derive(Debug)]
enum Node {
    Null,
    Bool(bool),
    Number(Number),
    String(Box<str>),
    /// The first line of a non-empty container: `close` is its last line and
    /// `len` its members.
    Open {
        array: bool,
        close: usize,
        len: usize,
    },
    /// The last line of a non-empty container.
    Close {
        array: bool,
    },
    /// An empty container, on one line.
    Empty {
        array: bool,
    },
}

#[derive(Debug)]
struct LineRef {
    depth: u32,
    /// The comma after the line: after a value that is not its container's
    /// last. An open line keeps its container's comma, shown when folded.
    comma: bool,
    key: Option<Box<str>>,
    node: Node,
}

/// A folded range that is not inside another: source lines `start + 1 ..=
/// end` are hidden, and `hidden_before` lines are hidden by the ranges before
/// it.
#[derive(Debug, Clone, Copy)]
struct Hidden {
    start: usize,
    end: usize,
    hidden_before: usize,
}

impl Hidden {
    fn len(self) -> usize {
        self.end - self.start
    }

    /// The range's first line, as a visible line.
    fn visible_start(self) -> usize {
        self.start - self.hidden_before
    }
}

/// A JSON value as lines, with folding and search. See the module
/// documentation.
#[derive(Debug)]
pub struct JsonDoc {
    lines: Vec<LineRef>,
    /// The first lines of the folded containers, including those inside
    /// another folded one, so that unfolding the outer one keeps them folded.
    folded: BTreeSet<usize>,
    /// The outermost folded ranges, in order.
    hidden: Vec<Hidden>,
    hidden_total: usize,
}

impl JsonDoc {
    /// Builds the line index of `value`, with nothing folded. Takes the value,
    /// so its strings move into the index rather than being copied.
    pub fn new(value: Value) -> Self {
        let mut lines = Vec::new();
        walk(value, None, 0, false, &mut lines);
        Self {
            lines,
            folded: BTreeSet::new(),
            hidden: Vec::new(),
            hidden_total: 0,
        }
    }

    /// The number of source lines: the lines of the whole text.
    pub fn source_count(&self) -> usize {
        self.lines.len()
    }

    /// The number of visible lines, with folding applied.
    pub fn line_count(&self) -> usize {
        self.lines.len() - self.hidden_total
    }

    /// The source line shown as visible line `visible`.
    pub fn source_of(&self, visible: usize) -> usize {
        let before = self
            .hidden
            .partition_point(|range| range.visible_start() < visible);
        match before.checked_sub(1).map(|ix| self.hidden[ix]) {
            Some(range) => visible + range.hidden_before + range.len(),
            None => visible,
        }
    }

    /// Source line `source` as a visible line, or `None` while it is folded
    /// away.
    pub fn visible_of(&self, source: usize) -> Option<usize> {
        let after = self.hidden.partition_point(|range| range.start < source);
        if let Some(range) = after.checked_sub(1).map(|ix| self.hidden[ix])
            && source <= range.end
        {
            return None;
        }
        let hidden_before = self
            .hidden
            .get(after)
            .map_or(self.hidden_total, |range| range.hidden_before);
        Some(source - hidden_before)
    }

    /// Formats visible line `visible`. Only this line's text is made.
    ///
    /// # Panics
    ///
    /// If `visible` is not below [`JsonDoc::line_count`].
    pub fn line(&self, visible: usize) -> JsonLine {
        assert!(
            visible < self.line_count(),
            "line {visible} is past the end"
        );
        let source = self.source_of(visible);
        let line = &self.lines[source];
        let comma = if line.comma { "," } else { "" };
        let (value, kind, fold) = match &line.node {
            Node::Null => (format!("null{comma}"), LineKind::Literal, None),
            Node::Bool(b) => (format!("{b}{comma}"), LineKind::Literal, None),
            Node::Number(n) => (format!("{n}{comma}"), LineKind::Number, None),
            Node::String(s) => (
                format!("{}{comma}", clip(&quoted(s))),
                LineKind::String,
                None,
            ),
            Node::Open { array, len, .. } => {
                if self.folded.contains(&source) {
                    (
                        format!("{}{comma}", summary(*array, *len)),
                        LineKind::Summary,
                        Some(Fold::Folded),
                    )
                } else {
                    (
                        opening(*array).to_owned(),
                        LineKind::Bracket,
                        Some(Fold::Open),
                    )
                }
            }
            Node::Close { array } => (
                format!("{}{comma}", closing(*array)),
                LineKind::Bracket,
                None,
            ),
            Node::Empty { array } => (
                format!("{}{}{comma}", opening(*array), closing(*array)),
                LineKind::Bracket,
                None,
            ),
        };
        JsonLine {
            source,
            depth: line.depth as usize,
            key: line
                .key
                .as_deref()
                .map(|key| format!("{}: ", clip(&quoted(key)))),
            value,
            kind,
            fold,
        }
    }

    /// Folds or unfolds the container that visible line `visible` opens.
    /// Returns false, changing nothing, when the line opens none.
    pub fn toggle_fold(&mut self, visible: usize) -> bool {
        if visible >= self.line_count() {
            return false;
        }
        let source = self.source_of(visible);
        if !matches!(self.lines[source].node, Node::Open { .. }) {
            return false;
        }
        if !self.folded.remove(&source) {
            self.folded.insert(source);
        }
        self.rebuild_hidden();
        true
    }

    /// Folds every object and array inside the outermost value, so its own
    /// members show, each on one line.
    pub fn fold_all(&mut self) {
        self.folded = self
            .lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.depth > 0 && matches!(line.node, Node::Open { .. }))
            .map(|(source, _)| source)
            .collect();
        self.rebuild_hidden();
    }

    /// Unfolds everything.
    pub fn unfold_all(&mut self) {
        self.folded.clear();
        self.rebuild_hidden();
    }

    /// Unfolds what hides source line `source` and returns its visible line.
    pub fn reveal(&mut self, source: usize) -> usize {
        let source = source.min(self.lines.len().saturating_sub(1));
        let mut changed = false;
        // A folded container hides `source` when it opens before it and
        // closes at or after it.
        let around: Vec<usize> = self
            .folded
            .range(..source)
            .copied()
            .filter(|&start| match self.lines[start].node {
                Node::Open { close, .. } => close >= source,
                _ => false,
            })
            .collect();
        for start in around {
            self.folded.remove(&start);
            changed = true;
        }
        if changed {
            self.rebuild_hidden();
        }
        self.visible_of(source)
            .expect("nothing folded hides the line now")
    }

    /// The source lines whose key or value holds `needle`, ignoring case, in
    /// order. Brackets are not searched. An empty needle finds nothing.
    pub fn find(&self, needle: &str) -> Vec<usize> {
        if needle.is_empty() {
            return Vec::new();
        }
        let needle = Needle::new(needle);
        let mut number = String::new();
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| {
                if line.key.as_deref().is_some_and(|key| needle.is_in(key)) {
                    return true;
                }
                match &line.node {
                    Node::Null => needle.is_in("null"),
                    Node::Bool(b) => needle.is_in(if *b { "true" } else { "false" }),
                    Node::Number(n) => {
                        use std::fmt::Write as _;
                        number.clear();
                        let _ = write!(number, "{n}");
                        needle.is_in(&number)
                    }
                    Node::String(s) => needle.is_in(s),
                    Node::Open { .. } | Node::Close { .. } | Node::Empty { .. } => false,
                }
            })
            .map(|(source, _)| source)
            .collect()
    }

    /// The whole text, pretty-printed with two spaces, folds ignored. Only
    /// for Copy all: it builds the whole text at once. Lines end in `\n` on
    /// every platform, and the text has no final newline, as
    /// `serde_json::to_string_pretty` writes it.
    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        for (source, line) in self.lines.iter().enumerate() {
            if source > 0 {
                out.push('\n');
            }
            for _ in 0..line.depth {
                out.push_str("  ");
            }
            if let Some(key) = &line.key {
                out.push_str(&quoted(key));
                out.push_str(": ");
            }
            match &line.node {
                Node::Null => out.push_str("null"),
                Node::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
                Node::Number(n) => out.push_str(&n.to_string()),
                Node::String(s) => out.push_str(&quoted(s)),
                Node::Open { array, .. } => out.push_str(opening(*array)),
                Node::Close { array } => out.push_str(closing(*array)),
                Node::Empty { array } => {
                    out.push_str(opening(*array));
                    out.push_str(closing(*array));
                }
            }
            if line.comma && !matches!(line.node, Node::Open { .. }) {
                out.push(',');
            }
        }
        out
    }

    /// Works out the outermost folded ranges again from `folded`.
    fn rebuild_hidden(&mut self) {
        self.hidden.clear();
        let mut total = 0;
        let mut covered_to = None;
        for &start in &self.folded {
            if covered_to.is_some_and(|end| start <= end) {
                continue;
            }
            let Node::Open { close, .. } = self.lines[start].node else {
                continue;
            };
            let range = Hidden {
                start,
                end: close,
                hidden_before: total,
            };
            total += range.len();
            covered_to = Some(close);
            self.hidden.push(range);
        }
        self.hidden_total = total;
    }
}

/// Records `value` as lines, in the order the pretty-printed text has them.
fn walk(value: Value, key: Option<String>, depth: u32, comma: bool, lines: &mut Vec<LineRef>) {
    let key = key.map(String::into_boxed_str);
    let node = match value {
        Value::Null => Node::Null,
        Value::Bool(b) => Node::Bool(b),
        Value::Number(n) => Node::Number(n),
        Value::String(s) => Node::String(s.into_boxed_str()),
        Value::Array(items) if items.is_empty() => Node::Empty { array: true },
        Value::Object(map) if map.is_empty() => Node::Empty { array: false },
        Value::Array(items) => {
            let open = lines.len();
            let len = items.len();
            lines.push(LineRef {
                depth,
                comma,
                key,
                node: Node::Open {
                    array: true,
                    close: 0,
                    len,
                },
            });
            for (ix, item) in items.into_iter().enumerate() {
                walk(item, None, depth + 1, ix + 1 < len, lines);
            }
            close_container(open, true, lines);
            return;
        }
        Value::Object(map) => {
            let open = lines.len();
            let len = map.len();
            lines.push(LineRef {
                depth,
                comma,
                key,
                node: Node::Open {
                    array: false,
                    close: 0,
                    len,
                },
            });
            for (ix, (member, item)) in map.into_iter().enumerate() {
                walk(item, Some(member), depth + 1, ix + 1 < len, lines);
            }
            close_container(open, false, lines);
            return;
        }
    };
    lines.push(LineRef {
        depth,
        comma,
        key,
        node,
    });
}

/// Adds the closing line of the container opened at `open`, and records it
/// on the opening line.
fn close_container(open: usize, array: bool, lines: &mut Vec<LineRef>) {
    let close = lines.len();
    let (depth, comma) = (lines[open].depth, lines[open].comma);
    lines.push(LineRef {
        depth,
        comma,
        key: None,
        node: Node::Close { array },
    });
    if let Node::Open { close: at, .. } = &mut lines[open].node {
        *at = close;
    }
}

fn opening(array: bool) -> &'static str {
    if array { "[" } else { "{" }
}

fn closing(array: bool) -> &'static str {
    if array { "]" } else { "}" }
}

/// A folded container: `{… 12 keys}`, `[… 1 item]`.
fn summary(array: bool, len: usize) -> String {
    let (open, close, word) = if array {
        ("[", "]", if len == 1 { "item" } else { "items" })
    } else {
        ("{", "}", if len == 1 { "key" } else { "keys" })
    };
    format!(
        "{open}… {} {word}{close}",
        crate::result::group_thousands(len)
    )
}

/// `text` as a JSON string, quoted and escaped.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string always serializes")
}

/// `text` cut to [`MAX_LINE_CHARS`] characters, ending in `…` when cut.
fn clip(text: &str) -> std::borrow::Cow<'_, str> {
    match text.char_indices().nth(MAX_LINE_CHARS) {
        Some((at, _)) => format!("{}…", &text[..at]).into(),
        None => text.into(),
    }
}

/// A search term, matched ignoring case.
struct Needle {
    lower: String,
    ascii: bool,
}

impl Needle {
    fn new(needle: &str) -> Self {
        Self {
            lower: needle.to_lowercase(),
            ascii: needle.is_ascii(),
        }
    }

    fn is_in(&self, haystack: &str) -> bool {
        if self.ascii {
            let needle = self.lower.as_bytes();
            haystack
                .as_bytes()
                .windows(needle.len())
                .any(|window| window.eq_ignore_ascii_case(needle))
        } else {
            haystack.to_lowercase().contains(&self.lower)
        }
    }
}

#[cfg(test)]
mod tests;
