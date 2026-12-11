//! Preferences saved per database, keyed by a stable identity for the store.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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

    /// A file-name-safe key for this identity: 16 hex digits of a 64-bit FNV-1a hash
    /// of the path and the id. The hash is fixed here, so keys do not change between
    /// Rust releases the way `std`'s hasher may.
    pub fn key(&self) -> String {
        let mut hash = Fnv1a::new();
        hash.write(self.path.as_os_str().as_encoded_bytes());
        match &self.store_id {
            Some(id) => {
                hash.write(&[1]);
                hash.write(id.as_bytes());
            }
            None => hash.write(&[0]),
        }
        format!("{:016x}", hash.0)
    }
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

/// Everything the app remembers about one database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatabasePreferences {
    /// Which label has which colour slot (ADR-0017).
    pub label_colours: LabelColours,
    /// Captions, sizes and colours for the graph (ADR-0031).
    pub graph_style: GraphStyle,
    /// Queries the user saved for this database.
    pub saved_queries: Vec<SavedQuery>,
    /// The lens and lens settings last used (ADR-0020).
    pub lenses: LensChoices,
    /// What Ask may send beyond schema and ontology (ADR-0033). Off by default.
    pub ai_data: AiDataSwitches,
    /// The embedding model the user declared when the data did not name one (ADR-0028).
    pub embedding_model: Option<String>,
    /// The document shape the user declared or corrected (ADR-0030).
    pub document_mapping: Option<DocumentMapping>,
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

/// Graph styling per label and relationship type (ADR-0031).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphStyle {
    /// Style per node label.
    pub labels: BTreeMap<String, LabelStyle>,
    /// Style per relationship type.
    pub relationships: BTreeMap<String, RelationshipStyle>,
}

/// How nodes with one label are drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabelStyle {
    /// The property shown as the caption.
    pub caption: Option<String>,
    /// The property that sets node size.
    pub size_by: Option<String>,
    /// The property that sets node colour, instead of the label's slot.
    pub colour_by: Option<String>,
}

/// How relationships of one type are drawn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RelationshipStyle {
    /// The property shown as the caption.
    pub caption: Option<String>,
    /// The property that sets line width.
    pub width_by: Option<String>,
}

/// A query the user saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedQuery {
    pub name: String,
    /// The Cypher text, with values as parameters.
    pub statement: String,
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

/// The on-disk form of one database's preferences: the identity is stored with them,
/// so a file is only used for the store it was written for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DatabaseFile {
    pub store: StoreIdentity,
    #[serde(default)]
    pub preferences: DatabasePreferences,
}

impl Default for DatabaseFile {
    fn default() -> Self {
        Self {
            store: StoreIdentity::new(PathBuf::new(), None),
            preferences: DatabasePreferences::default(),
        }
    }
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
        assert!(serde_json::from_str::<ColourSlot>("8").is_err());
        assert_eq!(serde_json::from_str::<ColourSlot>("3").unwrap(), slot(3));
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
    fn ai_data_is_off_by_default() {
        let p = DatabasePreferences::default();
        assert!(!p.ai_data.sample_values);
        assert!(!p.ai_data.result_rows);
    }
}
