//! Preferences saved per database, keyed by a stable identity for the store.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::fleet::{
    context::{Context, State},
    evidence::Mapping,
};
use crate::graph::LABEL_SLOTS;
use crate::result::Value;

/// How many history entries are kept per database. Older entries are removed
/// when a new one is recorded.
pub const MAX_HISTORY_PER_DATABASE: usize = 500;

/// Keep the latest twenty previous documents for each database (issue #64).
pub const MAX_ONTOLOGY_VERSIONS: usize = 20;

/// An exact copy of the database's stored document just before replacement.
/// The source belongs in the review screen, never in debug diagnostics.
#[derive(Clone, PartialEq, Eq)]
pub struct OntologyVersion {
    pub at: SystemTime,
    pub document: String,
}

impl fmt::Debug for OntologyVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OntologyVersion")
            .field("at", &self.at)
            .field("bytes", &self.document.len())
            .finish()
    }
}

/// Identifies one store for its saved preferences: its path, plus an id read from
/// the store's metadata where the store has one.
///
/// Pass a canonical path (see [`StoreIdentity::from_path`]) so that two spellings of
/// the same path share their preferences.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StoreIdentity {
    /// Where the store is on disk.
    pub path: PathBuf,
    /// The id the store's metadata reports, if any.
    pub store_id: Option<String>,
}

impl StoreIdentity {
    /// An identity from a path as given and an optional metadata id.
    pub fn new(path: impl Into<PathBuf>, store_id: Option<String>) -> Self {
        Self {
            path: path.into(),
            store_id,
        }
    }

    /// An identity from a path, made canonical when the path exists.
    pub fn from_path(path: &Path, store_id: Option<String>) -> Self {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        Self::new(path, store_id)
    }

    /// A file-name-safe key for this identity: 16 hex digits of a 64-bit FNV-1a hash.
    /// The hash is fixed here, so keys do not change between Rust releases the way
    /// `std`'s hasher may.
    ///
    /// Without an id the hash covers the path and a zero byte, as it always has: every
    /// key saved so far is of this kind (Relate 1.6.0 stores report no id, issue #224),
    /// so these bytes must never change. With an id it covers a tag byte and the id
    /// alone, not the path, so a store that is moved keeps its key. No saved data has
    /// an id yet, so this second kind orphans nothing.
    pub fn key(&self) -> String {
        let mut hash = Fnv1a::new();
        match &self.store_id {
            Some(id) => {
                hash.write(&[2]);
                hash.write(id.as_bytes());
            }
            None => {
                hash.write(self.path.as_os_str().as_encoded_bytes());
                hash.write(&[0]);
            }
        }
        format!("{:016x}", hash.0)
    }

    /// The same store known by its path alone, when this identity has an id: where
    /// its preferences and history were saved before the store reported one. `None`
    /// when this identity has no id, as it is then path-only already.
    pub fn path_only(&self) -> Option<StoreIdentity> {
        self.store_id
            .as_ref()
            .map(|_| StoreIdentity::new(self.path.clone(), None))
    }
}

/// Fleet's local metadata for one canonical store. Restore the context with
/// [`crate::fleet::Row::restore_context`] before using it or the mapping.
/// Revalidate saved roles against a fresh evidence report on each reuse.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FleetPreferences {
    pub context: Context,
    pub mapping: Option<Mapping>,
}

/// Which part of a Fleet row the user changed. A fresh check cannot turn
/// back a correction or a mapping made concurrently in another window.
#[derive(Debug)]
pub enum FleetEdit {
    /// The row's correction, including `None` to return to the suggestion.
    Name,
    /// A completed check, confirmed change or invalidation.
    Check,
    /// Confirmed evidence roles, or `None` to forget them.
    Mapping(Option<Mapping>),
}

