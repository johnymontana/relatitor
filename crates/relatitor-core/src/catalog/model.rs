//! The catalog's types, and the kinds read from the engine's words.

use std::fmt;

/// A count that may not be known yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Count {
    Known(u64),
    /// Not known without opening the store: the cold read of a JSON or
    /// Markdown codec store has no counts (ADR-0037). Shown as "unknown".
    Unknown,
}

impl Count {
    /// The number, when it is known.
    pub fn known(self) -> Option<u64> {
        match self {
            Self::Known(n) => Some(n),
            Self::Unknown => None,
        }
    }
}

impl fmt::Display for Count {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Known(n) => write!(f, "{n}"),
            Self::Unknown => f.write_str("unknown"),
        }
    }
}

/// Where a catalog came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatalogSource {
    /// The cold read, without opening the store (ADR-0037).
    Cold,
    /// An open session.
    Open,
}

/// Whether an index or a constraint is on nodes or on relationships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[derive(serde::Deserialize)]
pub enum EntityKind {
    Node,
    Relationship,
}

impl EntityKind {
    /// From the `entityType` column of `SHOW INDEXES` and `SHOW CONSTRAINTS`:
    /// `RELATIONSHIP` is a relationship, anything else a node.
    pub(crate) fn from_show(entity_type: &str) -> Self {
        if entity_type.eq_ignore_ascii_case("RELATIONSHIP") {
            Self::Relationship
        } else {
            Self::Node
        }
    }
}

/// One property seen on a label or a relationship type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PropertyEntry {
    pub name: String,
    /// The value types seen, as the engine names them (for example
    /// `STRING NOT NULL`), sorted.
    pub types: Vec<String>,
    /// Whether every node with the label (or relationship of the type) has
    /// the property. `None` when the engine did not say.
    pub mandatory: Option<bool>,
}

/// A node label, how many nodes carry it, and their properties.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LabelEntry {
    pub name: String,
    pub count: Count,
    /// Sorted by name.
    pub properties: Vec<PropertyEntry>,
}

/// A relationship type, how many relationships have it, and their
/// properties.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RelationshipTypeEntry {
    pub name: String,
    pub count: Count,
    /// Sorted by name.
    pub properties: Vec<PropertyEntry>,
}

/// The kind of an index.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum IndexKind {
    Range,
    Point,
    Vector,
    Fulltext,
    /// A token lookup index. Relate keeps one for labels and one for
    /// relationship types in every store; the catalog leaves those out.
    Lookup,
    Text,
    /// A kind this build does not name.
    Other(String),
}

impl IndexKind {
    /// From the engine's word for the kind: the `type` column of
    /// `SHOW INDEXES` (`RANGE`) or the kind recorded in a store's manifest
    /// (`Range`). Case is ignored.
    pub fn parse(kind: &str) -> Self {
        match kind.trim().to_ascii_uppercase().as_str() {
            "RANGE" | "BTREE" => Self::Range,
            "POINT" => Self::Point,
            "VECTOR" => Self::Vector,
            "FULLTEXT" => Self::Fulltext,
            "LOOKUP" => Self::Lookup,
            "TEXT" => Self::Text,
            _ => Self::Other(kind.trim().to_owned()),
        }
    }
}

impl fmt::Display for IndexKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Range => "range",
            Self::Point => "point",
            Self::Vector => "vector",
            Self::Fulltext => "fulltext",
            Self::Lookup => "lookup",
            Self::Text => "text",
            Self::Other(name) => name,
        })
    }
}

/// One index.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IndexEntry {
    pub name: String,
    pub kind: IndexKind,
    pub entity: EntityKind,
    /// The labels (or relationship types) it covers.
    pub labels_or_types: Vec<String>,
    pub properties: Vec<String>,
}

/// The kind of a constraint.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ConstraintKind {
    /// Property uniqueness.
    Unique,
    /// Property existence (`IS NOT NULL`).
    Existence,
    /// A key: existence and uniqueness together. Named for nodes, also used
    /// for a relationship key.
    NodeKey,
    /// A property type (`IS :: STRING`).
    PropertyType,
    /// A kind this build does not name, such as a label-existence rule.
    Other(String),
}

impl ConstraintKind {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn requires_properties(&self) -> bool {
        matches!(self, Self::Existence | Self::NodeKey)
    }

    /// From the engine's word for the kind: the `type` column of
    /// `SHOW CONSTRAINTS` (`NODE_PROPERTY_UNIQUENESS`) or the kind recorded in
    /// a store's manifest (`unique`).
    pub fn parse(kind: &str) -> Self {
        let kind = kind.trim();
        let upper = kind.to_ascii_uppercase();
        match upper.as_str() {
            "UNIQUE" | "UNIQUENESS" => return Self::Unique,
            "EXISTS" | "EXISTENCE" => return Self::Existence,
            "KEY" | "NODEKEY" | "NODE_KEY" | "RELATIONSHIP_KEY" => return Self::NodeKey,
            "PROPERTYTYPE" | "PROPERTY_TYPE" => return Self::PropertyType,
            _ => {}
        }
        if upper.ends_with("_PROPERTY_UNIQUENESS") {
            Self::Unique
        } else if upper.ends_with("_PROPERTY_EXISTENCE") {
            Self::Existence
        } else if upper.ends_with("_PROPERTY_TYPE") {
            Self::PropertyType
        } else {
            Self::Other(kind.to_owned())
        }
    }
}

impl fmt::Display for ConstraintKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unique => "unique",
            Self::Existence => "existence",
            Self::NodeKey => "key",
            Self::PropertyType => "property type",
            Self::Other(name) => name,
        })
    }
}

/// One constraint.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ConstraintEntry {
    pub name: String,
    pub kind: ConstraintKind,
    pub entity: EntityKind,
    pub label_or_type: String,
    pub properties: Vec<String>,
}

/// What the cold read of a store knows without opening it (ADR-0037). An
/// engine returns it from
/// [`Engine::describe_catalog`](crate::engine::Engine::describe_catalog);
/// [`Catalog::cold`](super::Catalog::cold) turns it into a catalog.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ColdCatalog {
    pub nodes: u64,
    pub relationships: u64,
    pub indexes: Vec<IndexEntry>,
    pub constraints: Vec<ConstraintEntry>,
}

/// The property name and index kind of an index recorded in a store's
/// manifest. An index made by `CREATE INDEX` records its property bare
/// (`name`); any other records `property#KIND#index` (`id#RANGE#person_id_unique`
/// for the index behind a constraint, `embedding#VECTOR#item_embedding`).
/// `None` for the kind of a bare property.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn split_manifest_property(property: &str) -> (&str, Option<IndexKind>) {
    let mut parts = property.splitn(3, '#');
    let head = parts.next().unwrap_or(property);
    match parts.next() {
        Some(kind) if !kind.is_empty() => (head, Some(IndexKind::parse(kind))),
        _ => (head, None),
    }
}