impl FleetPreferences {
    pub(super) fn apply(&mut self, mut context: Context, edit: FleetEdit) {
        if !self.context.same_file(&context) {
            self.context = context.unchecked();
            self.mapping = None;
        }
        match edit {
            FleetEdit::Name => self.context.correction = context.correction,
            FleetEdit::Check => {
                // Diagnostics can include statement or document text. Keep the
                // failed state and time, leaving the detailed reason in memory.
                if matches!(context.state, State::Failed(_)) {
                    context.state =
                        State::Failed("The last ontology check failed. Retry the check.".into());
                }
                context.correction = self.context.correction.take();
                self.context = context;
            }
            FleetEdit::Mapping(mapping) => self.mapping = mapping,
        }
    }
}

/// The reviewed semantic matches of one ontology-name group, kept for
/// Recompose (docs/design/graph-composition). Matches are found again by
/// label and compared text, never by node id.
#[derive(Debug, Clone, PartialEq)]
pub struct Composition {
    /// Case-sensitive, as Fleet groups it.
    pub ontology_name: String,
    pub updated_at: SystemTime,
    pub sources: Vec<CompositionSource>,
    pub matches: Vec<AcceptedMatch>,
}

impl Composition {
    /// 16 hex digits of FNV-1a over the name, the hash of [`StoreIdentity::key`].
    pub fn key(ontology_name: &str) -> String {
        let mut hash = Fnv1a::new();
        hash.write(ontology_name.as_bytes());
        hash.write(&[0]);
        format!("{:016x}", hash.0)
    }
}

/// One composed store: its canonical path and checkpoint when composed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompositionSource {
    pub path: PathBuf,
    pub checkpoint_lsn: Option<u64>,
    pub composed_at: SystemTime,
}

/// A semantic suggestion the user accepted. Ends are ordered so that
/// `left.path < right.path`.
#[derive(Debug, Clone, PartialEq)]
pub struct AcceptedMatch {
    pub label: String,
    pub left: MatchEnd,
    pub right: MatchEnd,
    pub score: f64,
    /// The embedding model id that scored it.
    pub model: String,
    pub accepted_at: SystemTime,
}

/// One end of an accepted match: its canonical store path, the compared text
/// from the Contents field mapping, and its unique-key values when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchEnd {
    pub path: PathBuf,
    pub text: String,
    pub keys_json: Option<String>,
}

/// 64-bit FNV-1a.
struct Fnv1a(u64);

impl Fnv1a {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// Everything the app remembers about one database, apart from its query
/// history, which is recorded and read on its own
/// ([`SettingsStore::record_history`](super::SettingsStore::record_history)).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabasePreferences {
    /// Which label has which colour slot (ADR-0017).
    pub label_colours: LabelColours,
    /// Captions, sizes and colours for the graph (ADR-0031).
    pub graph_style: GraphStyle,
    /// Queries the user saved for this database.
    pub saved_queries: Vec<SavedQuery>,
    /// The user allowed image requests from this database (#99).
    pub remote_images: bool,
    /// Stable rule + subject ids hidden in Overview. Never sample values.
    pub dismissed_findings: std::collections::BTreeSet<String>,
    /// The lens and lens settings last used (ADR-0020).
    pub lenses: LensChoices,
    /// What Ask may send beyond schema and ontology (ADR-0033). Off by default.
    pub ai_data: AiDataSwitches,
    /// The embedding model the user declared when the data did not name one (ADR-0028).
    pub embedding_model: Option<String>,
    /// The document shape the user declared or corrected (ADR-0030).
    pub document_mapping: Option<DocumentMapping>,
    /// Node ids that should keep their dot even when their name matches an outline.
    pub place_dots: std::collections::BTreeSet<String>,
}

/// One of the eight label colour slots, 0 to 7, in the order cyan, orange, violet,
/// green, magenta, gold, blue, red (ADR-0017). A label without a slot is neutral.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct ColourSlot(u8);

impl ColourSlot {
    /// The number of slots.
    pub const COUNT: u8 = 8;

    /// A slot, or `None` if `index` is 8 or more.
    pub fn new(index: u8) -> Option<Self> {
        (index < Self::COUNT).then_some(Self(index))
    }

    /// The slot's position in the order, 0 to 7.
    pub fn index(self) -> u8 {
        self.0
    }

    /// The slot number the graph model and the theme use
    /// ([`crate::graph::LabelSlots`]): the same 0 to 7. The graph's
    /// neutral is [`LABEL_SLOTS`] (8), which no settings slot maps to.
    pub fn graph_slot(self) -> u32 {
        u32::from(self.0)
    }

    /// The settings slot for a graph slot number, or `None` for the neutral:
    /// [`LABEL_SLOTS`] and any number after it.
    pub fn from_graph_slot(slot: u32) -> Option<Self> {
        if slot >= LABEL_SLOTS {
            return None;
        }
        u8::try_from(slot).ok().and_then(Self::new)
    }
}

impl TryFrom<u8> for ColourSlot {
    type Error = InvalidColourSlot;

    fn try_from(index: u8) -> Result<Self, Self::Error> {
        Self::new(index).ok_or(InvalidColourSlot(index))
    }
}

impl From<ColourSlot> for u8 {
    fn from(slot: ColourSlot) -> Self {
        slot.0
    }
}

/// A colour slot index outside 0 to 7.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidColourSlot(pub u8);

impl fmt::Display for InvalidColourSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "colour slot {} is out of range 0 to {}",
            self.0,
            ColourSlot::COUNT - 1
        )
    }
}

impl std::error::Error for InvalidColourSlot {}

/// The saved assignment of labels to colour slots (ADR-0017). It is kept as saved and
/// does not reshuffle when a filter hides labels.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LabelColours(BTreeMap<String, ColourSlot>);

impl LabelColours {
    /// The slot a label has, or `None` for neutral.
    pub fn slot(&self, label: &str) -> Option<ColourSlot> {
        self.0.get(label).copied()
    }

    /// Puts `label` in `slot`. A label already in that slot takes the slot `label`
    /// had, or becomes neutral if `label` had none.
    pub fn assign(&mut self, label: &str, slot: ColourSlot) {
        let previous = self.0.insert(label.to_owned(), slot);
        let holder = self
            .0
            .iter()
            .find(|(other, s)| **s == slot && other.as_str() != label)
            .map(|(other, _)| other.clone());
        if let Some(holder) = holder {
            match previous {
                Some(old) => {
                    self.0.insert(holder, old);
                }
                None => {
                    self.0.remove(&holder);
                }
            }
        }
    }

    /// Makes a label neutral.
    pub fn clear(&mut self, label: &str) {
        self.0.remove(label);
    }

    /// Labels and their slots, in label order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, ColourSlot)> {
        self.0.iter().map(|(label, slot)| (label.as_str(), *slot))
    }

    /// True when no label has a slot.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromIterator<(String, ColourSlot)> for LabelColours {
    /// Labels and slots as they were saved, without the swapping
    /// [`LabelColours::assign`] does.
    fn from_iter<I: IntoIterator<Item = (String, ColourSlot)>>(iter: I) -> Self {
        Self(iter.into_iter().collect())
    }
}

/// Graph styling per label and relationship type (ADR-0031). How a result is
/// drawn with it is `crate::graph::style`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphStyle {
    /// Colour a composed graph by `rt_status` (`true`) or by label (`false`).
    /// `None` takes the default: status for a composed graph. Kept for the
    /// session only, not saved.
    pub status_colouring: Option<bool>,
    /// Style per node label.
    pub labels: BTreeMap<String, LabelStyle>,
    /// Style per relationship type.
    pub relationships: BTreeMap<String, RelationshipStyle>,
}

impl GraphStyle {
    /// Colours `label`'s nodes by `property`, or by the label's slot again with
    /// `None`. At most one label is coloured by a property at a time, so any
    /// other label's colour-by is cleared.
    pub fn set_colour_by(&mut self, label: &str, property: Option<String>) {
        for (other, style) in &mut self.labels {
            if other != label {
                style.colour_by = None;
            }
        }
        self.labels.entry(label.to_owned()).or_default().colour_by = property;
    }

    /// The label coloured by a property, and the property, if one is.
    pub fn colour_by(&self) -> Option<(&str, &str)> {
        self.labels
            .iter()
            .find_map(|(label, style)| Some((label.as_str(), style.colour_by.as_deref()?)))
    }

    /// The style of `label`, made if it has none.
    pub fn label_mut(&mut self, label: &str) -> &mut LabelStyle {
        self.labels.entry(label.to_owned()).or_default()
    }

    /// The style of relationship type `rel_type`, made if it has none.
    pub fn relationship_mut(&mut self, rel_type: &str) -> &mut RelationshipStyle {
        self.relationships.entry(rel_type.to_owned()).or_default()
    }
}

/// How nodes with one label are drawn.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelStyle {
    /// The property shown as the caption.
    pub caption: Option<String>,
    /// The property that sets node size.
    pub size_by: Option<String>,
    /// The property that sets node colour, instead of the label's slot.
    pub colour_by: Option<String>,
    /// A fixed node size, in NVL's units, when no property sets it (issue #30).
    pub size: Option<f64>,
    /// The user made this label neutral: it does not take a free colour slot
    /// when the slots are assigned again (issue #30).
    pub neutral: bool,
}

/// How relationships of one type are drawn.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RelationshipStyle {
    /// The property shown as the caption.
    pub caption: Option<String>,
    /// The property that sets line width.
    pub width_by: Option<String>,
    /// A fixed line width, in NVL's units, when no property sets it (issue #30).
    pub width: Option<f64>,
}

/// A query the user saved.
///
/// Its parameters are kept in one of two forms, chosen by the Keep parameter
/// values switch when it was saved (issue #273):
///
/// - `keeps_values` true: `parameters` holds each name with its value, and
///   `parameter_names` is empty. A query saved before the switch existed
///   reads this way.
/// - `keeps_values` false: `parameters` is empty, and `parameter_names`
///   holds the names alone. No value of it is in the settings store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedQuery {
    pub name: String,
    /// What it is for, in the person's words; empty when none was given.
    /// Kept so that moving and copying between a database and the library
    /// (issue #54) lose nothing. Absent in a store or file written before it
    /// reads as empty.
    #[serde(default)]
    pub description: String,
    /// The Cypher text, with values as parameters.
    pub statement: String,
    /// The parameter values saved with it, in order, each with its type.
    /// Empty when the values were not kept.
    #[serde(default)]
    pub parameters: Vec<SavedParameter>,
    /// Whether the parameter values were kept when it was saved.
    #[serde(default = "keep_values_default")]
    pub keeps_values: bool,
    /// The parameter names, in order, when the values were not kept.
    /// Empty when they were: the names are then in `parameters`.
    #[serde(default)]
    pub parameter_names: Vec<String>,
}

/// A saved query with no record of the switch kept its values.
fn keep_values_default() -> bool {
    true
}

/// One named parameter value, kept with its type: a date stays a date and an
/// integer stays an integer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedParameter {
    pub name: String,
    pub value: Value,
}

/// One statement the user ran, as the history keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryEntry {
    /// The Cypher text as it was run. Values are not in it: they were
    /// parameters.
    pub statement: String,
    /// When it started. Kept to the millisecond.
    pub at: SystemTime,
    /// How long it ran. Kept to the millisecond.
    pub duration: Duration,
    /// How many rows it returned, when it finished.
    pub rows: Option<u64>,
    pub outcome: HistoryOutcome,
    /// The names of its parameters. Always kept.
    pub parameter_names: Vec<String>,
    /// Its parameter values. Stored only when
    /// [`AppSettings::history_stores_values`](super::AppSettings::history_stores_values)
    /// is on; otherwise they are dropped when the entry is recorded.
    pub parameter_values: Option<Vec<SavedParameter>>,
}

/// How a statement in the history ended.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HistoryOutcome {
    Succeeded,
    Failed { message: String },
    Cancelled,
    TimedOut,
}

/// The lenses in the Explore tab (ADR-0020).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lens {
    Graph,
    Table,
    Map,
    Time,
    Vectors,
    Reader,
}

/// A property on a label.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PropertyRef {
    pub label: String,
    pub property: String,
}

/// The grain of the Time lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeGrain {
    Day,
    Week,
    Month,
    Year,
}

/// Lens choices remembered for a database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LensChoices {
    /// The lens last shown.
    pub last_lens: Option<Lens>,
    /// The point property the Map lens uses.
    pub map_point: Option<PropertyRef>,
    /// The date property the Time lens uses.
    pub time_date: Option<PropertyRef>,
    /// The Time lens grain.
    pub time_grain: Option<TimeGrain>,
    /// The vector property the Vectors lens projects.
    pub vectors_property: Option<PropertyRef>,
    /// The property the Vectors lens colours by.
    pub vectors_colour_by: Option<String>,
}

/// What Ask may send to the model beyond schema and ontology (ADR-0033).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct AiDataSwitches {
    /// Send sample property values.
    pub sample_values: bool,
    /// Send result rows, so answers can be summarized.
    pub result_rows: bool,
}

/// The document shape (ADR-0030): documents, chunks joined in a chain, and entities
/// linked to chunks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentMapping {
    /// The label of documents.
    pub document_label: String,
    /// The label of chunks.
    pub chunk_label: String,
    /// The relationship type between a chunk and its document.
    pub chunk_to_document: String,
    /// The relationship type from one chunk to the next.
    pub next_chunk: String,
    /// The relationship type between a chunk and an entity it mentions.
    pub chunk_to_entity: String,
}

/// The guardrail pills chosen for one database (issue #276): saved on their
/// own, apart from [`DatabasePreferences`], and given back when the database
/// opens again. Only the pills changed for this database are kept; one that is
/// `None` was never changed there and follows the defaults (issue #321). The
/// timeout is always on (ADR-0048): a zero one is never written, and one read
/// as zero follows the default (`QueryGuardrails::with_remembered`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DatabaseGuardrails {
    /// The statement timeout, or `None` to follow the default.
    pub timeout: Option<Duration>,
    /// Whether the session opens in safe mode, or `None` to follow the
    /// default.
    pub safe_mode: Option<bool>,
    /// How many rows a result keeps and shows: a display limit (ADR-0048).
    /// `None` follows the default.
    pub row_limit: Option<RememberedRowLimit>,
}

impl DatabaseGuardrails {
    /// Whether no pill was changed for the database: it follows the defaults
    /// in all three.
    pub fn is_empty(&self) -> bool {
        self.timeout.is_none() && self.safe_mode.is_none() && self.row_limit.is_none()
    }
}

/// The row limit pill as saved for a database.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RememberedRowLimit {
    /// The first `n` rows.
    First(u64),
    /// Every row.
    All,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(i: u8) -> ColourSlot {
        ColourSlot::new(i).unwrap()
    }

    #[test]
    fn colour_slots_are_zero_to_seven() {
        assert!(ColourSlot::new(7).is_some());
        assert!(ColourSlot::new(8).is_none());
        assert_eq!(ColourSlot::try_from(3), Ok(slot(3)));
        assert_eq!(ColourSlot::try_from(8), Err(InvalidColourSlot(8)));
    }

    #[test]
    fn every_slot_and_the_neutral_convert_to_the_graph_numbering() {
        assert_eq!(LABEL_SLOTS, 8, "eight slots, then the neutral (ADR-0017)");
        for index in 0..8u8 {
            let settings = slot(index);
            assert_eq!(settings.graph_slot(), u32::from(index));
            assert_eq!(
                ColourSlot::from_graph_slot(u32::from(index)),
                Some(settings)
            );
        }
        assert_eq!(ColourSlot::from_graph_slot(LABEL_SLOTS), None);
        assert_eq!(ColourSlot::from_graph_slot(LABEL_SLOTS + 1), None);
        assert_eq!(ColourSlot::from_graph_slot(u32::MAX), None);
    }

    #[test]
    fn saved_colours_load_as_saved() {
        let colours: LabelColours = [("A".to_owned(), slot(2)), ("B".to_owned(), slot(5))]
            .into_iter()
            .collect();
        assert_eq!(colours.slot("A"), Some(slot(2)));
        assert_eq!(colours.slot("B"), Some(slot(5)));
    }

    #[test]
    fn assigning_a_taken_slot_swaps() {
        let mut c = LabelColours::default();
        c.assign("Person", slot(0));
        c.assign("Place", slot(1));
        c.assign("Place", slot(0));
        assert_eq!(c.slot("Place"), Some(slot(0)));
        assert_eq!(c.slot("Person"), Some(slot(1)));
    }

    #[test]
    fn a_neutral_label_taking_a_slot_makes_the_holder_neutral() {
        let mut c = LabelColours::default();
        c.assign("Person", slot(0));
        c.assign("Topic", slot(0));
        assert_eq!(c.slot("Topic"), Some(slot(0)));
        assert_eq!(c.slot("Person"), None);
        c.clear("Topic");
        assert!(c.is_empty());
    }

    #[test]
    fn identity_key_is_stable_and_distinguishes_ids() {
        let a = StoreIdentity::new("/data/news.rl", None);
        let b = StoreIdentity::new("/data/news.rl", Some("abc".into()));
        let c = StoreIdentity::new("/data/other.rl", None);
        assert_eq!(a.key(), a.clone().key());
        assert_ne!(a.key(), b.key());
        assert_ne!(a.key(), c.key());
        assert_eq!(a.key().len(), 16);
        assert!(a.key().chars().all(|ch| ch.is_ascii_hexdigit()));
        // Pinned so a change to the hash is noticed: it would orphan saved preferences.
        assert_eq!(StoreIdentity::new("", None).key(), "af63bd4c8601b7df");
        let mut path_key = Fnv1a::new();
        path_key.write(b"/data/news.rl");
        path_key.write(&[0]);
        assert_eq!(a.key(), format!("{:016x}", path_key.0));
    }

    #[test]
    fn an_identity_with_an_id_is_keyed_by_the_id_alone() {
        let here = StoreIdentity::new("/data/news.rl", Some("abc".into()));
        let moved = StoreIdentity::new("/elsewhere/news-copy.rl", Some("abc".into()));
        let other = StoreIdentity::new("/data/news.rl", Some("abd".into()));
        assert_eq!(here.key(), moved.key());
        assert_ne!(here.key(), other.key());
        assert_eq!(
            here.path_only(),
            Some(StoreIdentity::new("/data/news.rl", None))
        );
        assert_eq!(StoreIdentity::new("/data/news.rl", None).path_only(), None);
    }

    #[test]
    fn fnv1a_matches_reference_vectors() {
        let hash = |bytes: &[u8]| {
            let mut h = Fnv1a::new();
            h.write(bytes);
            h.0
        };
        assert_eq!(hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(hash(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn from_path_canonicalizes_existing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("db.rl");
        std::fs::write(&file, "").unwrap();
        let dotted = dir.path().join(".").join("db.rl");
        assert_eq!(
            StoreIdentity::from_path(&dotted, None).key(),
            StoreIdentity::from_path(&file, None).key()
        );
        let missing = dir.path().join("missing.rl");
        assert_eq!(StoreIdentity::from_path(&missing, None).path, missing);
    }

    #[test]
    fn one_label_at_a_time_is_coloured_by_a_property() {
        let mut style = GraphStyle::default();
        style.set_colour_by("Person", Some("age".into()));
        assert_eq!(style.colour_by(), Some(("Person", "age")));
        style.label_mut("City").caption = Some("name".into());
        style.set_colour_by("City", Some("country".into()));
        assert_eq!(style.colour_by(), Some(("City", "country")));
        assert_eq!(style.labels["Person"].colour_by, None);
        assert_eq!(style.labels["City"].caption.as_deref(), Some("name"));
        style.set_colour_by("City", None);
        assert_eq!(style.colour_by(), None);
    }

    #[test]
    fn ai_data_is_off_by_default() {
        let p = DatabasePreferences::default();
        assert!(!p.ai_data.sample_values);
        assert!(!p.ai_data.result_rows);
    }
}
